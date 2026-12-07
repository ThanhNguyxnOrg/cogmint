use super::{Input, HEIGHT, WIDTH};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::ffi::{CString, OsStr, OsString};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::time::timeout;
use zbus::proxy::{Builder, CacheProperties};
use zbus::{Connection, OwnedObjectPath, Proxy};

mod x11_session;
use x11_session::X11Session;

const DEADLINE: Duration = Duration::from_secs(8);
const TYPE_DELAY_MS: u64 = 12;
const MAX_NODES: usize = 256;
const MAX_DEPTH: usize = 16;
const MAX_LABEL_CHARS: usize = 512;
const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const APPLICATION: &str = "org.a11y.atspi.Application";
const COMPONENT: &str = "org.a11y.atspi.Component";

pub(super) struct Session {
    app: Child,
    a11y: Connection,
    bus: Child,
    xvfb: Child,
    x11: X11Session,
    display: String,
    dir: TempDir,
    snapshot_ready: bool,
}

impl Session {
    pub(super) async fn start(app: &Path, args: &[OsString]) -> Result<Self, String> {
        timeout(DEADLINE, Self::launch(app, args))
            .await
            .map_err(|_| "virtual desktop startup timed out".to_string())?
    }

    async fn launch(app: &Path, args: &[OsString]) -> Result<Self, String> {
        let dir = tempfile::tempdir_in("/tmp").map_err(|err| err.to_string())?;
        let cookie = write_authority(&dir.path().join("Xauthority"))?;
        let screen = format!("{WIDTH}x{HEIGHT}x24");
        let (xvfb, number) = start_with_line(
            command("Xvfb")
                .args([
                    "-displayfd",
                    "1",
                    "-screen",
                    "0",
                    &screen,
                    "-nolisten",
                    "tcp",
                    "-noreset",
                    "-auth",
                ])
                .arg(dir.path().join("Xauthority")),
            "Xvfb",
        )
        .await?;
        let number: u16 = number
            .parse()
            .map_err(|_| "Xvfb returned an invalid display number")?;
        let display = format!(":{number}");
        let x11 = X11Session::connect(number, cookie)
            .map_err(|err| format!("could not connect to the virtual display: {err}"))?;

        let mut daemon = command("dbus-daemon");
        desktop_env(&mut daemon, dir.path(), &display);
        let (bus, address) = start_with_line(
            daemon.args(["--session", "--nofork", "--print-address=1"]),
            "dbus-daemon",
        )
        .await?;
        let dbus = connect(&address)
            .await
            .map_err(|err| format!("private session bus: {err}"))?;
        let proxy = proxy(&dbus, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus")
            .await
            .map_err(|err| format!("AT-SPI session service: {err}"))?;
        let a11y_address: String = proxy
            .call("GetAddress", &())
            .await
            .map_err(|err| format!("AT-SPI unavailable (install at-spi2-core): {err}"))?;
        let a11y = connect(&a11y_address)
            .await
            .map_err(|err| format!("AT-SPI bus: {err}"))?;

        let mut cmd = command(app);
        desktop_env(&mut cmd, dir.path(), &display);
        let app = cmd
            .args(args)
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .env("AT_SPI_BUS_ADDRESS", a11y_address)
            .spawn()
            .map_err(|err| format!("could not launch the configured computer-use app: {err}"))?;
        Ok(Self {
            app,
            a11y,
            bus,
            xvfb,
            x11,
            display,
            dir,
            snapshot_ready: false,
        })
    }

    fn ensure_running(&mut self) -> Result<(), String> {
        for (child, name) in [
            (&mut self.xvfb, "Xvfb"),
            (&mut self.bus, "private D-Bus"),
            (&mut self.app, "configured app"),
        ] {
            if child.try_wait().map_err(|err| err.to_string())?.is_some() {
                return Err(format!(
                    "{name} exited; restart cogmint-mcp for a new virtual desktop"
                ));
            }
        }
        Ok(())
    }

    pub(super) async fn snapshot(&mut self) -> Result<Value, String> {
        self.ensure_running()?;
        let (nodes, truncated) = timeout(DEADLINE, tree(&self.a11y, &self.x11))
            .await
            .map_err(|_| "accessibility snapshot timed out".to_string())??;
        self.snapshot_ready = true;
        Ok(json!({"width":WIDTH,"height":HEIGHT,"nodes":nodes,"truncated":truncated}))
    }

    pub(super) async fn input(&mut self, input: Input) -> Result<(), String> {
        self.ensure_running()?;
        if !self.snapshot_ready {
            return Err("take a snapshot before sending input".into());
        }
        let mut cmd = command("xdotool");
        desktop_env(&mut cmd, self.dir.path(), &self.display);
        let mut deadline = DEADLINE;
        match input {
            Input::Click { x, y } => {
                self.x11
                    .focus_click(x, y)
                    .map_err(|err| format!("could not focus the clicked sandbox window: {err}"))?;
                cmd.args(["mousemove", &x.to_string(), &y.to_string(), "click", "1"])
            }
            Input::Type { text } => {
                self.focus_keyboard()?;
                deadline += Duration::from_millis(TYPE_DELAY_MS * text.len() as u64);
                cmd.args(["type", "--delay", &TYPE_DELAY_MS.to_string(), "--", &text])
            }
            Input::Key { key } => {
                let key = normalize_key(&key)?;
                self.focus_keyboard()?;
                cmd.args(["key", &key])
            }
            Input::Scroll { x, y, steps } => cmd.args([
                "mousemove",
                &x.to_string(),
                &y.to_string(),
                "click",
                "--repeat",
                &steps.unsigned_abs().to_string(),
                if steps < 0 { "4" } else { "5" },
            ]),
        };
        let status = timeout(deadline, cmd.status())
            .await
            .map_err(|_| "sandbox input timed out".to_string())?
            .map_err(|err| format!("could not run xdotool: {err}"))?;
        if !status.success() {
            return Err(format!("xdotool rejected sandbox input ({status})"));
        }
        Ok(())
    }

    fn focus_keyboard(&self) -> Result<(), String> {
        self.x11
            .focus_keyboard()
            .map_err(|err| format!("could not focus a sandbox window for keyboard input: {err}"))
    }
}

fn normalize_key(chord: &str) -> Result<String, String> {
    let mut normalized = String::with_capacity(chord.len());
    for key in chord.split('+') {
        let name = match key.to_ascii_lowercase().as_str() {
            "alt" => "Alt_L",
            "ctrl" | "control" => "Control_L",
            "meta" => "Meta_L",
            "super" => "Super_L",
            "shift" => "Shift_L",
            "enter" | "return" => "Return",
            "esc" => "Escape",
            _ => key,
        };
        let c_name = CString::new(name).map_err(|_| "invalid X11 keysym")?;
        // XStringToKeysym only reads the supplied NUL-terminated name; it does not open a display.
        if unsafe { x11::xlib::XStringToKeysym(c_name.as_ptr()) } == 0 {
            return Err(format!("unknown X11 keysym: {key}"));
        }
        if !normalized.is_empty() {
            normalized.push('+');
        }
        normalized.push_str(name);
    }
    Ok(normalized)
}

fn command(program: impl AsRef<OsStr>) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    cmd
}

