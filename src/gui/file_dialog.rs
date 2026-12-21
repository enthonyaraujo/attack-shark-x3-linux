//! Local file picker shared by profiles and macros. Opening or cancelling
//! the dialog never reads a profile, edits the library or sends a report.

use crate::config::exchange::Transfer;
use crate::gui::theme::COLOR_ACCENT_RED;
use eframe::egui::{self, Color32, Vec2};
use std::path::{Path, PathBuf};

pub(crate) struct FileDialog {
    pub transfer: Transfer,
    pub error: Option<String>,
    folder: PathBuf,
    entries: Vec<(bool, String)>,
    pub filename: String,
}

impl FileDialog {
    pub fn new(transfer: Transfer) -> Self {
        let folder = dirs::document_dir()
            .filter(|p| p.is_dir())
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let mut dialog = Self {
            transfer,
            error: None,
            folder: folder.clone(),
            entries: vec![],
            filename: match transfer {
                Transfer::ExportProfile => "profile.toml".into(),
                Transfer::ExportMacro(_) => "macro.toml".into(),
                _ => String::new(),
            },
        };
        dialog.browse(folder);
        dialog
    }

    fn browse(&mut self, folder: PathBuf) {
        self.error = None;
        match folder.read_dir() {
            Ok(entries) => {
                self.entries = entries
                    .filter_map(Result::ok)
                    .filter_map(|e| {
                        let name = e.file_name().into_string().ok()?;
                        let kind = e.file_type().ok()?;
                        let ext = Path::new(&name)
                            .extension()
                            .and_then(|s| s.to_str())
                            .unwrap_or_default();
                        if name.starts_with('.')
                            || !(kind.is_dir()
                                || (kind.is_file()
                                    && (ext.eq_ignore_ascii_case("toml")
                                        || ext.eq_ignore_ascii_case(
                                            self.transfer.windows_extension(),
                                        ))))
                        {
                            return None;
                        }
                        Some((kind.is_dir(), name))
                    })
                    .collect();
                self.entries
                    .sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
                self.folder = folder;
                if self.transfer.importing() || Path::new(&self.filename).is_absolute() {
                    self.filename.clear();
                }
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    /// Returns the requested path or None while editing. A failed transfer
    /// leaves the window open so the user can fix the name or format.
    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool) -> Option<PathBuf> {
        let title = match self.transfer {
            Transfer::ExportProfile => "Export profile",
            Transfer::ImportProfile => "Import profile",
            Transfer::ExportMacro(_) => "Export macro",
            Transfer::ImportMacro => "Import macro",
        };
        let mut cancel = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        let mut submit = false;
        egui::Window::new(title)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .open(open)
            .collapsible(false)
            .resizable(false)
            .show(ctx, |ui| {
                ui.set_width(510.);
                let mut next = None;
                ui.horizontal(|ui| {
                    if ui.button("Home").clicked() {
                        next = dirs::home_dir();
                    }
                    if ui
                        .add_enabled(self.folder.parent().is_some(), egui::Button::new("Up"))
                        .clicked()
                    {
                        next = self.folder.parent().map(Path::to_path_buf);
                    }
                    ui.add(egui::Label::new(self.folder.display().to_string()).truncate());
                });
                egui::Frame::none()
                    .fill(Color32::from_gray(15))
                    .inner_margin(6.)
                    .rounding(4.)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt(&self.folder)
                            .auto_shrink([false, false])
                            .max_height(200.)
                            .show_rows(
                                ui,
                                ui.spacing().interact_size.y,
                                self.entries.len(),
                                |ui, rows| {
                                    for (dir, name) in &self.entries[rows] {
                                        let text = if *dir {
                                            format!("[ {name} ]")
                                        } else {
                                            name.clone()
                                        };
                                        if ui
                                            .add(egui::Button::new(text).frame(false).truncate())
                                            .clicked()
                                        {
                                            if *dir {
                                                next = Some(self.folder.join(name));
                                            } else {
                                                self.filename.clone_from(name);
                                                self.error = None;
                                            }
                                        }
                                    }
                                },
                            );
                    });
                if let Some(folder) = next {
                    self.browse(folder);
                }
                ui.horizontal(|ui| {
                    ui.label("File");
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut self.filename)
                            .hint_text("Select a file or enter a full path")
                            .desired_width(f32::INFINITY),
                    );
                    if field.changed() {
                        self.error = None;
                    }
                    submit = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                });
                let win = self.transfer.windows_extension();
                if self.transfer.importing() {
                    ui.label(format!(
                        "Choose .toml or .{win} (experimental). A new local copy will be added."
                    ));
                } else {
                    ui.horizontal(|ui| {
                        ui.label("Format");
                        for (ext, label) in [
                            ("toml", "Linux (.toml)".into()),
                            (win, format!("Windows (.{win}) · experimental")),
                        ] {
                            let path = Path::new(&self.filename);
                            let selected = path
                                .extension()
                                .is_some_and(|e| e.eq_ignore_ascii_case(ext));
                            if ui.selectable_label(selected, label).clicked()
                                && !self.filename.is_empty()
                            {
                                self.filename =
                                    path.with_extension(ext).to_string_lossy().into_owned();
                                self.error = None;
                            }
                        }
                    });
                    ui.small(
                        "Existing files are never replaced. Use TOML to keep all editor settings.",
                    );
                }
                if let Some(msg) = &self.error {
                    ui.colored_label(Color32::LIGHT_RED, msg);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let label = if self.transfer.importing() {
                        "Import copy"
                    } else {
                        "Save file"
                    };
                    submit |= ui
                        .add_enabled(
                            !self.filename.trim().is_empty(),
                            egui::Button::new(label)
                                .fill(COLOR_ACCENT_RED)
                                .min_size(Vec2::new(110., 26.)),
                        )
                        .clicked();
                    cancel |= ui.button("Cancel").clicked();
                });
            });
        *open &= !cancel;
        if *open && submit && !self.filename.trim().is_empty() {
            let path = self.folder.join(&self.filename);
            if path.is_dir() {
                self.filename.clear();
                self.browse(path);
            } else {
                return Some(path);
            }
        }
        None
    }
}
