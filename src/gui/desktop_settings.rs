//! Launch the current desktop's pointer settings without blocking the X3 UI.

use eframe::egui;
use std::process::Command;
use std::thread::JoinHandle;

type Launcher = (&'static str, &'static [&'static str]);

fn launcher(desktops: &str, kde_version: &str) -> Option<Launcher> {
    // XDG_CURRENT_DESKTOP may list several names. Only launch fixed commands.
    desktops
        .split(':')
        .find_map(|name| match name.to_ascii_lowercase().as_str() {
            "gnome" => Some(("gnome-control-center", &["mouse"][..])),
            "kde" if kde_version == "5" => Some(("kcmshell5", &["kcm_mouse"][..])),
            "kde" => Some(("kcmshell6", &["kcm_mouse"][..])),
            "xfce" => Some(("xfce4-mouse-settings", &[][..])),
            "cinnamon" | "x-cinnamon" => Some(("cinnamon-settings", &["mouse"][..])),
            "mate" => Some(("mate-mouse-properties", &[][..])),
            _ => None,
        })
}

#[derive(Default)]
pub(super) struct DesktopSettings {
    running: Option<JoinHandle<bool>>,
    failed: bool,
}

impl DesktopSettings {
    pub fn show(&mut self, ui: &mut egui::Ui) {
        if self.running.as_ref().is_some_and(JoinHandle::is_finished) {
            self.failed = !self.running.take().unwrap().join().unwrap_or(false);
        }
        let Some((program, args)) = launcher(
            &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
            &std::env::var("KDE_SESSION_VERSION").unwrap_or_default(),
        ) else {
            ui.small(
                "Open your desktop’s mouse settings to change pointer speed and acceleration.",
            );
            return;
        };
        if ui
            .add_enabled(
                self.running.is_none(),
                egui::Button::new("Open system mouse settings"),
            )
            .on_hover_text("Pointer speed and acceleration are managed by your desktop.")
            .clicked()
        {
            let ctx = ui.ctx().clone();
            self.running = std::thread::Builder::new()
                .spawn(move || {
                    let ok = Command::new(program)
                        .args(args)
                        .status()
                        .is_ok_and(|s| s.success());
                    ctx.request_repaint();
                    ok
                })
                .ok();
            self.failed = self.running.is_none();
        }
        if self.failed {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                format!("Could not open {program}. Open mouse settings from your desktop."),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_desktop_lists_and_rejects_unknown_commands() {
        for (desktop, version, program, args) in [
            ("ubuntu:GNOME", "", "gnome-control-center", &["mouse"][..]),
            ("KDE", "5", "kcmshell5", &["kcm_mouse"][..]),
            ("KDE", "6", "kcmshell6", &["kcm_mouse"][..]),
            ("X-Cinnamon:GNOME", "", "cinnamon-settings", &["mouse"][..]),
            ("Xfce", "", "xfce4-mouse-settings", &[][..]),
            ("MATE", "", "mate-mouse-properties", &[][..]),
        ] {
            assert_eq!(launcher(desktop, version), Some((program, args)));
        }
        for name in ["", "other", "GNOME --help", "/tmp/gnome"] {
            assert_eq!(launcher(name, ""), None);
        }
    }
}
