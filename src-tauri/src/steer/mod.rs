//! LAN steering: let a phone on the same network see which agent panes need a
//! human and answer their prompts — without an account, a relay or the cloud.

pub mod server;
pub mod transport;

pub use server::{SteerPane, SteerState};