fn desktop_env(cmd: &mut Command, dir: &Path, display: &str) {
    cmd.current_dir(dir)
        .env("HOME", dir)
        .env("XDG_RUNTIME_DIR", dir)
        .env("XDG_SESSION_TYPE", "x11")
        .env("GDK_BACKEND", "x11")
        .env("QT_QPA_PLATFORM", "xcb")
        .env("DISPLAY", display)
        .env("XAUTHORITY", dir.join("Xauthority"))
        .env("GTK_A11Y", "atspi")
        .env("QT_LINUX_ACCESSIBILITY_ALWAYS_ON", "1");
}

fn write_authority(path: &Path) -> Result<[u8; 16], String> {
    let mut cookie = [0u8; 16];
    SystemRandom::new()
        .fill(&mut cookie)
        .map_err(|_| "could not create an X11 cookie")?;
    // FamilyWild with no hostname/display matches the display Xvfb allocates via -displayfd.
    let mut entry = u16::MAX.to_be_bytes().to_vec();
    for part in [b"".as_slice(), b"", b"MIT-MAGIC-COOKIE-1", &cookie] {
        entry.extend_from_slice(&(part.len() as u16).to_be_bytes());
        entry.extend_from_slice(part);
    }
    std::fs::write(path, entry).map_err(|err| format!("could not write X11 authority: {err}"))?;
    Ok(cookie)
}

