use std::os::unix::net::UnixStream;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, InputFocus, MapState, Window, WindowClass};
use x11rb::rust_connection::{DefaultStream, RustConnection};

type X11Result<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub(super) struct X11Session {
    conn: RustConnection,
    root: Window,
}

impl X11Session {
    pub(super) fn connect(display: u16, cookie: [u8; 16]) -> X11Result<Self> {
        let stream = UnixStream::connect(format!("/tmp/.X11-unix/X{display}"))?;
        let (stream, _) = DefaultStream::from_unix_stream(stream)?;
        let conn = RustConnection::connect_to_stream_with_auth_info(
            stream,
            0,
            b"MIT-MAGIC-COOKIE-1".to_vec(),
            cookie.to_vec(),
        )?;
        let root = conn.setup().roots[0].root;
        Ok(Self { conn, root })
    }

    fn visible_windows(&self) -> X11Result<Vec<Window>> {
        let windows = self.conn.query_tree(self.root)?.reply()?.children;
        let mut visible = Vec::new();
        for window in windows {
            let Ok(attrs) = self.conn.get_window_attributes(window)?.reply() else {
                continue;
            };
            if attrs.map_state == MapState::VIEWABLE
                && attrs.class == WindowClass::INPUT_OUTPUT
                && !attrs.override_redirect
            {
                visible.push(window);
            }
        }
        Ok(visible)
    }

    pub(super) fn focus_keyboard(&self) -> X11Result<()> {
        // None and PointerRoot are X11 sentinels, not application windows.
        let focus = self.conn.get_input_focus()?.reply()?.focus;
        if focus > 1 && focus != self.root {
            return Ok(());
        }
        let pointer = self.conn.query_pointer(self.root)?.reply()?.child;
        let windows = self.visible_windows()?;
        let window = if windows.contains(&pointer) {
            pointer
        } else {
            *windows.last().ok_or("no visible application window")?
        };
        self.set_focus(window)?;
        Ok(())
    }

    pub(super) fn focus_click(&self, x: u16, y: u16) -> X11Result<()> {
        let target = self
            .conn
            .translate_coordinates(self.root, self.root, x as i16, y as i16)?
            .reply()?
            .child;
        if target != x11rb::NONE && self.visible_windows()?.contains(&target) {
            self.set_focus(target)?;
        }
        Ok(())
    }

    fn set_focus(&self, window: Window) -> X11Result<()> {
        self.conn
            .set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME)?
            .check()?;
        Ok(())
    }

    pub(super) fn window_origin(&self, pid: u32, name: &str) -> X11Result<Option<(i32, i32)>> {
        let pid_atom = self.conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
        let mut owners = Vec::new();
        for window in self.visible_windows()? {
            let Ok(owner) = self
                .conn
                .get_property(false, window, pid_atom, AtomEnum::CARDINAL, 0, 1)?
                .reply()
            else {
                continue;
            };
            if owner.value32().and_then(|mut values| values.next()) == Some(pid) {
                owners.push(window);
            }
        }
        let window = match owners.as_slice() {
            [window] => *window,
            [] => return Ok(None),
            _ if name.is_empty() => return Ok(None),
            _ => match self.window_named(&owners, name)? {
                Some(window) => window,
                None => return Ok(None),
            },
        };
        let origin = self
            .conn
            .translate_coordinates(window, self.root, 0, 0)?
            .reply()?;
        Ok(Some((i32::from(origin.dst_x), i32::from(origin.dst_y))))
    }

    fn window_named(&self, windows: &[Window], name: &str) -> X11Result<Option<Window>> {
        let title_atom = self.conn.intern_atom(false, b"_NET_WM_NAME")?.reply()?.atom;
        let mut found = None;
        for &window in windows {
            let Ok(title) = self
                .conn
                .get_property(false, window, title_atom, AtomEnum::ANY, 0, 1024)?
                .reply()
            else {
                continue;
            };
            let value = if title.value.is_empty() {
                let Ok(title) = self
                    .conn
                    .get_property(false, window, AtomEnum::WM_NAME, AtomEnum::ANY, 0, 1024)?
                    .reply()
                else {
                    continue;
                };
                title
            } else {
                title
            };
            if value.format != 8 || value.bytes_after != 0 || value.value != name.as_bytes() {
                continue;
            }
            if found.replace(window).is_some() {
                return Ok(None);
            }
        }
        Ok(found)
    }
}
