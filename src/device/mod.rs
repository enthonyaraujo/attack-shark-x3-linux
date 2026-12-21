//! Device connection and HID interaction module.

pub mod manager;
mod readback;
pub(crate) mod sync;
mod transport;

pub use manager::{ConnectionType, DeviceManager};
pub use readback::MouseSettings;
