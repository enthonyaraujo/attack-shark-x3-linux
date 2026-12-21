//! Native GUI module for Attack Shark X3 Linux configuration.

pub mod buttons_panel;
mod desktop_settings;
pub mod dpi_panel;
pub(crate) mod file_dialog;
pub mod macro_dialog;
pub mod mouse_view;
pub mod perf_panel;
pub mod profiles_panel;
pub mod theme;

pub use buttons_panel::ButtonsPanel;
pub use dpi_panel::DpiPanel;
pub use macro_dialog::MacroDialog;
pub use mouse_view::MouseView;
pub use perf_panel::PerfPanel;
pub use profiles_panel::ProfilesPanel;
pub use theme::*;
