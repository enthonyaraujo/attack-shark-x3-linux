//! Serialize mouse reads on connect, after writes and on user request.
//! A reconnect invalidates even a pending result for the same hidraw path.

use super::{ConnectionType, DeviceManager, MouseSettings};
use anyhow::{anyhow, Result};
use std::ffi::{CStr, CString};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(crate) struct ReceiverSync {
    target: Option<(CString, ConnectionType)>,
    pending: Option<Receiver<Result<MouseSettings>>>,
    stale: bool,
    requested: bool,
    sleeping: bool,
    pub failed: bool,
}

impl ReceiverSync {
    pub fn observe(&mut self, target: Option<(&CStr, ConnectionType)>, sleeping: bool) -> bool {
        let changed = target != self.target.as_ref().map(|(p, c)| (p.as_c_str(), *c));
        if changed {
            self.target = target.map(|(p, c)| (p.to_owned(), c));
            self.stale = self.pending.is_some();
            self.requested = target.is_some();
            self.failed = false;
        } else if (self.failed || self.busy()) && self.sleeping && !sleeping {
            // A wake can arrive before the worker publishes its error.
            self.requested = true;
        }
        self.sleeping = sleeping;
        changed
    }

    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn use_local(&mut self) {
        self.requested = false;
        self.failed = false;
    }

    pub fn start(&mut self, ctx: &eframe::egui::Context, manual: bool) {
        if self.busy() || self.sleeping || (!manual && !self.requested) {
            return;
        }
        let Some((path, connection)) = self.target.clone() else {
            return;
        };
        self.use_local();
        let (tx, rx) = mpsc::channel();
        let repaint = ctx.clone();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(DeviceManager::read_mouse(&path, connection));
            repaint.request_repaint();
        });
    }

    #[cfg(test)]
    pub(crate) fn queue_result(&mut self, result: Result<MouseSettings>) {
        assert!(!self.busy());
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        tx.send(result).unwrap();
    }

    pub fn poll(&mut self) -> Option<Result<MouseSettings>> {
        let result = match self.pending.as_ref()?.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(anyhow!("Mouse reader stopped")),
            Ok(result) => result,
        };
        self.pending = None;
        if std::mem::take(&mut self.stale) {
            return None;
        }
        self.failed = result.is_err();
        if !self.failed {
            self.requested = false;
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disconnected_reader_cannot_publish_to_reused_path() {
        let mut sync = ReceiverSync::default();
        let path = Some((c"/dev/test", ConnectionType::Wireless24G));
        assert!(sync.observe(path, false));
        assert!(sync.requested);
        let (tx, rx) = mpsc::channel();
        sync.pending = Some(rx);
        sync.observe(None, false);
        sync.observe(path, false);
        tx.send(Err(anyhow!("old device"))).unwrap();
        assert!(sync.poll().is_none());
        assert!(sync.requested && !sync.busy() && !sync.failed);
    }

    #[test]
    fn switching_transport_on_the_same_path_discards_the_pending_read() {
        let mut sync = ReceiverSync::default();
        sync.observe(Some((c"/dev/test", ConnectionType::Wireless24G)), false);
        sync.queue_result(Err(anyhow!("old receiver")));
        assert!(sync.observe(Some((c"/dev/test", ConnectionType::WiredUsb)), false));
        assert!(sync.poll().is_none());
        assert!(sync.requested && !sync.busy() && !sync.failed);
    }

    #[test]
    fn wake_during_a_failed_read_queues_one_retry() {
        let mut sync = ReceiverSync::default();
        let path = Some((c"/dev/test", ConnectionType::Wireless24G));
        sync.observe(path, false);
        sync.use_local();
        let (tx, rx) = mpsc::channel();
        sync.pending = Some(rx);
        sync.observe(path, true);
        sync.observe(path, false);
        tx.send(Err(anyhow!("timeout"))).unwrap();
        assert!(sync.poll().unwrap().is_err());
        assert!(sync.requested);
    }

    #[test]
    fn only_retry_failed_reads_on_wake_until_local_apply() {
        let mut sync = ReceiverSync::default();
        let path = Some((c"/dev/test", ConnectionType::Wireless24G));
        sync.observe(path, false);
        sync.requested = false;
        sync.queue_result(Err(anyhow!("timeout")));
        assert!(sync.poll().unwrap().is_err());
        sync.observe(path, false);
        assert!(!sync.requested);
        sync.observe(path, true);
        sync.observe(path, false);
        assert!(sync.requested);
        sync.use_local();
        sync.observe(path, true);
        sync.observe(path, false);
        assert!(!sync.requested);
    }
}

#[cfg(test)]
#[test]
#[ignore = "requires an awake physical X3 and its 2.4 GHz receiver"]
fn read_wireless_snapshot_with_gui_handles_open() {
    check_physical_read(ConnectionType::Wireless24G);
}

#[cfg(test)]
#[test]
#[ignore = "requires a physical X3 connected by USB cable"]
fn read_wired_snapshot_with_gui_handles_open() {
    check_physical_read(ConnectionType::WiredUsb);
}

#[cfg(test)]
fn check_physical_read(connection: ConnectionType) {
    let mut manager = DeviceManager::new();
    manager.refresh_connection();
    let target = manager.readback_target().expect("Connect the X3");
    assert_eq!(target.1, connection);
    let mut sync = ReceiverSync::default();
    let ctx = eframe::egui::Context::default();
    assert!(sync.observe(Some(target), false));
    sync.start(&ctx, false);
    assert!(sync.busy());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        manager.poll_battery();
        if let Some(result) = sync.poll() {
            eprintln!("Battery during read: {:?}", manager.battery_status);
            let settings = result.unwrap();
            assert_eq!(settings.sensor.dpi_stages.len(), 6);
            assert!(!sync.busy());
            sync.start(&ctx, false);
            assert!(!sync.busy(), "must not read again on every frame");
            break;
        }
        assert!(std::time::Instant::now() < deadline, "Read timed out");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