async fn start_with_line(cmd: &mut Command, name: &str) -> Result<(Child, String), String> {
    let mut child = cmd
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|err| format!("could not start {name}: {err}"))?;
    let mut reader = BufReader::new(child.stdout.take().ok_or("missing startup pipe")?);
    let mut line = String::new();
    if reader
        .read_line(&mut line)
        .await
        .map_err(|err| err.to_string())?
        == 0
    {
        return Err(format!(
            "{name} exited before the virtual desktop was ready"
        ));
    }
    Ok((child, line.trim().to_owned()))
}

async fn connect(address: &str) -> zbus::Result<Connection> {
    zbus::connection::Builder::address(address).build().await
}

async fn proxy<'a>(
    conn: &Connection,
    name: &'a str,
    path: &'a str,
    interface: &'a str,
) -> zbus::Result<Proxy<'a>> {
    Builder::new(conn)
        .destination(name)
        .path(path)
        .interface(interface)
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

#[derive(Clone, Copy)]
enum Coordinates {
    Screen,
    Gtk4 {
        pid: Option<u32>,
        origin: Option<(i32, i32)>,
    },
}

async fn app_coordinates(conn: &Connection, destination: &str, path: &str) -> Coordinates {
    let Ok(app) = proxy(conn, destination, path, APPLICATION).await else {
        return Coordinates::Screen;
    };
    let (toolkit, version) = tokio::join!(
        app.get_property::<String>("ToolkitName"),
        app.get_property::<String>("Version"),
    );
    if !toolkit.is_ok_and(|name| name.eq_ignore_ascii_case("gtk"))
        || !version.is_ok_and(|version| version.starts_with("4."))
    {
        return Coordinates::Screen;
    }
    let pid = async {
        let dbus = zbus::fdo::DBusProxy::new(conn).await.ok()?;
        dbus.get_connection_unix_process_id(destination.try_into().ok()?)
            .await
            .ok()
    }
    .await;
    Coordinates::Gtk4 { pid, origin: None }
}

async fn component_bounds(component: &Proxy<'_>, coordinates: Coordinates) -> Option<Value> {
    type Extents = (i32, i32, i32, i32);
    let (x, y, width, height): Extents = component.call("GetExtents", &(0u32,)).await.ok()?;
    let (x, y, width, height) = match coordinates {
        // GTK4 can report (0,0) for every screen-relative request, but implements window coordinates.
        Coordinates::Gtk4 { origin, .. } if (x, y) == (0, 0) => {
            let (left, top) = origin?;
            let (dx, dy, width, height): Extents =
                component.call("GetExtents", &(1u32,)).await.ok()?;
            (left.checked_add(dx)?, top.checked_add(dy)?, width, height)
        }
        _ => (x, y, width, height),
    };
    (x >= 0 && y >= 0 && width > 0 && height > 0)
        .then(|| json!({"x":x,"y":y,"width":width,"height":height}))
}

