use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::remote::store::DeviceView;
use crate::remote::{
    device_from_offer, now_ms, DeviceScope, PairingOffer, PAIRING_TTL_SECS,
};
use crate::pty::PtyManager;
use tauri::{AppHandle, Manager, State};
use uuid::Uuid;

/// Start pairing: returns the code to show (as a QR or as text) and its expiry.
/// The code lives in memory only — a restart invalidates it.
#[tauri::command]
pub fn start_pairing(db: State<'_, Database>, scope: String) -> AppResult<PairingTicket> {
    let scope = match scope.as_str() {
        "control" => DeviceScope::Control,
        _ => DeviceScope::Observer,
    };
    let now = now_ms();
    let offer = PairingOffer::new(now, scope);
    // Store the offer's hash so a redeem can be verified after the process
    // routed it here; the plaintext is returned once.
    db.upsert_pairing(&offer)?;
    Ok(PairingTicket {
        code: offer.code.clone(),
        scope: scope.label().to_string(),
        expires_at_ms: offer.expires_at_ms,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingTicket {
    pub code: String,
    pub scope: String,
    pub expires_at_ms: i64,
}

/// Redeem a pairing code: the device's token is returned exactly once and never
/// stored in plaintext.
#[tauri::command]
pub fn redeem_pairing(db: State<'_, Database>, code: String, label: String) -> AppResult<RedeemedDevice> {
    let now = now_ms();
    let Some(offer) = db.find_valid_pairing(&code, now)? else {
        return Err(AppError::InvalidInput("pairing code is wrong or expired".into()));
    };
    let (device, token) = device_from_offer(&offer, &label, now);
    db.upsert_device(&device)?;
    db.delete_pairing(&offer.code)?;
    Ok(RedeemedDevice {
        device: DeviceView::from(&device),
        token,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedeemedDevice {
    pub device: DeviceView,
    /// Shown once; the app keeps only its hash.
    pub token: String,
}

#[tauri::command]
pub fn list_devices(db: State<'_, Database>) -> AppResult<Vec<DeviceView>> {
    Ok(db.list_devices()?.iter().map(DeviceView::from).collect())
}

#[tauri::command]
pub fn revoke_device(db: State<'_, Database>, id: String) -> AppResult<()> {
    db.revoke_device(&id)
}

#[tauri::command]
pub fn delete_device(db: State<'_, Database>, id: String) -> AppResult<()> {
    db.delete_device(&id)
}

/// New id for the UI's "pair another device" flow.
#[tauri::command]
pub fn new_pairing_id() -> String {
    format!("pair-{}", Uuid::new_v4())
}

/// Seconds a code stays valid, for the UI's countdown.
#[tauri::command]
pub fn pairing_ttl_secs() -> u64 {
    PAIRING_TTL_SECS
}

/// The app's port over the real PTYs. Panes come from the journal (the same
/// rows the UI reads) and every write/resize/close goes through the same
/// PtyManager the UI drives. It opens its own database handle per call — WAL
/// and busy_timeout make a second connection to the same file safe — so the
/// port can be shared by a listener thread.
struct TauriRemotePort {
    db_path: std::path::PathBuf,
    pty: PtyManager,
}

impl crate::remote::transport::RemotePort for TauriRemotePort {
    fn panes(&self) -> Vec<crate::remote::transport::PaneSummary> {
        let Ok(db) = Database::open(&self.db_path) else {
            return vec![];
        };
        db.list_panes()
            .unwrap_or_default()
            .into_iter()
            .map(|p| crate::remote::transport::PaneSummary {
                state: p
                    .attention_state
                    .clone()
                    .unwrap_or_else(|| "running".into()),
                pane_id: p.id,
                title: p.title,
                harness_id: p.harness_id,
                cwd: String::new(),
            })
            .collect()
    }

    fn output(
        &self,
        pane_id: &str,
        since: u64,
    ) -> Result<crate::remote::transport::PaneOutput, crate::remote::RemoteError> {
        // The PTY ring remembers a bounded tail; that is exactly what a polling
        // reader wants.
        let slice = self
            .pty
            .output(pane_id, since)
            .map_err(|_| crate::remote::RemoteError::NotAllowed("pane is not running"))?;
        Ok(crate::remote::transport::PaneOutput {
            text: slice.text,
            next_offset: slice.next_offset,
            truncated: slice.truncated,
        })
    }

    fn write(&self, pane_id: &str, bytes: &[u8]) -> Result<(), crate::remote::RemoteError> {
        self.pty
            .write(pane_id, bytes)
            .map_err(|_| crate::remote::RemoteError::NotAllowed("write failed"))
    }

    fn resize(&self, pane_id: &str, cols: u16, rows: u16) -> Result<(), crate::remote::RemoteError> {
        self.pty
            .resize(pane_id, cols, rows)
            .map_err(|_| crate::remote::RemoteError::NotAllowed("resize failed"))
    }

    fn close(&self, pane_id: &str) -> Result<(), crate::remote::RemoteError> {
        self.pty
            .close(pane_id)
            .map_err(|_| crate::remote::RemoteError::NotAllowed("close failed"))
    }
}

/// Start the remote listener. Binds only what the user names — `127.0.0.1`,
/// a LAN address, or a Tailscale address — and never anything public unless
/// they explicitly say so.
#[tauri::command]
pub fn start_remote_listener(
    app: AppHandle,
    pty: State<'_, PtyManager>,
    bind: String,
    port: u16,
) -> AppResult<u16> {
    let bind = bind.trim().to_string();
    if bind.is_empty() {
        return Err(AppError::InvalidInput("bind address required".into()));
    }
    let db_path = app
        .path()
        .app_data_dir()
        .map_err(|e| AppError::InvalidInput(format!("no app data dir: {e}")))?
        .join("cogmint.db");
    let (listener, _) = crate::remote::transport::bind(&bind, port)
        .map_err(|e| AppError::InvalidInput(format!("cannot bind {bind}:{port}: {e}")))?;
    let port_impl = std::sync::Arc::new(TauriRemotePort {
        db_path: db_path.clone(),
        pty: pty.inner().clone(),
    });
    let server = crate::remote::transport::spawn_remote_server(&db_path, listener, port_impl)
    .map_err(|e| AppError::InvalidInput(format!("listener failed: {e}")))?;
    Ok(server.port)
}
