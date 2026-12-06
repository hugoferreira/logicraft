//! A searchable local catalog of native files that can be placed as blocks.
use super::{
    Align, Context, Layout, MUTED, PathBuf, RichText, TEXT, Workbench, egui, section,
    subcircuits::DialogTextField, text,
};
use crate::widgets::warning;
use std::{fs, path::Path};

#[derive(Default)]
pub(super) struct Library {
    open: bool,
    folder: Option<PathBuf>,
    files: Vec<PathBuf>,
    query: String,
    search_field: DialogTextField,
    error: Option<String>,
}

fn config_path() -> Option<PathBuf> {
    Some(crate::storage::application_data_directory()?.join("subcircuit-library.json"))
}

// For N entries with P total path bytes, F matching files and maximum path length L,
// scanning and sorting take O(N + P + F log(F) * L) time and O(N + P) space.
fn read_library(folder: &Path) -> Result<(Vec<PathBuf>, Option<String>), String> {
    let mut files = Vec::new();
    let mut pending = Vec::new();
    let mut warning = None;
    scan_library_directory(folder, &mut pending, &mut files)?;
    while let Some(directory) = pending.pop() {
        if let Err(error) = scan_library_directory(&directory, &mut pending, &mut files) {
            warning.get_or_insert(error);
        }
    }
    files.sort_unstable();
    Ok((files, warning))
}

// For N immediate entries with P total path bytes, scanning takes O(N + P) time
// and adds O(N + P) storage to the pending directories and matched files.
fn scan_library_directory(
    directory: &Path,
    pending: &mut Vec<PathBuf>,
    files: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let describe = |error| format!("Could not read {}. {error}", directory.display());
    for entry in fs::read_dir(directory).map_err(describe)? {
        let entry = entry.map_err(describe)?;
        let kind = entry.file_type().map_err(describe)?;
        let path = entry.path();
        if kind.is_dir() && !kind.is_symlink() {
            pending.push(path);
            continue;
        }
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case(crate::format::EXTENSION))
            && (kind.is_file() || kind.is_symlink() && path.is_file())
        {
            files.push(path);
        }
    }
    Ok(())
}

impl Library {
    fn refresh(&mut self) {
        self.error = None;
        self.files.clear();
        self.folder = None;
        let Some(config) = config_path() else { return };
        let encoded = match fs::read(&config) {
            Ok(encoded) => encoded,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => {
                self.error = Some(error.to_string());
                return;
            }
        };
        match serde_json::from_slice::<PathBuf>(&encoded) {
            Ok(folder) => {
                match read_library(&folder) {
                    Ok((files, warning)) => {
                        self.files = files;
                        self.error = warning;
                    }
                    Err(error) => self.error = Some(error),
                }
                self.folder = Some(folder);
            }
            Err(error) => {
                self.error = Some(format!(
                    "Could not read the subcircuit library setting. {error}"
                ))
            }
        }
    }

    fn set(&mut self, folder: &Path) -> Result<(), String> {
        let absolute = folder.canonicalize().map_err(|error| error.to_string())?;
        let (files, warning) = read_library(&absolute)?;
        let config = config_path().ok_or("No application data directory is available.")?;
        fs::create_dir_all(crate::atomic_file::parent_directory(&config))
            .map_err(|error| error.to_string())?;
        let encoded = serde_json::to_vec(&absolute).map_err(|error| error.to_string())?;
        crate::atomic_file::write(&config, &encoded, crate::atomic_file::Publish::Replace)
            .map_err(|error| {
                format!(
                    "Could not remember the library folder. {}: {}",
                    error.path.display(),
                    error.source
                )
            })?;
        self.folder = Some(absolute);
        self.files = files;
        self.error = warning;
        Ok(())
    }

    fn relative_path<'a>(&self, path: &'a Path) -> &'a Path {
        self.folder
            .as_deref()
            .and_then(|folder| path.strip_prefix(folder).ok())
            .unwrap_or(path)
    }

    // For F files with P total path bytes and maximum path length L, scanning
    // matches takes O(P + (F + 1) * Q) time and O(L + Q) scratch for query length Q.
    fn matched(&self, query: &str) -> impl Iterator<Item = &Path> {
        let query = query.to_lowercase();
        self.files.iter().map(PathBuf::as_path).filter(move |path| {
            self.relative_path(path)
                .to_string_lossy()
                .to_lowercase()
                .contains(&query)
        })
    }
}

/// Longest folder path the dialog shows in full.
const SHOWN_FOLDER_LENGTH: usize = 44;

/// The folder as the dialog names it: under the home directory as `~`, and a
/// long path by its last two components, which are the ones that tell
/// folders apart. The full path is in the hover text.
fn shown_folder(folder: &Path) -> String {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
    let shown = match home.and_then(|home| folder.strip_prefix(home).ok().map(Path::to_owned)) {
        Some(rest) => Path::new("~").join(rest),
        None => folder.to_owned(),
    };
    let text = shown.display().to_string();
    if text.chars().count() <= SHOWN_FOLDER_LENGTH {
        return text;
    }
    let tail: Vec<_> = shown.components().rev().take(2).collect();
    let tail: PathBuf = tail.into_iter().rev().collect();
    format!("…{}{}", std::path::MAIN_SEPARATOR, tail.display())
}

fn file_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or_default().to_string_lossy()
}


