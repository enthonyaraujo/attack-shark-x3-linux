//! HID Device Manager for Attack Shark X3.

use anyhow::{anyhow, Context, Result};
use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::thread::sleep;
use std::time::Duration;
use tracing::{debug, info, warn};

use crate::protocol::{
    constants::*,
    ApplyBurst, BatteryStatus, DeviceMacro,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionType {
    Disconnected,
    Wireless24G,
    WiredUsb,
    PermissionDenied,
}

impl ConnectionType {
    pub fn is_connected(&self) -> bool {
        matches!(self, Self::Wireless24G | Self::WiredUsb)
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Disconnected => "Disconnected",
            Self::Wireless24G => "Connected (2.4G Wireless)",
            Self::WiredUsb => "Connected (USB Cable)",
            Self::PermissionDenied => "Access Denied (udev rule needed)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EnumeratedDevice {
    pub vendor_id: u16,
    pub product_id: u16,
    pub interface_number: i32,
    pub usage_page: u16,
    pub path: CString,
}

#[derive(Debug, Clone)]
pub(crate) struct OpenDeviceError {
    pub message: String,
    pub permission_denied: bool,
}

pub(crate) trait HidHandle {
    fn send_feature_report(&self, report: &[u8]) -> Result<()>;
    fn get_feature_report(&self, buf: &mut [u8]) -> Result<usize>;
    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize>;
    fn set_blocking_mode(&self, blocking: bool) -> Result<()>;
}

pub(crate) trait HidBackend {
    fn enumerate(&mut self) -> Result<Vec<EnumeratedDevice>>;
    fn open_path(&mut self, path: &CStr) -> std::result::Result<Box<dyn HidHandle>, OpenDeviceError>;
    fn wait(&self, duration: Duration) {
        sleep(duration);
    }
}

struct SystemHidHandle(hidapi::HidDevice);

impl HidHandle for SystemHidHandle {
    fn send_feature_report(&self, report: &[u8]) -> Result<()> {
        self.0.send_feature_report(report).map_err(Into::into)
    }

    fn get_feature_report(&self, buf: &mut [u8]) -> Result<usize> {
        self.0.get_feature_report(buf).map_err(Into::into)
    }

    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        self.0.read_timeout(buf, timeout_ms).map_err(Into::into)
    }

    fn set_blocking_mode(&self, blocking: bool) -> Result<()> {
        self.0.set_blocking_mode(blocking).map_err(Into::into)
    }
}

#[derive(Default)]
struct SystemHidBackend {
    api: Option<hidapi::HidApi>,
}

impl SystemHidBackend {
    fn ensure_api(&mut self) -> Result<&mut hidapi::HidApi> {
        if self.api.is_none() {
            let api = hidapi::HidApi::new().context("Failed to initialize HID API")?;
            self.api = Some(api);
        }
        Ok(self.api.as_mut().unwrap())
    }
}

impl HidBackend for SystemHidBackend {
    fn enumerate(&mut self) -> Result<Vec<EnumeratedDevice>> {
        let api = self.ensure_api()?;
        // A stale enumeration cannot establish that a write still targets this X3.
        api.refresh_devices()
            .context("HID refresh devices failed")?;
        Ok(api
            .device_list()
            .map(|info| EnumeratedDevice {
                vendor_id: info.vendor_id(),
                product_id: info.product_id(),
                interface_number: info.interface_number(),
                usage_page: info.usage_page(),
                path: info.path().to_owned(),
            })
            .collect())
    }

    fn open_path(&mut self, path: &CStr) -> std::result::Result<Box<dyn HidHandle>, OpenDeviceError> {
        let api = self.ensure_api().map_err(|e| OpenDeviceError {
            message: e.to_string(),
            permission_denied: false,
        })?;
        match api.open_path(path) {
            Ok(dev) => Ok(Box::new(SystemHidHandle(dev))),
            Err(e) => {
                let open_error = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(std::ffi::OsStr::from_bytes(path.to_bytes()))
                    .err();
                let lower = e.to_string().to_lowercase();
                let permission_denied = open_error
                    .is_some_and(|err| err.kind() == std::io::ErrorKind::PermissionDenied)
                    || lower.contains("permission")
                    || lower.contains("access denied")
                    || lower.contains("not permitted");
                Err(OpenDeviceError {
                    message: e.to_string(),
                    permission_denied,
                })
            }
        }
    }
}

pub struct DeviceManager {
    backend: Box<dyn HidBackend>,
    config_device: Option<Box<dyn HidHandle>>,
    config_path: Option<CString>,
    status_device: Option<Box<dyn HidHandle>>,
    status_path: Option<CString>,
    active_pid: Option<u16>,
    config_generation: u64,
    pub connection_type: ConnectionType,
    pub battery_status: Option<BatteryStatus>,
    pub last_error: Option<String>,
}

impl Default for DeviceManager {
    fn default() -> Self {
        Self {
            backend: Box::new(SystemHidBackend::default()),
            config_device: None,
            config_path: None,
            status_device: None,
            status_path: None,
            active_pid: None,
            config_generation: 0,
            connection_type: ConnectionType::Disconnected,
            battery_status: None,
            last_error: None,
        }
    }
}

struct SelectedTarget {
    pid: u16,
    connection_type: ConnectionType,
    config_path: Option<CString>,
    status_path: Option<CString>,
}

fn select_target(devices: &[EnumeratedDevice]) -> Option<SelectedTarget> {
    let has_wired = devices
        .iter()
        .any(|d| d.vendor_id == VENDOR_ID && d.product_id == PRODUCT_ID_WIRED);
    let has_wireless = devices
        .iter()
        .any(|d| d.vendor_id == VENDOR_ID && d.product_id == PRODUCT_ID_24G);

    let (pid, connection_type) = if has_wired {
        (PRODUCT_ID_WIRED, ConnectionType::WiredUsb)
    } else if has_wireless {
        (PRODUCT_ID_24G, ConnectionType::Wireless24G)
    } else {
        return None;
    };

    let matching: Vec<&EnumeratedDevice> = devices
        .iter()
        .filter(|d| d.vendor_id == VENDOR_ID && d.product_id == pid)
        .collect();

    // Primary: Usage Page 0x000B (Configuration Feature collection on MI_02).
    // Fallbacks: USB Interface 2 when report descriptor usage is 0, or Usage Page 0x000A
    // which shares the same composite hidraw node on Linux (including uhid where iface == -1).
    let config_path = matching
        .iter()
        .find(|d| d.usage_page == CONFIG_USAGE_PAGE)
        .or_else(|| matching.iter().find(|d| d.interface_number == 2))
        .or_else(|| matching.iter().find(|d| d.usage_page == STATUS_USAGE_PAGE))
        .map(|d| d.path.clone());

    let status_path = matching
        .iter()
        .find(|d| d.usage_page == STATUS_USAGE_PAGE)
        .map(|d| d.path.clone());

    Some(SelectedTarget {
        pid,
        connection_type,
        config_path,
        status_path,
    })
}

impl DeviceManager {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub(crate) fn with_backend(backend: Box<dyn HidBackend>) -> Self {
        Self {
            backend,
            ..Self::default()
        }
    }

    fn reset_handles(&mut self) {
        self.config_device = None;
        self.config_path = None;
        self.status_device = None;
        self.status_path = None;
        self.active_pid = None;
        self.battery_status = None;
    }

    fn missing_config_error(&self) -> anyhow::Error {
        match self.connection_type {
            ConnectionType::PermissionDenied => anyhow!(
                "Mouse access denied: grant device permissions or reload udev rules"
            ),
            _ => {
                if let Some(err) = &self.last_error {
                    anyhow!("Mouse configuration interface unavailable: {}", err)
                } else {
                    anyhow!(
                        "Mouse configuration interface not connected (use the 2.4G receiver or USB cable)"
                    )
                }
            }
        }
    }

    /// Refresh device detection and try to connect to the configuration interface
    pub fn refresh_connection(&mut self) -> ConnectionType {
        let devices = match self.backend.enumerate() {
            Ok(devices) => devices,
            Err(e) => {
                self.reset_handles();
                self.last_error = Some(e.to_string());
                self.connection_type = ConnectionType::Disconnected;
                return self.connection_type;
            }
        };

        for device_info in devices.iter().filter(|d| d.vendor_id == VENDOR_ID) {
            debug!(
                "Found device: VID={:04x} PID={:04x} iface={} usage_page={:04x} path={:?}",
                device_info.vendor_id,
                device_info.product_id,
                device_info.interface_number,
                device_info.usage_page,
                device_info.path
            );
        }

        let Some(target) = select_target(&devices) else {
            self.reset_handles();
            self.last_error = None;
            self.connection_type = ConnectionType::Disconnected;
            return self.connection_type;
        };

        // Drop cached handles whenever the active transport PID or devnode path changes.
        if self.active_pid != Some(target.pid) {
            self.battery_status = None;
        }
        if self.active_pid != Some(target.pid) || self.config_path != target.config_path {
            self.config_device = None;
            self.config_path = None;
        }
        if self.active_pid != Some(target.pid) || self.status_path != target.status_path {
            self.status_device = None;
            self.status_path = None;
        }
        self.active_pid = Some(target.pid);

        let mut permission_error = false;

        // Open config device
        if self.config_device.is_none() {
            if let Some(path) = target.config_path {
                match self.backend.open_path(&path) {
                    Ok(dev) => {
                        info!("Connected to Attack Shark X3 config interface at {:?}", path);
                        self.config_generation += 1;
                        self.config_device = Some(dev);
                        self.config_path = Some(path);
                        self.last_error = None;
                    }
                    Err(e) => {
                        warn!("Could not open config interface {:?}: {}", path, e.message);
                        if e.permission_denied {
                            permission_error = true;
                        }
                        self.last_error = Some(e.message);
                    }
                }
            } else {
                self.last_error = Some("Configuration HID collection not ready".into());
            }
        }

        // Open status device (for battery)
        if self.status_device.is_none() {
            if let Some(path) = target.status_path {
                if let Ok(dev) = self.backend.open_path(&path) {
                    let _ = dev.set_blocking_mode(false);
                    self.status_device = Some(dev);
                    self.status_path = Some(path);
                }
            }
        }

        if permission_error {
            self.connection_type = ConnectionType::PermissionDenied;
        } else if self.config_device.is_some() {
            self.connection_type = target.connection_type;
        } else {
            self.connection_type = ConnectionType::Disconnected;
        }

        self.connection_type
    }

    /// Drain queued status input reports and keep the latest valid battery reading.
    pub fn poll_battery(&mut self) -> Option<BatteryStatus> {
        if self.connection_type == ConnectionType::WiredUsb {
            self.battery_status = None;
            return None;
        }

        const MAX_DRAIN_READS: usize = 32;
        let mut buf = [0u8; 16];
        let first_read = {
            let dev = self.status_device.as_ref().or(self.config_device.as_ref())?;
            dev.read_timeout(&mut buf, 10)
        };

        let mut bytes_read = match first_read {
            Ok(n) => n,
            Err(e) => {
                debug!("HID status handle disconnected ({}), refreshing connection", e);
                self.reset_handles();
                self.refresh_connection();
                let dev = self.status_device.as_ref().or(self.config_device.as_ref())?;
                dev.read_timeout(&mut buf, 10).ok()?
            }
        };

        let mut reads_done = 0usize;
        while bytes_read > 0 {
            if bytes_read >= 5 {
                if let Some(status) = BatteryStatus::parse(&buf[..bytes_read]) {
                    self.battery_status = Some(status);
                }
            }
            reads_done += 1;
            if reads_done >= MAX_DRAIN_READS {
                break;
            }
            let Some(dev) = self.status_device.as_ref().or(self.config_device.as_ref()) else {
                break;
            };
            match dev.read_timeout(&mut buf, 0) {
                Ok(n) => bytes_read = n,
                Err(_) => break,
            }
        }
        self.battery_status
    }

    pub(crate) fn readback_target(&self) -> Option<(&CStr, ConnectionType)> {
        self.config_path
            .as_deref()
            .filter(|_| self.connection_type.is_connected())
            .map(|path| (path, self.connection_type))
    }

    /// The worker must reopen the same path and transport that triggered the read.
    pub(crate) fn read_mouse(
        path: &CStr,
        connection: ConnectionType,
    ) -> Result<super::MouseSettings> {
        let mut manager = Self::new();
        manager.refresh_connection();
        anyhow::ensure!(
            manager.readback_target() == Some((path, connection)),
            "Mouse connection changed before read"
        );
        manager.read_settings()
    }

    /// No apply, profile writes or permission changes.
    pub fn diagnose_readback(&mut self) -> Result<super::MouseSettings> {
        self.refresh_connection();
        self.read_settings()
    }

    fn read_settings(&self) -> Result<super::MouseSettings> {
        let dev = self.config_device.as_deref().ok_or_else(|| self.missing_config_error())?;
        super::readback::probe(dev, self.backend.as_ref(), self.connection_type)
    }

    /// A reopened handle is a new session, even if Linux reused the hidraw path.
    pub(crate) fn connection_id(&self) -> Option<u64> {
        self.config_device.as_ref().map(|_| self.config_generation)
    }

    fn refresh_for_write(&mut self, expected: Option<u64>) -> Result<()> {
        self.refresh_connection();
        if self.config_device.is_none() {
            return Err(self.missing_config_error());
        }
        if let Some(id) = expected {
            anyhow::ensure!(
                self.connection_id() == Some(id),
                "Mouse connection changed. Review settings and try again."
            );
        }
        Ok(())
    }

    /// Send full configuration burst to mouse
    pub fn send_burst(&mut self, burst: &ApplyBurst) -> Result<()> {
        self.send_burst_for(burst, None)
    }

    /// A GUI write must never follow a reconnect or retry on a different handle.
    pub(crate) fn send_burst_for(
        &mut self,
        burst: &ApplyBurst,
        expected: Option<u64>,
    ) -> Result<()> {
        let previous = self.connection_id();
        self.refresh_for_write(expected)?;
        let reused_cached = expected.is_none() && self.connection_id() == previous;

        let mut reports_sent = 0usize;
        let first_result = {
            let dev = self.config_device.as_ref().unwrap();
            let backend = &self.backend;
            super::transport::send_burst(
                self.connection_type,
                burst,
                |report| {
                    dev.send_feature_report(report)?;
                    reports_sent += 1;
                    Ok(())
                },
                |delay| backend.wait(delay),
            )
        };

        match first_result {
            Ok(()) => Ok(()),
            Err(err) => {
                self.reset_handles();
                if reused_cached && reports_sent == 0 && !super::transport::stalled(&err) {
                    info!("Cached HID handle failed on initial write; reopening device and retrying");
                    self.refresh_connection();
                    if let Some(dev) = self.config_device.as_ref() {
                        let backend = &self.backend;
                        let retry = super::transport::send_burst(
                            self.connection_type,
                            burst,
                            |report| dev.send_feature_report(report),
                            |delay| backend.wait(delay),
                        );
                        if retry.is_err() {
                            self.reset_handles();
                        }
                        return retry;
                    }
                }
                Err(err)
            }
        }
    }

    /// Stage the mapping in memory. Publish it locally only after the last page succeeds.
    pub fn assign_macro(
        &mut self,
        buttons: &mut crate::protocol::ButtonConfig,
        button: usize,
        item: &DeviceMacro,
    ) -> Result<()> {
        self.assign_macro_for(buttons, button, item, None)
            .map(|_| ())
    }

    pub(crate) fn assign_macro_for(
        &mut self,
        buttons: &mut crate::protocol::ButtonConfig,
        button: usize,
        item: &DeviceMacro,
        expected: Option<u64>,
    ) -> Result<[u8; LEN_REPORT_BUTTONS]> {
        use crate::protocol::{
            build_buttons_report,
            buttons::{button_hardware_macro_block, ButtonAction},
        };
        let block = button_hardware_macro_block(button).context("Invalid button")?;
        let mut next = buttons.clone();
        *next.action_mut(button).context("Invalid button")? = ButtonAction::Macro { slot: block };
        let mapping = build_buttons_report(&next)?;
        self.send_macro(item, block, Some(&mapping), expected)?;
        *buttons = next;
        Ok(mapping)
    }

    pub fn upload_macro(&mut self, dev_macro: &DeviceMacro) -> Result<()> {
        self.upload_macro_to_button(dev_macro, MACRO_BLOCK_ID)
    }

    pub fn upload_macro_to_button(&mut self, item: &DeviceMacro, block: u8) -> Result<()> {
        self.send_macro(item, block, None, None)
    }

    /// Called only after the entire local profile was checked and its button
    /// table sent. Never retry pages on a new handle, even at the same path.
    pub(crate) fn upload_bindings_for(
        &mut self,
        bindings: &[crate::profiles::MacroBinding],
        already_sent: Option<usize>,
        expected: u64,
    ) -> Result<()> {
        for binding in bindings {
            if Some(binding.button) == already_sent {
                continue;
            }
            let block = crate::protocol::buttons::button_hardware_macro_block(binding.button)
                .context("Invalid macro target")?;
            self.send_macro(&binding.sequence, block, None, Some(expected))
                .with_context(|| format!("Button {} macro incomplete", binding.button))?;
        }
        Ok(())
    }

    fn send_macro(
        &mut self,
        item: &DeviceMacro,
        block: u8,
        mapping: Option<&[u8]>,
        expected: Option<u64>,
    ) -> Result<()> {
        let (first, second, last) = item.build_chunks_for_block(block)?;
        let previous = self.config_path.clone();
        let was_open = self.config_device.is_some();
        self.refresh_for_write(expected)?;
        let mut retry = expected.is_none() && was_open && previous == self.config_path;
        loop {
            let dev = self.config_device.as_deref().ok_or_else(|| self.missing_config_error())?;
            let mut started = false;
            let result = super::transport::send_macro(
                self.connection_type, mapping, [&first, &second, &last],
                |packet| {
                    dev.send_feature_report(packet)?;
                    started = true;
                    Ok(())
                },
                |delay| self.backend.wait(delay),
            );
            if let Err(error) = result {
                self.reset_handles();
                if started {
                    return Err(error.context("Partial macro transfer; check the button before use"));
                }
                if retry && !super::transport::stalled(&error) {
                    retry = false;
                    self.refresh_connection();
                    if self.config_path == previous {
                        continue;
                    }
                }
                return Err(error);
            }
            return Ok(());
        }
    }

}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::protocol::{
        macro_upload::MacroEvent, ButtonConfig, PollingRate, PowerConfig, SensorConfig,
    };
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    #[derive(Default)]
    struct SharedMockState {
        devices: Vec<EnumeratedDevice>,
        fail_enumeration: bool,
        open_results: HashMap<CString, Vec<std::result::Result<Rc<MockHandleState>, OpenDeviceError>>>,
        opened_paths: Vec<CString>,
        waits: Vec<Duration>,
    }

    pub(crate) struct MockHandleState {
        label: String,
        alive: RefCell<bool>,
        pub(crate) writes: RefCell<Vec<Vec<u8>>>,
        reads: RefCell<Vec<Result<Vec<u8>>>>,
        send_errors: RefCell<Vec<anyhow::Error>>,
        pub(crate) fail_on_write: std::cell::Cell<Option<usize>>,
        features: RefCell<Vec<(u8, usize)>>,
    }

    impl MockHandleState {
        fn new(label: &str) -> Rc<Self> {
            Rc::new(Self {
                label: label.to_string(),
                alive: RefCell::new(true),
                writes: RefCell::new(Vec::new()),
                reads: RefCell::new(Vec::new()),
                send_errors: RefCell::default(),
                fail_on_write: std::cell::Cell::default(),
                features: RefCell::default(),
            })
        }

        fn disconnect(&self) {
            *self.alive.borrow_mut() = false;
        }
    }

    struct MockHandle(Rc<MockHandleState>);

    impl HidHandle for MockHandle {
        fn send_feature_report(&self, report: &[u8]) -> Result<()> {
            if !*self.0.alive.borrow() {
                return Err(anyhow!("ioctl(SFEATURE): No such device ({})", self.0.label));
            }
            self.0.writes.borrow_mut().push(report.to_vec());
            if self.0.fail_on_write.get() == Some(self.0.writes.borrow().len()) {
                return Err(anyhow!("Transfer interrupted"));
            }
            if let Some(error) = self.0.send_errors.borrow_mut().pop() {
                return Err(error);
            }
            Ok(())
        }

        fn get_feature_report(&self, buf: &mut [u8]) -> Result<usize> {
            self.0.features.borrow_mut().push((buf[0], buf.len()));
            self.read_timeout(buf, 0)
        }

        fn read_timeout(&self, buf: &mut [u8], _timeout_ms: i32) -> Result<usize> {
            if !*self.0.alive.borrow() {
                return Err(anyhow!("hid_read_timeout: unexpected poll error (device disconnected)"));
            }
            let mut reads = self.0.reads.borrow_mut();
            if reads.is_empty() {
                return Ok(0);
            }
            let next = reads.remove(0)?;
            let len = next.len().min(buf.len());
            buf[..len].copy_from_slice(&next[..len]);
            Ok(len)
        }

        fn set_blocking_mode(&self, _blocking: bool) -> Result<()> {
            Ok(())
        }
    }

    struct MockBackend(Rc<RefCell<SharedMockState>>);

    impl HidBackend for MockBackend {
        fn enumerate(&mut self) -> Result<Vec<EnumeratedDevice>> {
            anyhow::ensure!(!self.0.borrow().fail_enumeration, "Enumeration unavailable");
            Ok(self.0.borrow().devices.clone())
        }

        fn open_path(&mut self, path: &CStr) -> std::result::Result<Box<dyn HidHandle>, OpenDeviceError> {
            let mut state = self.0.borrow_mut();
            let key = path.to_owned();
            state.opened_paths.push(key.clone());
            if let Some(queue) = state.open_results.get_mut(&key) {
                if !queue.is_empty() {
                    let res = if queue.len() > 1 {
                        queue.remove(0)
                    } else {
                        queue[0].clone()
                    };
                    return res.map(|h| Box::new(MockHandle(h)) as Box<dyn HidHandle>);
                }
            }
            Err(OpenDeviceError {
                message: format!("No mock handle configured for {:?}", path),
                permission_denied: false,
            })
        }

        fn wait(&self, duration: Duration) {
            self.0.borrow_mut().waits.push(duration);
        }
    }

    fn dev_entry(pid: u16, iface: i32, usage_page: u16, path: &str) -> EnumeratedDevice {
        EnumeratedDevice {
            vendor_id: VENDOR_ID,
            product_id: pid,
            interface_number: iface,
            usage_page,
            path: CString::new(path).unwrap(),
        }
    }

    pub(crate) fn connected_mouse(pid: u16) -> (DeviceManager, Rc<MockHandleState>) {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let handle = MockHandleState::new("X3");
        let device = dev_entry(pid, 2, CONFIG_USAGE_PAGE, "/dev/test");
        state
            .borrow_mut()
            .open_results
            .insert(device.path.clone(), vec![Ok(handle.clone())]);
        state.borrow_mut().devices.push(device);
        let mut manager = DeviceManager::with_backend(Box::new(MockBackend(state)));
        assert!(manager.refresh_connection().is_connected());
        (manager, handle)
    }

    fn queue_snapshot(handle: &MockHandleState) {
        let burst = sample_burst();
        let mut replies = handle.reads.borrow_mut();
        replies.push(Ok(vec![0xa0, 1]));
        replies.push(Ok(vec![11, 10, 1, 0x10, 0, 0x83, 1, 1, 0, 0]));
        for report in [burst.polling.as_slice(), &burst.sensor, &burst.power, &burst.buttons] {
            let mut frame = report.to_vec();
            frame[1] += 2;
            frame.extend([0, 0]);
            replies.push(Ok(vec![0xa0, 1]));
            replies.push(Ok(frame));
        }
    }

    #[test]
    fn incomplete_dpi_reply_with_valid_header_cannot_publish_a_profile() {
        let (mgr, handle) = connected_mouse(PRODUCT_ID_24G);
        queue_snapshot(&handle);
        // The FA60 returned 53/58 bytes with the expected header. Even a
        // valid checksum in that prefix cannot establish a complete frame.
        let mut replies = handle.reads.borrow_mut();
        let short = replies[5].as_ref().unwrap()[..53].to_vec();
        replies.truncate(4);
        for _ in 0..20 {
            replies.push(Ok(vec![0xa0, 1]));
            replies.push(Ok(short.clone()));
        }
        drop(replies);
        let err = mgr.read_settings().unwrap_err();
        assert!(err.to_string().contains("53/58"));
        let writes = handle.writes.borrow();
        assert!(writes.iter().all(|query| query[0] == 0xa0));
        assert_eq!(
            writes.iter().map(|q| q[1]).collect::<Vec<_>>(),
            [11, 6, 4, 4]
        );
    }

    #[test]
    fn readback_polls_again_before_resending_after_stale_or_short_data() {
        let (mgr, handle) = connected_mouse(PRODUCT_ID_24G);
        queue_snapshot(&handle);
        let mut replies = handle.reads.borrow_mut();
        replies.splice(2..2, [Ok(vec![0xa0, 1]), Ok(vec![0, 0])]);
        replies.splice(
            0..0,
            [Ok(vec![0xa0, 1]), Ok(vec![6, 11, 1, 1, 254, 0, 0, 0, 0, 0])],
        );
        drop(replies);
        assert_eq!(mgr.read_settings().unwrap().firmware, 0x1000);
        let writes = handle.writes.borrow();
        assert!(writes.iter().all(|query| query[0] == 0xa0));
        assert_eq!(
            writes.iter().map(|q| q[1]).collect::<Vec<_>>(),
            [11, 6, 4, 5, 8]
        );
    }

    #[test]
    fn wireless_stall_before_settings_or_assignment_recovers_on_the_same_handle() {
        for assigning in [false, true] {
            let (mut mgr, handle) = connected_mouse(PRODUCT_ID_24G);
            let id = mgr.connection_id();
            handle.send_errors.borrow_mut().extend([
                anyhow!("hidapi error: ioctl (SFEATURE): Broken pipe"),
                std::io::Error::from_raw_os_error(32).into(),
            ]);
            if assigning {
                let item = crate::macros::MacroItem::default().to_device_macro();
                mgr.assign_macro_for(&mut ButtonConfig::default(), 4, &item, id)
                    .unwrap();
            } else {
                mgr.send_burst_for(&sample_burst(), id).unwrap();
            }
            assert_eq!(mgr.connection_id(), id);
            let writes = handle.writes.borrow();
            let ids: Vec<_> = writes.iter().map(|r| r[0]).collect();
            assert_eq!(
                ids,
                if assigning {
                    [12, 12, 12, 8, 9, 9, 9]
                } else {
                    [12, 12, 12, 4, 5, 6, 8]
                }
            );
        }
    }

    #[test]
    fn stall_budget_is_bounded_even_for_cached_handles() {
        for pid in [PRODUCT_ID_24G, PRODUCT_ID_WIRED] {
            let (mut mgr, handle) = connected_mouse(pid);
            handle
                .send_errors
                .borrow_mut()
                .extend((0..8).map(|_| anyhow!("ioctl (SFEATURE): Broken pipe")));
            assert!(mgr.send_burst(&sample_burst()).is_err());
            assert_eq!(handle.writes.borrow().len(), 3);
            assert!(handle
                .writes
                .borrow()
                .iter()
                .all(|w| w == &crate::protocol::build_commit_report()));
        }
    }

    #[test]
    fn readback_recovers_from_stalls_and_late_status() {
        for mut prefix in [
            vec![Err(anyhow!("Broken pipe"))],
            vec![Ok(vec![0xa0, 1]), Err(anyhow!("Broken pipe"))],
            (0..10).map(|_| Ok(vec![0xa0, 0])).collect(),
        ] {
            let (mgr, handle) = connected_mouse(PRODUCT_ID_24G);
            handle
                .send_errors
                .borrow_mut()
                .extend([anyhow!("Broken pipe"), anyhow!("Broken pipe")]);
            handle.reads.borrow_mut().append(&mut prefix);
            queue_snapshot(&handle);
            assert_eq!(
                mgr.read_settings().unwrap().polling_rate,
                PollingRate::Hz500
            );
            assert!(handle.writes.borrow().iter().all(|q| q[0] == 0xa0));
        }
    }

    #[test]
    fn readback_only_resends_the_report_that_timed_out() {
        let (mgr, handle) = connected_mouse(PRODUCT_ID_24G);
        queue_snapshot(&handle);
        let stale = [
            Ok(vec![0xa0, 1]),
            Ok(vec![6, 11, 1, 1, 254, 0, 0, 0, 0, 0, 0]),
        ];
        handle.reads.borrow_mut().splice(
            4..4,
            stale.into_iter().chain((0..9).map(|_| Ok(vec![0xa0]))),
        );
        assert_eq!(mgr.read_settings().unwrap().sensor, SensorConfig::default());
        let writes = handle.writes.borrow();
        assert_eq!(
            writes.iter().map(|q| q[1]).collect::<Vec<_>>(),
            [11, 6, 4, 4, 5, 8]
        );
        assert_eq!(writes[2], writes[3]);
    }

    #[test]
    fn readback_bounds_persistent_stalls_and_rejects_wrong_profile() {
        let (mgr, handle) = connected_mouse(PRODUCT_ID_24G);
        handle
            .send_errors
            .borrow_mut()
            .extend((0..8).map(|_| anyhow!("Broken pipe")));
        assert!(mgr.read_settings().is_err());
        assert_eq!(handle.writes.borrow().len(), 3);
        assert!(handle.features.borrow().is_empty());

        let (mgr, handle) = connected_mouse(PRODUCT_ID_24G);
        for _ in 0..30 {
            handle.reads.borrow_mut().extend([
                Ok(vec![0xa0, 1]),
                Ok(vec![11, 10, 2, 0x10, 0, 0, 0, 0, 0, 0]),
            ]);
        }
        assert!(mgr.read_settings().is_err());
        assert_eq!(handle.writes.borrow().len(), 2);
    }

    #[test]
    fn readback_asks_for_version_before_polling_and_never_applies_settings() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let handle = MockHandleState::new("receiver");
        state.borrow_mut().devices.push(dev_entry(
            PRODUCT_ID_24G,
            2,
            CONFIG_USAGE_PAGE,
            "/dev/test",
        ));
        state
            .borrow_mut()
            .open_results
            .insert(CString::new("/dev/test").unwrap(), vec![Ok(handle.clone())]);
        handle.reads.borrow_mut().push(Ok(vec![0xa0, 0]));
        queue_snapshot(&handle);
        let mut mgr = DeviceManager::with_backend(Box::new(MockBackend(state.clone())));
        let settings = mgr.diagnose_readback().unwrap();
        assert_eq!((settings.firmware, settings.polling_rate), (0x1000, PollingRate::Hz500));
        assert_eq!(settings.sensor, SensorConfig::default());
        assert_eq!(settings.power, PowerConfig::default());
        assert_eq!(settings.buttons, ButtonConfig::default());
        assert_eq!(*handle.writes.borrow(), [
            [0xa0, 11, 8, 0, 1, 0, 0, 0],
            [0xa0, 6, 9, 0, 1, 0, 0, 0],
            [0xa0, 4, 56, 0, 1, 0, 0, 0],
            [0xa0, 5, 15, 0, 1, 0, 0, 0],
            [0xa0, 8, 59, 0, 1, 0, 0, 0],
        ]);
        assert_eq!(
            *handle.features.borrow(),
            [
                (0xa0, 8),
                (0xa0, 8),
                (11, 10),
                (0xa0, 8),
                (6, 11),
                (0xa0, 8),
                (4, 58),
                (0xa0, 8),
                (5, 17),
                (0xa0, 8),
                (8, 61),
            ]
        );
        assert_eq!(state.borrow().waits, [500, 100, 500, 500, 500, 500].map(Duration::from_millis));
    }

    #[test]
    fn fa60_capture_yields_one_complete_snapshot() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let handle = MockHandleState::new("FA60");
        let frames = [
            vec![11, 10, 1, 0x10, 0, 0x83, 1, 1, 0, 0],
            vec![6, 11, 1, 1, 254, 0, 0, 0, 0, 0, 0],
            crate::device::readback::CAPTURED_DPI.to_vec(),
            crate::device::readback::CAPTURED_POWER.to_vec(),
            vec![
                8, 61, 1, 2, 0, 0, 3, 0, 0, 4, 0, 0, 13, 0, 0, 60, 0, 0, 15, 0, 0,
                6, 0, 0, 5, 0, 0, 60, 0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0, 1, 0, 0,
                1, 0, 0, 1, 0, 0, 1, 0, 0, 10, 0, 0, 9, 0, 0, 0, 194, 0, 0,
            ],
        ];
        for frame in frames {
            handle.reads.borrow_mut().extend([Ok(vec![0xa0, 1]), Ok(frame)]);
        }
        let settings = crate::device::readback::probe(
            &MockHandle(handle),
            &MockBackend(state),
            ConnectionType::Wireless24G,
        )
        .unwrap();
        assert_eq!(settings.polling_rate, PollingRate::Hz1000);
        assert_eq!(settings.sensor.dpi_stages[settings.sensor.active_stage], 800);
        assert_eq!(settings.power.key_debounce_ms, 8);
        assert_eq!(settings.buttons, ButtonConfig::default());
    }

    fn queue_usb_snapshot(handle: &MockHandleState) {
        queue_snapshot(handle);
        for reply in handle.reads.borrow_mut().iter_mut().skip(1).step_by(2) {
            let frame = reply.as_mut().unwrap();
            frame[1] -= 2;
            frame.truncate(usize::from(frame[1]));
        }
    }

    #[test]
    fn wired_readback_uses_logical_lengths_and_never_sends_settings() {
        let (mut mgr, handle) = connected_mouse(PRODUCT_ID_WIRED);
        queue_usb_snapshot(&handle);
        handle
            .send_errors
            .borrow_mut()
            .push(std::io::Error::from_raw_os_error(32).into());
        let settings = mgr.diagnose_readback().unwrap();
        assert_eq!(settings.firmware, 0x1000);
        assert_eq!(settings.sensor, SensorConfig::default());
        assert_eq!(settings.buttons, ButtonConfig::default());
        assert_eq!(settings.power, PowerConfig::default());
        assert_eq!(settings.polling_rate, PollingRate::Hz500);
        let writes = handle.writes.borrow();
        assert_eq!(writes.len(), 6);
        assert_eq!(writes[0], writes[1]);
        for (query, (id, len)) in
            writes[1..]
                .iter()
                .zip([(11, 8), (6, 9), (4, 56), (5, 15), (8, 59)])
        {
            assert_eq!(query, &[0xa0, id, len, 0, 1, 0, 0, 0]);
        }
        assert_eq!(
            *handle.features.borrow(),
            [
                (0xa0, 8),
                (11, 8),
                (0xa0, 8),
                (6, 9),
                (0xa0, 8),
                (4, 56),
                (0xa0, 8),
                (5, 15),
                (0xa0, 8),
                (8, 59),
            ]
        );
    }

    #[test]
    fn wired_readback_rejects_wireless_lengths_short_frames_and_bad_checksums() {
        for fault in 0..4 {
            let (mgr, handle) = connected_mouse(PRODUCT_ID_WIRED);
            queue_usb_snapshot(&handle);
            {
                let mut replies = handle.reads.borrow_mut();
                let buttons = replies.last_mut().unwrap().as_mut().unwrap();
                match fault {
                    0 => buttons[1] += 2,
                    1 => buttons.truncate(58),
                    2 => buttons[2] = 2,
                    _ => buttons[3] ^= 1,
                }
            }
            assert!(mgr.read_settings().is_err());
            assert!(handle.writes.borrow().iter().all(|q| q[0] == 0xa0));
        }
    }

    #[test]
    fn a_lost_device_clears_the_previous_sleep_signal() {
        let (mut mgr, _) = connected_mouse(PRODUCT_ID_24G);
        mgr.battery_status = BatteryStatus::parse(&[3, 16, 64, 0, 8]);
        assert!(mgr.battery_status.unwrap().is_sleeping);
        mgr.reset_handles();
        assert!(mgr.battery_status.is_none());
    }

    #[test]
    fn readback_aborts_on_disconnect_without_resending() {
        let (mgr, handle) = connected_mouse(PRODUCT_ID_24G);
        handle
            .reads
            .borrow_mut()
            .push(Err(hidapi::HidError::HidApiError {
                message: "ioctl (GFEATURE): No such device".into(),
            }
            .into()));
        assert!(mgr.read_settings().is_err());
        assert_eq!(handle.writes.borrow().len(), 1);
        let (mgr, handle) = connected_mouse(PRODUCT_ID_24G);
        handle
            .send_errors
            .borrow_mut()
            .push(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into());
        assert!(mgr.read_settings().is_err());
        assert_eq!(handle.writes.borrow().len(), 1);
    }

    #[test]
    fn readback_waits_for_late_firmware_without_restarting_other_reports() {
        let (mgr, handle) = connected_mouse(PRODUCT_ID_24G);
        handle
            .reads
            .borrow_mut()
            .extend((0..23).map(|_| Ok(vec![0xa0, 0])));
        queue_snapshot(&handle);
        assert_eq!(mgr.read_settings().unwrap().firmware, 0x1000);
        assert_eq!(handle.writes.borrow().len(), 6);
    }

    #[test]
    fn readback_stops_after_two_status_timeouts() {
        let (mgr, handle) = connected_mouse(PRODUCT_ID_24G);
        let error = mgr.read_settings().unwrap_err();
        assert!(error.to_string().contains("not ready for 0x0B"));
        assert_eq!(handle.writes.borrow().len(), 2);
        assert_eq!(*handle.features.borrow(), [(0xa0, 8); 30]);
    }

    #[test]
    fn readback_rejects_unknown_firmware_bad_polling_and_checksums_without_retry() {
        // Each status/frame pair represents one complete report.
        for (index, byte, reason) in [
            (1, 3, "Unsupported firmware"),
            (3, 4, "Invalid polling complement"),
            (5, 8, "Bad DPI checksum"),
            (7, 4, "Bad power checksum"),
            (9, 3, "Bad button checksum"),
        ] {
            let (mgr, handle) = connected_mouse(PRODUCT_ID_24G);
            queue_snapshot(&handle);
            handle.reads.borrow_mut()[index].as_mut().unwrap()[byte] ^= 0x40;
            let error = mgr.read_settings().unwrap_err();
            assert!(error.to_string().contains(reason), "{error:#}");
            assert_eq!(handle.writes.borrow().len(), index / 2 + 1);
        }
    }

    fn sample_burst() -> ApplyBurst {
        ApplyBurst::build(
            &SensorConfig::default(),
            &PowerConfig::default(),
            PollingRate::Hz500,
            &ButtonConfig::default(),
        )
        .unwrap()
    }

    #[test]
    fn wired_usb_is_preferred_over_wireless_receiver_even_when_receiver_enumerates_first() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let receiver_handle = MockHandleState::new("receiver");
        let wired_handle = MockHandleState::new("wired");

        {
            let mut s = state.borrow_mut();
            s.devices = vec![
                dev_entry(PRODUCT_ID_24G, 2, CONFIG_USAGE_PAGE, "/dev/hidraw2"),
                dev_entry(PRODUCT_ID_WIRED, 2, CONFIG_USAGE_PAGE, "/dev/hidraw6"),
            ];
            s.open_results
                .insert(CString::new("/dev/hidraw2").unwrap(), vec![Ok(receiver_handle.clone())]);
            s.open_results
                .insert(CString::new("/dev/hidraw6").unwrap(), vec![Ok(wired_handle.clone())]);
        }

        let mut mgr = DeviceManager::with_backend(Box::new(MockBackend(state)));
        assert_eq!(mgr.refresh_connection(), ConnectionType::WiredUsb);
        mgr.send_burst(&sample_burst()).unwrap();

        assert!(receiver_handle.writes.borrow().is_empty(), "must not send wired burst to 2.4G receiver");
        assert_eq!(wired_handle.writes.borrow().len(), 5, "all 5 burst reports must go to wired USB");
    }

    #[test]
    fn unplugging_wired_cable_switches_open_handle_to_wireless_receiver() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let receiver_handle = MockHandleState::new("receiver");
        let wired_handle = MockHandleState::new("wired");

        {
            let mut s = state.borrow_mut();
            s.devices = vec![
                dev_entry(PRODUCT_ID_WIRED, 2, CONFIG_USAGE_PAGE, "/dev/hidraw6"),
                dev_entry(PRODUCT_ID_24G, 2, CONFIG_USAGE_PAGE, "/dev/hidraw2"),
            ];
            s.open_results
                .insert(CString::new("/dev/hidraw6").unwrap(), vec![Ok(wired_handle.clone())]);
            s.open_results
                .insert(CString::new("/dev/hidraw2").unwrap(), vec![Ok(receiver_handle.clone())]);
        }

        let mut mgr = DeviceManager::with_backend(Box::new(MockBackend(state.clone())));
        assert_eq!(mgr.refresh_connection(), ConnectionType::WiredUsb);

        // User unplugs the USB cable while leaving the 2.4G receiver plugged in,
        // and immediately clicks Apply before the 2s background poll fires.
        wired_handle.disconnect();
        state.borrow_mut().devices = vec![dev_entry(PRODUCT_ID_24G, 2, CONFIG_USAGE_PAGE, "/dev/hidraw2")];

        mgr.send_burst(&sample_burst()).unwrap();
        assert_eq!(mgr.connection_type, ConnectionType::Wireless24G);
        assert_eq!(receiver_handle.writes.borrow().len(), 5);
    }

    #[test]
    fn gui_write_requires_a_fresh_device_list() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let handle = MockHandleState::new("wired");
        let wired = dev_entry(PRODUCT_ID_WIRED, 2, CONFIG_USAGE_PAGE, "/dev/cable");
        state
            .borrow_mut()
            .open_results
            .insert(wired.path.clone(), vec![Ok(handle.clone())]);
        state.borrow_mut().devices.push(wired);
        let mut mgr = DeviceManager::with_backend(Box::new(MockBackend(state.clone())));
        assert_eq!(mgr.refresh_connection(), ConnectionType::WiredUsb);
        let session = mgr.connection_id().unwrap();
        state.borrow_mut().fail_enumeration = true;
        assert!(mgr.send_burst_for(&sample_burst(), Some(session)).is_err());
        assert!(handle.writes.borrow().is_empty());
        assert!(mgr.connection_id().is_none());
    }

    #[test]
    fn gui_write_does_not_retry_on_a_reused_path() {
        let (mut mgr, handle) = connected_mouse(PRODUCT_ID_24G);
        let session = mgr.connection_id().unwrap();
        handle.disconnect();
        assert!(mgr.send_burst_for(&sample_burst(), Some(session)).is_err());
        assert!(mgr.connection_id().is_none());
        mgr.refresh_connection();
        assert_ne!(mgr.connection_id(), Some(session));
        assert!(mgr.send_burst_for(&sample_burst(), Some(session)).is_err());
        assert!(handle.writes.borrow().is_empty());
    }

    #[test]
    fn gui_write_cannot_follow_a_transport_change() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let receiver = MockHandleState::new("receiver");
        let cable = MockHandleState::new("cable");
        let mut mgr = DeviceManager::with_backend(Box::new(MockBackend(state.clone())));
        let mut buttons = ButtonConfig::default();
        let item = crate::macros::MacroItem::default().to_device_macro();
        for is_macro in [false, true] {
            let wired = dev_entry(PRODUCT_ID_WIRED, 2, CONFIG_USAGE_PAGE, "/dev/cable");
            let radio = dev_entry(PRODUCT_ID_24G, 2, CONFIG_USAGE_PAGE, "/dev/receiver");
            {
                let mut s = state.borrow_mut();
                s.open_results
                    .insert(wired.path.clone(), vec![Ok(cable.clone())]);
                s.open_results
                    .insert(radio.path.clone(), vec![Ok(receiver.clone())]);
                s.devices = vec![wired, radio];
            }
            assert_eq!(mgr.refresh_connection(), ConnectionType::WiredUsb);
            let target = mgr.connection_id().unwrap();
            state.borrow_mut().devices.remove(0);
            let result = if is_macro {
                mgr.assign_macro_for(&mut buttons, 4, &item, Some(target))
                    .map(|_| ())
            } else {
                mgr.send_burst_for(&sample_burst(), Some(target))
            };
            assert!(
                receiver.writes.borrow().is_empty(),
                "Sent to a different device"
            );
            assert!(result.is_err());
            assert_eq!(buttons, ButtonConfig::default());
        }
    }

    #[test]
    fn transient_open_failure_does_not_report_connected_and_recovers_on_next_refresh() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let good_handle = MockHandleState::new("receiver-ready");

        {
            let mut s = state.borrow_mut();
            s.devices = vec![dev_entry(PRODUCT_ID_24G, 2, CONFIG_USAGE_PAGE, "/dev/hidraw2")];
            s.open_results.insert(
                CString::new("/dev/hidraw2").unwrap(),
                vec![
                    Err(OpenDeviceError {
                        message: "Device or resource busy".into(),
                        permission_denied: false,
                    }),
                    Ok(good_handle.clone()),
                ],
            );
        }

        let mut mgr = DeviceManager::with_backend(Box::new(MockBackend(state)));
        // First refresh fails to open /dev/hidraw2 -> must NOT falsely claim Connected!
        assert_eq!(mgr.refresh_connection(), ConnectionType::Disconnected);

        // Next refresh succeeds and connects cleanly.
        assert_eq!(mgr.refresh_connection(), ConnectionType::Wireless24G);
        mgr.send_burst(&sample_burst()).unwrap();
        assert_eq!(good_handle.writes.borrow().len(), 5);
    }

    #[test]
    fn stale_same_path_handle_reconnects_automatically_during_send_burst() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let old_handle = MockHandleState::new("old-hidraw2");
        let new_handle = MockHandleState::new("new-hidraw2");

        {
            let mut s = state.borrow_mut();
            s.devices = vec![dev_entry(PRODUCT_ID_24G, 2, CONFIG_USAGE_PAGE, "/dev/hidraw2")];
            s.open_results.insert(
                CString::new("/dev/hidraw2").unwrap(),
                vec![Ok(old_handle.clone()), Ok(new_handle.clone())],
            );
        }

        let mut mgr = DeviceManager::with_backend(Box::new(MockBackend(state)));
        assert_eq!(mgr.refresh_connection(), ConnectionType::Wireless24G);

        // Simulate suspend/resume or USB reset recreating /dev/hidraw2 on the same path.
        old_handle.disconnect();

        mgr.send_burst(&sample_burst()).unwrap();
        assert_eq!(new_handle.writes.borrow().len(), 5);
    }

    #[test]
    fn stale_handle_detected_by_poll_battery_reconnects_immediately() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let old_status = MockHandleState::new("old-status");
        let new_status = MockHandleState::new("new-status");
        new_status
            .reads
            .borrow_mut()
            .push(Ok(vec![0x03, 0x10, 0x40, 0x01, 0x09]));

        let old_cfg = MockHandleState::new("old-cfg");
        let new_cfg = MockHandleState::new("new-cfg");

        {
            let mut s = state.borrow_mut();
            s.devices = vec![
                dev_entry(PRODUCT_ID_24G, 2, STATUS_USAGE_PAGE, "/dev/hidraw2-status"),
                dev_entry(PRODUCT_ID_24G, 2, CONFIG_USAGE_PAGE, "/dev/hidraw2-cfg"),
            ];
            s.open_results.insert(
                CString::new("/dev/hidraw2-status").unwrap(),
                vec![Ok(old_status.clone()), Ok(new_status.clone())],
            );
            s.open_results.insert(
                CString::new("/dev/hidraw2-cfg").unwrap(),
                vec![Ok(old_cfg.clone()), Ok(new_cfg.clone())],
            );
        }

        let mut mgr = DeviceManager::with_backend(Box::new(MockBackend(state)));
        assert_eq!(mgr.refresh_connection(), ConnectionType::Wireless24G);

        old_status.disconnect();
        old_cfg.disconnect();

        let battery = mgr.poll_battery();
        assert!(battery.is_some(), "poll_battery should drop dead handles, reconnect, and read battery");
        mgr.send_burst(&sample_burst()).unwrap();
        assert_eq!(new_cfg.writes.borrow().len(), 5);
    }

    #[test]
    fn permission_denied_and_disconnected_return_distinct_actionable_errors() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let mut mgr = DeviceManager::with_backend(Box::new(MockBackend(state.clone())));

        let disconnected_err = mgr.send_burst(&sample_burst()).unwrap_err().to_string();
        assert!(
            !disconnected_err.to_lowercase().contains("access denied"),
            "disconnected error must not claim access denied: {disconnected_err}"
        );

        {
            let mut s = state.borrow_mut();
            s.devices = vec![dev_entry(PRODUCT_ID_24G, 2, CONFIG_USAGE_PAGE, "/dev/hidraw2")];
            s.open_results.insert(
                CString::new("/dev/hidraw2").unwrap(),
                vec![Err(OpenDeviceError {
                    message: "Permission denied".into(),
                    permission_denied: true,
                })],
            );
        }

        let perm_err = mgr.send_burst(&sample_burst()).unwrap_err().to_string();
        assert_eq!(mgr.connection_type, ConnectionType::PermissionDenied);
        assert!(
            perm_err.to_lowercase().contains("access denied") || perm_err.to_lowercase().contains("permission"),
            "permission error must clearly report access denied: {perm_err}"
        );
        assert_ne!(disconnected_err, perm_err);
    }

    #[test]
    fn macro_assignment_checks_left_click_before_sending_and_stages_the_binding() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let handle = MockHandleState::new("receiver");
        state.borrow_mut().devices.push(dev_entry(PRODUCT_ID_24G, 2, CONFIG_USAGE_PAGE, "/dev/test"));
        state.borrow_mut().open_results.insert(CString::new("/dev/test").unwrap(), vec![Ok(handle.clone())]);
        let mut mgr = DeviceManager::with_backend(Box::new(MockBackend(state)));
        let mut buttons = ButtonConfig::default();
        let item = crate::macros::MacroItem::default().to_device_macro();
        assert!(mgr.assign_macro(&mut buttons, 1, &item).is_err());
        assert!(mgr.assign_macro(&mut buttons, 4, &DeviceMacro::default()).is_err());
        assert_eq!(buttons, ButtonConfig::default());
        assert!(handle.writes.borrow().is_empty());
        mgr.assign_macro(&mut buttons, 4, &item).unwrap();
        assert_eq!(buttons.button4_forward.to_bytes(), [0x12, 0, 7]);
        let writes = handle.writes.borrow();
        assert_eq!(&writes[1][21..24], &[0x12, 0, 7]);
        assert_eq!(writes.iter().map(|w| w[0]).collect::<Vec<_>>(), [12, 8, 9, 9, 9]);
        assert!(writes[2..].iter().all(|w| w[2] == 7));
    }

    #[test]
    fn upload_macro_reconnects_when_cached_handle_is_stale() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let old_handle = MockHandleState::new("old-macro");
        let new_handle = MockHandleState::new("new-macro");

        {
            let mut s = state.borrow_mut();
            s.devices = vec![dev_entry(PRODUCT_ID_24G, 2, CONFIG_USAGE_PAGE, "/dev/hidraw2")];
            s.open_results.insert(
                CString::new("/dev/hidraw2").unwrap(),
                vec![Ok(old_handle.clone()), Ok(new_handle.clone())],
            );
        }

        let mut mgr = DeviceManager::with_backend(Box::new(MockBackend(state)));
        assert_eq!(mgr.refresh_connection(), ConnectionType::Wireless24G);
        old_handle.disconnect();

        let mut dev_macro = DeviceMacro::default();
        dev_macro.events.push(MacroEvent::press(0x06));
        dev_macro.events.push(MacroEvent::release(0x06));

        mgr.upload_macro(&dev_macro).unwrap();
        assert_eq!(new_handle.writes.borrow().len(), 3);
    }

    #[test]
    fn poll_battery_drains_acks_and_stale_frames_to_keep_latest_level() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let status_handle = MockHandleState::new("status");
        let cfg_handle = MockHandleState::new("cfg");

        // Simulate buffered frames: an old 80% packet, config ACK (0x50), NACK (0xFF), then latest 30% packet.
        {
            let mut reads = status_handle.reads.borrow_mut();
            reads.push(Ok(vec![0x03, 0x10, 0x40, 0x01, 0x08]));
            reads.push(Ok(vec![0x03, 0x10, 0x50, 0x00, 0x04]));
            reads.push(Ok(vec![0x03, 0x10, 0xFF, 0xFF, 0x00]));
            reads.push(Ok(vec![0x03, 0x10, 0x40, 0x01, 0x03]));
            // Trailing ACK after latest battery reading must not overwrite 30%.
            reads.push(Ok(vec![0x03, 0x10, 0x50, 0x00, 0x05]));
        }

        {
            let mut s = state.borrow_mut();
            s.devices = vec![
                dev_entry(PRODUCT_ID_24G, 2, STATUS_USAGE_PAGE, "/dev/hidraw2-status"),
                dev_entry(PRODUCT_ID_24G, 2, CONFIG_USAGE_PAGE, "/dev/hidraw2-cfg"),
            ];
            s.open_results.insert(
                CString::new("/dev/hidraw2-status").unwrap(),
                vec![Ok(status_handle.clone())],
            );
            s.open_results.insert(
                CString::new("/dev/hidraw2-cfg").unwrap(),
                vec![Ok(cfg_handle.clone())],
            );
        }

        let mut mgr = DeviceManager::with_backend(Box::new(MockBackend(state)));
        assert_eq!(mgr.refresh_connection(), ConnectionType::Wireless24G);

        let battery = mgr.poll_battery().expect("expected valid battery status");
        assert_eq!(battery.level, 3);
        assert_eq!(battery.percentage, 30);
        assert!(!battery.is_sleeping);
        assert!(status_handle.reads.borrow().is_empty(), "all buffered status reports should be drained");
    }

    #[test]
    fn switching_to_wired_usb_clears_stale_wireless_battery_status() {
        let state = Rc::new(RefCell::new(SharedMockState::default()));
        let status_handle = MockHandleState::new("status");
        status_handle
            .reads
            .borrow_mut()
            .push(Ok(vec![0x03, 0x10, 0x40, 0x01, 0x06]));
        let wireless_cfg = MockHandleState::new("wireless-cfg");
        let wired_cfg = MockHandleState::new("wired-cfg");

        {
            let mut s = state.borrow_mut();
            s.devices = vec![
                dev_entry(PRODUCT_ID_24G, 2, STATUS_USAGE_PAGE, "/dev/hidraw2-status"),
                dev_entry(PRODUCT_ID_24G, 2, CONFIG_USAGE_PAGE, "/dev/hidraw2-cfg"),
            ];
            s.open_results.insert(
                CString::new("/dev/hidraw2-status").unwrap(),
                vec![Ok(status_handle.clone())],
            );
            s.open_results.insert(
                CString::new("/dev/hidraw2-cfg").unwrap(),
                vec![Ok(wireless_cfg.clone())],
            );
            s.open_results.insert(
                CString::new("/dev/hidraw6-cfg").unwrap(),
                vec![Ok(wired_cfg.clone())],
            );
        }

        let mut mgr = DeviceManager::with_backend(Box::new(MockBackend(state.clone())));
        assert_eq!(mgr.refresh_connection(), ConnectionType::Wireless24G);
        assert_eq!(mgr.poll_battery().unwrap().percentage, 60);

        // Plug in USB cable -> wired mode clears wireless battery level
        state
            .borrow_mut()
            .devices
            .push(dev_entry(PRODUCT_ID_WIRED, 2, CONFIG_USAGE_PAGE, "/dev/hidraw6-cfg"));
        assert_eq!(mgr.refresh_connection(), ConnectionType::WiredUsb);
        assert_eq!(mgr.battery_status, None);
        assert_eq!(mgr.poll_battery(), None);
    }
}
