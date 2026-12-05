use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::pty::PtyManager;
use crate::remote::draft_bridge::{Draft, DraftBridge};
use crate::remote::store::DeviceView;
use crate::remote::transport::PhoneListener;
use crate::remote::{now_ms, DeviceScope, PairingOffer, PAIRING_TTL_SECS};
use tauri::State;

/// Start pairing: return the code and its expiry. Only the hash is persisted.
#[tauri::command]
pub fn start_pairing(db: State<'_, Database>, scope: String) -> AppResult<PairingTicket> {
    let scope = match scope.as_str() {
        "control" => DeviceScope::Control,
        _ => DeviceScope::Observer,
    };
    let now = now_ms();
    let offer = PairingOffer::new(now, scope).map_err(|err| AppError::External(err.to_string()))?;
    // Store the offer's hash so a redeem can be verified after the process
    // routed it here; the plaintext is returned once.
    db.replace_pairing(&offer)?;
    Ok(PairingTicket {
        code: offer.code,
        scope: scope.label().to_string(),
        expires_at_ms: offer.expires_at_ms,
    })
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingTicket {
    pub code: String,
    pub scope: String,
    pub expires_at_ms: i64,
}

/// Redeem a pairing code: the device's token is returned exactly once and never
/// stored in plaintext.
#[tauri::command]
pub fn redeem_pairing(
    db: State<'_, Database>,
    code: String,
    label: String,
) -> AppResult<RedeemedDevice> {
    let now = now_ms();
    let Some((device, token)) = db.redeem_pairing(&code, &label, now)? else {
        return Err(AppError::InvalidInput(
            "pairing code is wrong or expired".into(),
        ));
    };
    Ok(RedeemedDevice {
        device: DeviceView::from(&device),
        token,
    })
}

#[derive(serde::Serialize)]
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

/// Seconds a code stays valid, for the UI's countdown.
#[tauri::command]
pub fn pairing_ttl_secs() -> u64 {
    PAIRING_TTL_SECS
}

#[tauri::command]
pub fn phone_listener_url(listener: State<'_, PhoneListener>) -> Option<String> {
    listener.address().map(|address| format!("http://{address}/phone"))
}

#[tauri::command]
pub fn start_phone_listener(listener: State<'_, PhoneListener>, address: String, port: u16) -> AppResult<String> {
    listener.start(&address, port)
        .map(|address| format!("http://{address}/phone"))
        .map_err(|err| AppError::External(format!("Could not start phone listener: {err}")))
}

#[tauri::command]
pub fn stop_phone_listener(listener: State<'_, PhoneListener>) -> AppResult<()> {
    listener.stop().map_err(|err| AppError::External(format!("Could not stop phone listener: {err}")))
}

#[tauri::command]
pub fn draft_bridge_enabled(bridge: State<'_, DraftBridge>) -> bool {
    bridge.is_enabled()
}

#[tauri::command]
pub fn set_draft_bridge_enabled(bridge: State<'_, DraftBridge>, enabled: bool) -> AppResult<()> {
    bridge.set_enabled(enabled)
        .map_err(|err| AppError::External(format!("Could not change MCP draft bridge: {err}")))
}

#[tauri::command]
pub fn list_prompt_drafts(bridge: State<'_, DraftBridge>) -> Vec<Draft> {
    bridge.list()
}

#[tauri::command]
pub fn send_draft_reply(bridge: State<'_, DraftBridge>, pty: State<'_, PtyManager>, id: String) -> AppResult<()> {
    let (pane_id, key) = bridge.reply(&id)
        .ok_or_else(|| AppError::NotFound("Queued terminal reply not found".into()))?;
    pty.write(&pane_id, key.bytes())
}

#[tauri::command]
pub fn dismiss_prompt_draft(bridge: State<'_, DraftBridge>, id: String) {
    bridge.dismiss(&id);
}