impl Workbench {
    pub(super) fn open_subcircuit_library(&mut self) {
        self.subcircuit_library.refresh();
        self.subcircuit_library.open = true;
        self.subcircuit_library.search_field = DialogTextField::focused();
    }

    pub(super) fn set_subcircuit_library(&mut self, path: &Path) -> Result<(), String> {
        self.subcircuit_library.set(path)
    }

    pub(super) fn subcircuit_library_entries(&mut self, query: &str) -> serde_json::Value {
        self.subcircuit_library.refresh();
        let library = &self.subcircuit_library;
        serde_json::json!({
            "folder": library.folder.as_ref().map(|path| path.display().to_string()),
            "entries": library.matched(query).map(|path| serde_json::json!({
                "name": file_name(path),
                "relative_path": library.relative_path(path).to_string_lossy(),
                "file": path.display().to_string(),
            })).collect::<Vec<_>>(),
            "error": library.error,
        })
    }

    pub(super) fn subcircuit_library_dialog(&mut self, ctx: &Context) {
        let library = &mut self.subcircuit_library;
        if !library.open {
            return;
        }
        let mut chosen = None;
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("subcircuit library")).show(ctx, |ui| {
            ui.set_width(388.0);
            ui.heading("Subcircuit library");
            section(ui, "FOLDER");
            ui.horizontal(|ui| {
                let choose = if library.folder.is_some() {
                    "Change…"
                } else {
                    "Choose folder…"
                };
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(choose).clicked()
                        && let Some(folder) = rfd::FileDialog::new().pick_folder()
                        && let Err(error) = library.set(&folder)
                    {
                        library.error = Some(error);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        match &library.folder {
                            Some(folder) => {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(shown_folder(folder)).size(12.0).color(TEXT),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(folder.display().to_string());
                            }
                            None => text(ui, "No folder chosen", 12.0, MUTED),
                        }
                    });
                });
            });
            if let Some(error) = &library.error {
                warning(ui, error);
            }
            ui.add_space(6.0);
            let confirmed = library.search_field.show(
                ui,
                egui::TextEdit::singleline(&mut library.query)
                    .hint_text("Search by name or folder")
                    .desired_width(f32::INFINITY),
            );
            let matches: Vec<_> = library.matched(&library.query).collect();
            if library.folder.is_none() {
                text(
                    ui,
                    "Choose a folder of saved .logicraft circuits to place them as blocks.",
                    12.0,
                    MUTED,
                );
            } else if library.files.is_empty() {
                text(
                    ui,
                    "This folder and its subfolders have no .logicraft circuits.",
                    12.0,
                    MUTED,
                );
            } else if matches.is_empty() {
                text(ui, "No matching circuits.", 12.0, MUTED);
            } else {
                if confirmed {
                    chosen = Some(matches[0].to_owned());
                }
                egui::ScrollArea::vertical().max_height(290.0).show_rows(
                    ui,
                    27.0,
                    matches.len(),
                    |ui, rows| {
                        for row in rows {
                            let path = matches[row];
                            // The path inside the library folder tells apart
                            // files of one name in different subfolders.
                            let label = library.relative_path(path).with_extension("");
                            // Paths read from the left, so the rows are
                            // not centred like single words would be.
                            let row = ui
                                .with_layout(Layout::top_down_justified(Align::LEFT), |ui| {
                                    ui.add(
                                        egui::Button::new(label.to_string_lossy())
                                            .truncate()
                                            .frame(false)
                                            .min_size(egui::vec2(0.0, 27.0)),
                                    )
                                })
                                .inner;
                            if row.on_hover_text(path.display().to_string()).clicked() {
                                chosen = Some(path.to_owned());
                            }
                        }
                    },
                );
            }
            ui.add_space(6.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = ui.button("Close").clicked();
            });
        });
        if let Some(file) = chosen {
            library.open = false;
            self.place_subcircuit_file(&file);
        } else if close || response.should_close() {
            library.open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Circuit, Kind, Node, Point,
        tests::{dialog_frame, dialog_key},
    };
    use super::*;
    use crate::format::CircuitDocument as _;

    #[test]
    fn library_dialog_ime_commit_can_share_a_frame_with_return() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("変換.logicraft");
        Circuit {
            nodes: vec![Node::new(Kind::Output, Point(0, 0), "Q")],
            ..Default::default()
        }
        .save(&file)
        .unwrap();
        let ctx = Context::default();
        let mut workbench = Workbench::headless(&ctx, None);
        workbench.subcircuit_library = Library {
            open: true,
            folder: Some(dir.path().to_owned()),
            files: vec![file],
            search_field: DialogTextField::focused(),
            ..Library::default()
        };
        let mut frame = |events| {
            let _ = dialog_frame(&ctx, events, || workbench.subcircuit_library_dialog(&ctx));
            let library = &workbench.subcircuit_library;
            library.open.then(|| library.query.clone())
        };
        assert!(frame(vec![]).is_some());
        let _ = frame(vec![egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "へんかん".into(),
            active_range_chars: None,
        })]);
        let enter = || dialog_key(egui::Key::Enter, egui::Modifiers::NONE);
        let [press, release] = enter();
        let commit = vec![
            press,
            egui::Event::Ime(egui::ImeEvent::Commit("変換".into())),
            release,
        ];
        assert_eq!(frame(commit).as_deref(), Some("変換"));
        assert!(frame(enter().into()).is_none());
        assert!(workbench.placing_module.is_some());
    }
}
