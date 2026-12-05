use serde::Deserialize;
use serde_json::Value;
use tauri::webview::{NewWindowResponse, WebviewBuilder};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, Url, Webview, WebviewUrl, Window};

const PICKER: &str = include_str!("../../src/lib/designPicker.js");

fn is_allowed_preview_url(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let local_host = host == "localhost"
        || host.ends_with(".local")
        || match host.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private(),
            Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || ip.segments()[0] & 0xfe00 == 0xfc00,
            Err(_) => false,
        };
    matches!(url.scheme(), "http" | "https")
        && local_host
        && url.username().is_empty()
        && url.password().is_none()
}

fn preview_url(input: &str) -> Result<Url, String> {
    let url = Url::parse(input).map_err(|_| "Enter a full HTTP or HTTPS URL.")?;
    if !is_allowed_preview_url(&url) {
        return Err("Use a localhost or private LAN HTTP(S) URL without credentials.".into());
    }
    Ok(url)
}

fn preview_label(id: &str) -> Result<String, String> {
    uuid::Uuid::parse_str(id)
        .map(|id| format!("design-preview-{id}"))
        .map_err(|_| "Invalid preview ID.".into())
}

fn preview(app: &AppHandle, id: &str) -> Result<Webview, String> {
    app.get_webview(&preview_label(id)?)
        .ok_or_else(|| "Preview is closed.".into())
}

#[derive(Deserialize)]
pub struct Bounds {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Bounds {
    fn position(&self) -> LogicalPosition<f64> {
        LogicalPosition::new(self.x, self.y)
    }

    fn size(&self) -> LogicalSize<f64> {
        LogicalSize::new(self.width.max(1.0), self.height.max(1.0))
    }
}

#[cfg(target_os = "linux")]
fn place(webview: &Webview, bounds: Option<Bounds>) -> Result<(), String> {
    use gtk::prelude::*;

    let window = webview.window();
    webview
        .with_webview(move |platform| {
            let widget = platform.inner();
            // Tauri packs child webviews into its GTK box, which ignores child bounds.
            // Overlay just the preview, leaving the main webview in that box.
            if let Some(container) = widget.parent().and_downcast::<gtk::Box>() {
                let overlay = container.parent().and_downcast::<gtk::Overlay>().unwrap_or_else(|| {
                    let overlay = gtk::Overlay::new();
                    if let Ok(host) = window.gtk_window() {
                        host.remove(&container);
                        overlay.add(&container);
                        host.add(&overlay);
                        overlay.show();
                    }
                    overlay
                });
                container.remove(&widget);
                widget.set_halign(gtk::Align::Start);
                widget.set_valign(gtk::Align::Start);
                overlay.add_overlay(&widget);
            }
            if let Some(bounds) = bounds {
                let position = bounds.position();
                let size = bounds.size();
                widget.set_margin_start(position.x.round() as i32);
                widget.set_margin_top(position.y.round() as i32);
                widget.set_size_request(size.width.round() as i32, size.height.round() as i32);
                widget.show();
            } else {
                widget.hide();
            }
        })
        .map_err(|err| err.to_string())
}

#[cfg(not(target_os = "linux"))]
fn place(webview: &Webview, bounds: Option<Bounds>) -> Result<(), String> {
    use tauri::Rect;

    if let Some(bounds) = bounds {
        webview
            .set_bounds(Rect {
                position: bounds.position().into(),
                size: bounds.size().into(),
            })
            .and_then(|()| webview.show())
    } else {
        webview.hide()
    }
    .map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn open_design_preview(
    window: Window,
    id: String,
    url: String,
    bounds: Bounds,
) -> Result<(), String> {
    let url = preview_url(&url)?;
    let webview = window
        .add_child(
            WebviewBuilder::new(preview_label(&id)?, WebviewUrl::External(url))
                .incognito(true)
                .disable_drag_drop_handler()
                .on_navigation(is_allowed_preview_url)
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .on_download(|_, _| false)
                .initialization_script(PICKER),
            bounds.position(),
            bounds.size(),
        )
        .map_err(|err| err.to_string())?;
    place(&webview, Some(bounds)).inspect_err(|_| {
        let _ = webview.close();
    })
}

#[tauri::command]
pub fn place_design_preview(app: AppHandle, id: String, bounds: Option<Bounds>) -> Result<(), String> {
    place(&preview(&app, &id)?, bounds)
}

#[tauri::command]
pub fn close_design_preview(app: AppHandle, id: String) -> Result<(), String> {
    if let Some(webview) = app.get_webview(&preview_label(&id)?) {
        webview.close().map_err(|err| err.to_string())?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PreviewAction {
    Start,
    Cancel,
    Read,
    Verify { selector: String },
    Reload,
}

#[tauri::command]
pub async fn update_design_preview(
    app: AppHandle,
    id: String,
    action: PreviewAction,
) -> Result<Value, String> {
    let webview = preview(&app, &id)?;
    let expression = match action {
        PreviewAction::Start => "start()".to_owned(),
        PreviewAction::Cancel => "cancel()".to_owned(),
        PreviewAction::Read => "read()".to_owned(),
        PreviewAction::Verify { selector } => {
            if selector.len() > 4096 {
                return Err("The element selector is too long.".into());
            }
            format!("verify({})", serde_json::to_string(&selector).map_err(|err| err.to_string())?)
        }
        PreviewAction::Reload => {
            webview.reload().map_err(|err| err.to_string())?;
            return Ok(Value::Null);
        }
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = std::sync::Mutex::new(Some(tx));
    webview
        .eval_with_callback(format!("window.__cogmintDesignPicker?.{expression} ?? null"), move |json| {
            if let Some(tx) = tx.lock().ok().and_then(|mut tx| tx.take()) {
                let _ = tx.send(json);
            }
        })
        .map_err(|err| err.to_string())?;
    let json = tokio::time::timeout(std::time::Duration::from_secs(2), rx)
        .await
        .map_err(|_| "Preview did not respond. Wait for the page to finish loading.")?
        .map_err(|_| "Preview was closed.")?;
    if json.len() > 32 * 1024 {
        return Err("Preview returned too much element data.".into());
    }
    serde_json::from_str(&json).map_err(|_| "The preview did not return an element response.".into())
}

#[cfg(test)]
mod tests {
    use super::{is_allowed_preview_url, preview_url, Url};

    #[test]
    fn preview_only_accepts_local_or_lan_http_urls() {
        for url in ["http://localhost:5173/", "https://127.0.0.1/", "http://[::1]/",
            "http://192.168.1.42/", "https://devbox.local/", "http://[fd00::1]/"] {
            assert!(preview_url(url).is_ok(), "{url}");
        }
        for url in ["http://localhost.example.com/", "https://8.8.8.8/", "file:///etc/passwd",
            "http://user:pass@localhost/", "tauri://localhost/", "javascript:alert(1)"] {
            assert!(preview_url(url).is_err(), "{url}");
        }
    }

    #[test]
    fn preview_navigation_allows_other_local_origins_but_not_public_hosts() {
        let app = preview_url("http://localhost:5173/").unwrap();
        let local_frame = Url::parse("http://localhost:3000/embed").unwrap();
        let public_frame = Url::parse("https://example.com/embed").unwrap();
        assert_ne!(local_frame.origin(), app.origin());
        assert!(is_allowed_preview_url(&local_frame));
        assert!(!is_allowed_preview_url(&public_frame));
    }
}
