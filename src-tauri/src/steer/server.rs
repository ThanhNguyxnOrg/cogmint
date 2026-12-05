//! LAN steering server: approve/answer `needs_attention` panes from a phone on
//! the same network — no JetBrains account, no relay, no cloud. Local-first by
//! construction: pairing code required, bind to LAN, zero telemetry.
//!
//! The HTTP transport lives in `crate::steer::transport` (Tauri wiring); this
//! module is the pure, testable core: pairing, session state, decision routing.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

/// Max failed pairing attempts before the server locks for a cool-down.
pub const MAX_PAIR_ATTEMPTS: u32 = 5;
/// Pairing code length (digits, unambiguous alphabet).
pub const PAIR_CODE_LEN: usize = 6;
/// Rate limit for answer requests per paired device (per minute).
pub const MAX_ANSWERS_PER_MINUTE: u32 = 30;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SteerPane {
    pub pane_id: String,
    pub title: String,
    pub workspace: String,
    pub branch: Option<String>,
    pub attention: String,
    pub latest_words: Option<String>,
    pub queued: u32,
}

/// Server state; all mutations return the new state so the transport stays dumb.
#[derive(Debug, Clone)]
pub struct SteerState {
    pair_code: String,
    paired: bool,
    failed_attempts: u32,
    locked_until_ms: i64,
    answers_this_minute: u32,
    minute_window_start_ms: i64,
    panes: Vec<SteerPane>,
    audit: VecDeque<String>,
    /// Answers the phone requested, waiting for the UI thread to write them.
    outbox: VecDeque<(String, Vec<u8>)>,
}

impl SteerState {
    pub fn new(pair_code: String) -> Self {
        Self {
            pair_code,
            paired: false,
            failed_attempts: 0,
            locked_until_ms: 0,
            answers_this_minute: 0,
            minute_window_start_ms: 0,
            panes: Vec::new(),
            audit: VecDeque::new(),
            outbox: VecDeque::new(),
        }
    }

    pub fn pair_code(&self) -> &str {
        &self.pair_code
    }

    pub fn is_paired(&self) -> bool {
        self.paired
    }

    pub fn audit_log(&self) -> &VecDeque<String> {
        &self.audit
    }

    fn now_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    fn log(&mut self, line: String) {
        if self.audit.len() >= 100 {
            self.audit.pop_front();
        }
        self.audit.push_back(line);
    }

    /// Attempt to pair with a code. Fails (and eventually locks) on bad codes —
    /// the code is the only auth, so brute force must be expensive.
    pub fn pair(&mut self, code: &str) -> Result<(), &'static str> {
        let now = Self::now_ms();
        if now < self.locked_until_ms {
            return Err("locked: too many failed attempts");
        }
        if code.trim() == self.pair_code {
            self.paired = true;
            self.failed_attempts = 0;
            self.log(format!("paired at {now}"));
            Ok(())
        } else {
            self.failed_attempts += 1;
            if self.failed_attempts >= MAX_PAIR_ATTEMPTS {
                self.locked_until_ms = now + 300_000; // 5 minutes
                self.log(format!("locked after {} failed attempts", self.failed_attempts));
                return Err("locked: too many failed attempts");
            }
            Err("wrong code")
        }
    }

    /// Answers waiting to be written into their pane's PTY (drained by the UI).
    pub fn drain_outbox(&mut self) -> Vec<(String, Vec<u8>)> {
        self.outbox.drain(..).collect()
    }

    pub fn unpair(&mut self) {
        self.paired = false;
        self.log("unpaired".into());
    }

    /// Refresh the pane snapshot the phone sees.
    pub fn set_panes(&mut self, panes: Vec<SteerPane>) {
        self.panes = panes;
    }

    pub fn panes(&self) -> &[SteerPane] {
        &self.panes
    }

    /// Panes that need a human decision right now.
    pub fn attention_panes(&self) -> Vec<&SteerPane> {
        self.panes
            .iter()
            .filter(|p| p.attention == "needs_attention" || p.attention == "failed")
            .collect()
    }

    /// Authorize an answer request: paired + rate limited. Returns the bytes to
    /// write into that pane's PTY.
    pub fn answer(&mut self, pane_id: &str, choice: &str) -> Result<&'static [u8], &'static str> {
        if !self.paired {
            return Err("not paired");
        }
        let now = Self::now_ms();
        if now - self.minute_window_start_ms >= 60_000 {
            self.minute_window_start_ms = now;
            self.answers_this_minute = 0;
        }
        if self.answers_this_minute >= MAX_ANSWERS_PER_MINUTE {
            return Err("rate limited");
        }
        if !self.panes.iter().any(|p| p.pane_id == pane_id) {
            return Err("unknown pane");
        }
        let bytes = match choice.trim().to_lowercase().as_str() {
            "y" | "yes" | "approve" => &b"y\r"[..],
            "n" | "no" | "deny" => &b"n\r"[..],
            _ => return Err("unknown choice"),
        };
        self.answers_this_minute += 1;
        self.log(format!("{now} answered {pane_id} with {choice}"));
        self.outbox.push_back((pane_id.to_string(), bytes.to_vec()));
        Ok(bytes)
    }
}

