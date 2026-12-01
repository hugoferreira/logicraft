//! A searchable local catalog of native files that can be placed as blocks.
use super::{Context, PathBuf, Workbench, egui};
use std::{fs, path::Path};

#[derive(Default)]
pub(super) struct Library {
    open: bool,
    folder: Option<PathBuf>,
    files: Vec<PathBuf>,
    query: String,
    error: Option<String>,
}

fn config_path() -> Option<PathBuf> {
    Some(crate::storage::application_data_directory()?.join("subcircuit-library.json"))
}

fn read_library(folder: &Path) -> Result<Vec<PathBuf>, String> {
    let entries = fs::read_dir(folder)
        .map_err(|error| format!("Could not read {}. {error}", folder.display()))?;
    let mut files = Vec::new();
    for entry in entries {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case(crate::format::EXTENSION))
            && path.is_file()
        {
            files.push(path);
        }
    }
    files.sort_unstable();
    Ok(files)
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
                    Ok(files) => self.files = files,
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
        let files = read_library(&absolute)?;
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
        self.error = None;
        Ok(())
    }

    fn matched(&self, query: &str) -> impl Iterator<Item = &Path> {
        let query = query.to_lowercase();
        self.files
            .iter()
            .map(PathBuf::as_path)
            .filter(move |path| file_name(path).to_lowercase().contains(&query))
    }
}

fn file_name(path: &Path) -> std::borrow::Cow<'_, str> {
    path.file_name().unwrap_or_default().to_string_lossy()
}

impl Workbench {
    pub(super) fn open_subcircuit_library(&mut self) {
        self.subcircuit_library.refresh();
        self.subcircuit_library.open = true;
    }

    pub(super) fn set_subcircuit_library(&mut self, path: &Path) -> Result<(), String> {
        self.subcircuit_library.set(path)
    }

    pub(super) fn subcircuit_library_entries(&mut self, query: &str) -> serde_json::Value {
        self.subcircuit_library.refresh();
        let library = &self.subcircuit_library;
        serde_json::json!({
            "folder": library.folder.as_ref().map(|path| path.display().to_string()),
            "entries": library.matched(query).map(|path| serde_json::json!({"name": file_name(path), "file": path.display().to_string()})).collect::<Vec<_>>(),
            "error": library.error,
        })
    }

    pub(super) fn subcircuit_library_dialog(&mut self, ctx: &Context) {
        let library = &mut self.subcircuit_library;
        if !library.open {
            return;
        }
        let mut chosen = None;
        let response = egui::Modal::new(egui::Id::new("subcircuit library")).show(ctx, |ui| {
            ui.heading("Subcircuit library");
            if ui.button("Choose folder…").clicked()
                && let Some(folder) = rfd::FileDialog::new().pick_folder()
                && let Err(error) = library.set(&folder)
            {
                library.error = Some(error);
            }
            if let Some(folder) = &library.folder {
                ui.label(folder.display().to_string());
            }
            if let Some(error) = &library.error {
                ui.label(error);
            }
            ui.add(egui::TextEdit::singleline(&mut library.query).hint_text("Find a circuit"));
            egui::ScrollArea::vertical()
                .max_height(325.0)
                .show(ui, |ui| {
                    for path in library.matched(&library.query) {
                        if ui.button(file_name(path)).clicked() {
                            chosen = Some(path.to_owned());
                        }
                    }
                });
            ui.button("Close").clicked()
        });
        if let Some(file) = chosen {
            library.open = false;
            self.place_subcircuit_file(&file);
        } else if response.inner || response.should_close() {
            library.open = false;
        }
    }
}