async fn tree(conn: &Connection, x11: &X11Session) -> Result<(Vec<Value>, bool), String> {
    type Children = Vec<(String, OwnedObjectPath)>;
    let desktop = proxy(conn, REGISTRY, ROOT, ACCESSIBLE)
        .await
        .map_err(|err| err.to_string())?;
    let apps: Children = desktop
        .call("GetChildren", &())
        .await
        .map_err(|err| format!("could not read the AT-SPI desktop: {err}"))?;
    let mut truncated = apps.len() > MAX_NODES;
    let mut queue = VecDeque::new();
    let mut seen = HashSet::new();
    for (name, path) in apps.into_iter().take(MAX_NODES) {
        if seen.insert((name.clone(), path.clone())) {
            queue.push_back((name, path, None, 0, Coordinates::Screen));
        }
    }
    let mut nodes = Vec::new();
    while let Some((destination, path, parent, depth, mut coordinates)) = queue.pop_front() {
        let Ok(node) = proxy(conn, &destination, path.as_str(), ACCESSIBLE).await else {
            truncated = true;
            continue;
        };
        let Ok(role) = node.call::<_, _, String>("GetRoleName", &()).await else {
            truncated = true;
            continue;
        };
        let (name, interfaces, kids) = tokio::join!(
            node.get_property::<String>("Name"),
            node.call::<_, _, Vec<String>>("GetInterfaces", &()),
            node.call::<_, _, Children>("GetChildren", &()),
        );
        if depth == 0 {
            coordinates = app_coordinates(conn, &destination, path.as_str()).await;
        }
        if let (
            Coordinates::Gtk4 {
                pid: Some(pid),
                origin,
            },
            Ok(name),
            "window" | "dialog" | "frame",
        ) = (&mut coordinates, &name, role.as_str())
        {
            if let Ok(Some(position)) = x11.window_origin(*pid, name) {
                *origin = Some(position);
            }
        }
        let bounds = if interfaces.is_ok_and(|list| list.iter().any(|item| item == COMPONENT)) {
            match proxy(conn, &destination, path.as_str(), COMPONENT).await {
                Ok(component) => component_bounds(&component, coordinates).await,
                Err(_) => None,
            }
        } else {
            None
        };
        let id = nodes.len();
        let label = name
            .unwrap_or_default()
            .chars()
            .take(MAX_LABEL_CHARS)
            .collect::<String>();
        nodes.push(json!({"id":id,"parentId":parent,"role":role,"name":label,"bounds":bounds}));
        match kids {
            Ok(kids) => {
                for (name, path) in kids {
                    if depth >= MAX_DEPTH || seen.len() >= MAX_NODES {
                        truncated = true;
                        break;
                    }
                    if path.as_str() != "/org/a11y/atspi/null"
                        && seen.insert((name.clone(), path.clone()))
                    {
                        queue.push_back((name, path, Some(id), depth + 1, coordinates));
                    }
                }
            }
            Err(_) => truncated = true,
        }
    }
    Ok((nodes, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn invalid_dbus_address_is_reported_as_an_error() {
        assert!(connect("not-a-dbus-address").await.is_err());
    }

    #[test]
    fn key_chords_require_known_x11_keysyms() {
        for key in ["ctrl+a", "Control_L+Shift_L+t", "Escape", "Return", "1"] {
            assert!(normalize_key(key).is_ok(), "{key}");
        }
        assert_eq!(normalize_key("Enter").unwrap(), "Return");
        assert_eq!(normalize_key("ctrl+return").unwrap(), "Control_L+Return");
        assert_eq!(normalize_key("Esc").unwrap(), "Escape");
        assert_eq!(
            normalize_key("ctrl+no_such_key").unwrap_err(),
            "unknown X11 keysym: no_such_key"
        );
    }

    fn find(snapshot: &Value, name: &str) -> Option<Value> {
        snapshot["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["name"] == name)
            .cloned()
    }

    async fn wait_for_node(session: &mut Session, name: &str) -> Value {
        timeout(DEADLINE, async {
            loop {
                let snapshot = session.snapshot().await.unwrap();
                if find(&snapshot, name).is_some() {
                    return snapshot;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("did not find {name} on the private AT-SPI bus"))
    }

    async fn has_gtk_fixture(version: &str) -> bool {
        ["Xvfb", "dbus-daemon", "xdotool"].iter().all(|tool| {
            ["/usr/local/bin", "/usr/bin", "/bin"]
                .iter()
                .any(|dir| Path::new(dir).join(tool).is_file())
        }) && Path::new("/usr/share/dbus-1/services/org.a11y.Bus.service").is_file()
            && command("/usr/bin/python3")
                .args([
                    "-c",
                    &format!("import gi; gi.require_version('Gtk', '{version}'); from gi.repository import Gtk"),
                ])
                .status()
                .await
                .is_ok_and(|status| status.success())
    }

    #[tokio::test]
    async fn reads_and_operates_a_gtk_app_on_the_private_display() {
        if !has_gtk_fixture("3.0").await {
            eprintln!("skipped: requires Xvfb, AT-SPI, xdotool, and Python GTK 3 bindings");
            return;
        }
        let script = r#"
import gi
gi.require_version('Gtk', '3.0')
from gi.repository import Gdk, Gtk
window = Gtk.Window(title='Cogmint sandbox fixture')
box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
button = Gtk.Button(label='Press this button')
button.connect('clicked', lambda button: button.set_label('Button clicked'))
entry = Gtk.Entry()
entry.get_accessible().set_name('Test entry')
def report_text(entry):
    text = entry.get_text()
    name = 'Entry length: 1024' if text == 'A' * 1024 else 'Entry: ' + text[:16]
    entry.get_accessible().set_name(name)
entry.connect('changed', report_text)
entry.connect('activate', lambda entry: entry.get_accessible().set_name('Entry activated'))
button.add_events(Gdk.EventMask.SCROLL_MASK)
button.connect('scroll-event', lambda button, event: button.set_label('Button scrolled') or True)
box.pack_start(button, True, True, 0)
box.pack_start(entry, True, True, 0)
window.add(box)
window.set_focus(entry)
window.show_all()
Gtk.main()
"#;
        let mut session =
            Session::start(Path::new("/usr/bin/python3"), &["-c".into(), script.into()])
                .await
                .unwrap();
        if let Ok(primary) = std::env::var("DISPLAY") {
            assert_ne!(primary.split('.').next(), Some(session.display.as_str()));
        }
        assert!(!command("xdotool")
            .env("DISPLAY", &session.display)
            .env("XAUTHORITY", session.dir.path().join("no-cookie"))
            .arg("getdisplaygeometry")
            .status()
            .await
            .unwrap()
            .success());
        assert!(session.input(Input::Click { x: 0, y: 0 }).await.is_err());
        let snapshot = wait_for_node(&mut session, "Press this button").await;
        session
            .input(Input::Scroll {
                x: WIDTH - 1,
                y: HEIGHT - 1,
                steps: 1,
            })
            .await
            .unwrap();
        session
            .input(Input::Type {
                text: "unfocused".into(),
            })
            .await
            .unwrap();
        wait_for_node(&mut session, "Entry: unfocused").await;
        let center = |node: Value| {
            let bounds = &node["bounds"];
            let coord = |start, size| {
                (bounds[start].as_u64().unwrap() + bounds[size].as_u64().unwrap() / 2) as u16
            };
            (coord("x", "width"), coord("y", "height"))
        };
        let button = find(&snapshot, "Press this button").unwrap();
        assert_eq!(button["role"], "push button");
        let (x, y) = center(button);
        session.input(Input::Click { x, y }).await.unwrap();
        wait_for_node(&mut session, "Button clicked").await;
        session
            .input(Input::Scroll { x, y, steps: 1 })
            .await
            .unwrap();
        let (x, y) = center(find(&snapshot, "Test entry").unwrap());
        session.input(Input::Click { x, y }).await.unwrap();
        session
            .input(Input::Type {
                text: "before".into(),
            })
            .await
            .unwrap();
        session
            .input(Input::Key {
                key: "ctrl+a".into(),
            })
            .await
            .unwrap();
        session
            .input(Input::Type {
                text: "--after".into(),
            })
            .await
            .unwrap();
        let after = wait_for_node(&mut session, "Entry: --after").await;
        assert!(find(&after, "Button scrolled").is_some(), "{after}");
        session
            .input(Input::Key {
                key: "ctrl+a".into(),
            })
            .await
            .unwrap();
        session
            .input(Input::Type {
                text: "A".repeat(1024),
            })
            .await
            .unwrap();
        wait_for_node(&mut session, "Entry length: 1024").await;
        session
            .input(Input::Key {
                key: "Enter".into(),
            })
            .await
            .unwrap();
        wait_for_node(&mut session, "Entry activated").await;
    }

    #[tokio::test]
    async fn translates_a_gtk4_button_in_a_moved_window_to_screen_coordinates() {
        if !has_gtk_fixture("4.0").await {
            eprintln!("skipped: requires Xvfb, AT-SPI, xdotool, and Python GTK 4 bindings");
            return;
        }
        let script = r#"
import gi
import os
import subprocess
import sys
gi.require_version('Gtk', '4.0')
from gi.repository import GLib, Gtk
app = Gtk.Application()
def launch(app):
    window = Gtk.ApplicationWindow(application=app)
    if sys.argv[1]:
        window.set_title(sys.argv[1])
        other = Gtk.ApplicationWindow(application=app, title='Other GTK4 window')
        other.present()
    window.set_default_size(280, 160)
    fixed = Gtk.Fixed()
    button = Gtk.Button(label='Offset button')
    button.connect('clicked', lambda button: button.set_label('GTK4 click verified'))
    fixed.put(button, 76, 48)
    window.set_child(fixed)
    window.present()
    def position():
        match = ['--name', '^GTK4 fixture$'] if sys.argv[1] else ['--pid', str(os.getpid())]
        search = subprocess.run(['xdotool', 'search', '--onlyvisible', '--maxdepth', '1', *match], capture_output=True, text=True)
        if search.returncode:
            return True
        window_id = search.stdout.split()[0]
        if subprocess.run(['xdotool', 'windowmove', window_id, '420', '240']).returncode:
            return True
        if sys.argv[1]:
            window.set_title('GTK4 moved fixture')
        button.set_label('Moved offset button')
        return False
    GLib.timeout_add(50, position)
app.connect('activate', launch)
app.run([])
"#;
        for (title, expected_name) in [("GTK4 fixture", "GTK4 moved fixture"), ("", "")] {
            let mut session = Session::start(
                Path::new("/usr/bin/python3"),
                &["-c".into(), script.into(), title.into()],
            )
            .await
            .unwrap();
            let snapshot = wait_for_node(&mut session, "Moved offset button").await;
            assert!(
                snapshot["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|node| { node["role"] == "window" && node["name"] == expected_name }),
                "{snapshot}"
            );
            let button = find(&snapshot, "Moved offset button").unwrap();
            let bounds = &button["bounds"];
            let x = bounds["x"].as_u64().unwrap();
            let y = bounds["y"].as_u64().unwrap();
            assert!(x >= 420 + 76 && y >= 240 + 48, "{button}");
            session
                .input(Input::Click {
                    x: (x + bounds["width"].as_u64().unwrap() / 2) as u16,
                    y: (y + bounds["height"].as_u64().unwrap() / 2) as u16,
                })
                .await
                .unwrap();
            wait_for_node(&mut session, "GTK4 click verified").await;
        }
    }
}
