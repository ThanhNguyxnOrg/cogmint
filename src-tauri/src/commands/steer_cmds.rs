use crate::error::AppResult;
use crate::steer::server::{make_pair_code, SteerPane, SteerState};
use crate::steer::transport;
use serde::Serialize;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, State};

#[derive(Default)]
pub struct SteerManager {
    state: Option<Arc<Mutex<SteerState>>>,
    port: Option<u16>,
    code: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SteerStatus {
    pub running: bool,
    pub port: Option<u16>,
    pub code: Option<String>,
    pub paired: bool,
    pub lan_url: Option<String>,
}

fn manager_lock(mgr: &SteerManager) -> AppResult<()> {
    Ok(())
}

#[tauri::command]
pub fn start_steer_server(
    _app: AppHandle,
    mgr: State<'_, Mutex<SteerManager>>,
) -> AppResult<SteerStatus> {
    let mut m = mgr.lock().map_err(|_| crate::error::AppError::External("steer mutex poisoned".into()))?;
    if m.port.is_some() {
        return Ok(SteerStatus {
            running: true,
            port: m.port,
            code: m.code.clone(),
            paired: m
                .state
                .as_ref()
                .map(|s| s.lock().map(|g| g.is_paired()).unwrap_or(false))
                .unwrap_or(false),
            lan_url: m.port.map(|p| format!("http://{}:{p}", lan_ip().unwrap_or_else(|| "<lan-ip>".into()))),
        });
    }
    let code = make_pair_code();
    let state = Arc::new(Mutex::new(SteerState::new(code.clone())));
    let port = transport::start(Arc::clone(&state))
        .map_err(|e| crate::error::AppError::External(format!("steer server: {e}")))?;
    m.state = Some(state);
    m.port = Some(port);
    m.code = Some(code.clone());
    Ok(SteerStatus {
        running: true,
        port: Some(port),
        code: Some(code),
        paired: false,
        lan_url: Some(format!("http://{}:{port}", lan_ip().unwrap_or_else(|| "<lan-ip>".into()))),
    })
}

#[tauri::command]
pub fn stop_steer_server(mgr: State<'_, Mutex<SteerManager>>) -> AppResult<()> {
    let mut m = mgr.lock().map_err(|_| crate::error::AppError::External("steer mutex poisoned".into()))?;
    m.state = None;
    m.port = None;
    m.code = None;
    Ok(())
}

#[tauri::command]
pub fn steer_status(mgr: State<'_, Mutex<SteerManager>>) -> AppResult<SteerStatus> {
    let m = mgr.lock().map_err(|_| crate::error::AppError::External("steer mutex poisoned".into()))?;
    let paired = m
        .state
        .as_ref()
        .map(|s| s.lock().map(|g| g.is_paired()).unwrap_or(false))
        .unwrap_or(false);
    Ok(SteerStatus {
        running: m.port.is_some(),
        port: m.port,
        code: m.code.clone(),
        paired,
        lan_url: m.port.map(|p| format!("http://{}:{p}", lan_ip().unwrap_or_else(|| "<lan-ip>".into()))),
    })
}

/// Push the current pane snapshot for the phone view.
#[tauri::command]
pub fn update_steer_panes(
    mgr: State<'_, Mutex<SteerManager>>,
    panes: Vec<SteerPane>,
) -> AppResult<()> {
    if let Some(state) = mgr
        .lock()
        .map_err(|_| crate::error::AppError::External("steer mutex poisoned".into()))?
        .state
        .as_ref()
    {
        if let Ok(mut g) = state.lock() {
            g.set_panes(panes);
        }
    }
    Ok(())
}

/// Answers the phone requested; the UI writes them into each pane's PTY.
#[tauri::command]
pub fn drain_steer_answers(
    mgr: State<'_, Mutex<SteerManager>>,
) -> AppResult<Vec<(String, String)>> {
    let Some(state) = mgr
        .lock()
        .map_err(|_| crate::error::AppError::External("steer mutex poisoned".into()))?
        .state
        .as_ref()
    else {
        return Ok(Vec::new());
    };
    let mut g = state.lock().map_err(|_| crate::error::AppError::External("poisoned".into()))?;
    Ok(g
        .drain_outbox()
        .into_iter()
        .map(|(pane, bytes)| (pane, String::from_utf8_lossy(&bytes).trim().to_string()))
        .collect())
}

/// Best-effort LAN IP (no extra crates): the source address of a UDP socket.
fn lan_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}
