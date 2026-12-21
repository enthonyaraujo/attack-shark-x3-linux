//! Device connection and HID interaction module.

pub mod manager;
mod readback;
mod transport;

pub use manager::{ConnectionType, DeviceManager};
pub use readback::MouseSettings;
