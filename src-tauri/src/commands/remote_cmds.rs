use crate::db::Database;
use crate::error::{AppError, AppResult};
use crate::remote::store::DeviceView;
use crate::remote::{
    device_from_offer, now_ms, DeviceScope, PairingOffer, PAIRING_TTL_SECS,
};
use tauri::State;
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