/// Build a pairing code from a CSPRNG-ish seed; fall back to time entropy when
/// the OS RNG is unavailable (still not guessable at 6 digits in 5 attempts).
pub fn make_pair_code() -> String {
    let mut seed = [0u8; 8];
    if getrandom::getrandom(&mut seed).is_err() {
        let t = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        seed.copy_from_slice(&t.to_le_bytes());
    }
    let mut n = u64::from_le_bytes(seed);
    let mut out = String::with_capacity(PAIR_CODE_LEN);
    for _ in 0..PAIR_CODE_LEN {
        out.push((b'0' + (n % 10) as u8) as char);
        n /= 10;
        if n == 0 {
            n = u64::from_le_bytes(seed).wrapping_mul(6364136223846793005).wrapping_add(1);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(id: &str) -> SteerPane {
        SteerPane {
            pane_id: id.into(),
            title: format!("pane {id}"),
            workspace: "repo-a".into(),
            branch: Some("feat/x".into()),
            attention: "needs_attention".into(),
            latest_words: Some("Allow the edit?".into()),
            queued: 0,
        }
    }

    #[test]
    fn test_pair_requires_the_code_and_locks_after_failures() {
        let mut s = SteerState::new("123456".into());
        assert_eq!(s.pair("000000"), Err("wrong code"));
        assert!(!s.is_paired());
        // MAX_PAIR_ATTEMPTS failures in total -> the last one locks
        for _ in 0..(MAX_PAIR_ATTEMPTS - 2) {
            assert_eq!(s.pair("000000"), Err("wrong code"));
        }
        assert_eq!(s.pair("000000"), Err("locked: too many failed attempts"));
        // even the right code is refused while locked
        assert_eq!(s.pair("123456"), Err("locked: too many failed attempts"));
    }

    #[test]
    fn test_right_code_pairs_and_unpairs() {
        let mut s = SteerState::new("654321".into());
        assert!(s.pair(" 654321 ").is_ok());
        assert!(s.is_paired());
        s.unpair();
        assert!(!s.is_paired());
    }

    #[test]
    fn test_answer_requires_pair_known_pane_and_known_choice() {
        let mut s = SteerState::new("111111".into());
        s.set_panes(vec![pane("p1")]);
        assert_eq!(s.answer("p1", "y"), Err("not paired"));

        s.pair("111111").unwrap();
        assert_eq!(s.answer("p9", "y"), Err("unknown pane"));
        assert_eq!(s.answer("p1", "maybe"), Err("unknown choice"));
        assert_eq!(s.answer("p1", "approve"), Ok(&b"y\r"[..]));
        assert_eq!(s.answer("p1", "n"), Ok(&b"n\r"[..]));
    }

    #[test]
    fn test_attention_panes_filter() {
        let mut s = SteerState::new("222222".into());
        s.set_panes(vec![
            pane("p1"),
            SteerPane {
                attention: "working".into(),
                ..pane("p2")
            },
        ]);
        assert_eq!(s.attention_panes().len(), 1);
        assert_eq!(s.attention_panes()[0].pane_id, "p1");
    }

    #[test]
    fn test_pair_code_is_six_digits() {
        for _ in 0..20 {
            let c = make_pair_code();
            assert_eq!(c.len(), PAIR_CODE_LEN);
            assert!(c.chars().all(|ch| ch.is_ascii_digit()));
        }
    }

    #[test]
    fn test_audit_log_is_bounded() {
        let mut s = SteerState::new("333333".into());
        s.pair("333333").unwrap();
        s.set_panes(vec![pane("p1")]);
        for _ in 0..150 {
            let _ = s.answer("p1", "y");
        }
        assert!(s.audit_log().len() <= 100);
    }
}