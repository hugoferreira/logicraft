//! File-backed catalog of editable model presets.
use crate::atomic_file::{self, Operation, Publish, parent_directory};
use crate::bounded_file;
use logicraft_circuit::model_library::{BUILTIN, check_preset_name, valid_name};
pub(crate) use logicraft_circuit::model_library::{Family, Library, LibraryError, Model, Preset};
use std::collections::hash_map::RandomState;
use std::fs::{self, OpenOptions};
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};

const MAX_BYTES: usize = 8 * 1024 * 1024;

struct UserLibrary {
    library: Library,
    path: PathBuf,
    bytes: Vec<u8>,
}

pub(crate) struct Catalog {
    directory: Option<PathBuf>,
    user: Vec<UserLibrary>,
    pub errors: Vec<LibraryError>,
}

impl Default for Catalog {
    fn default() -> Self {
        Self::load(if cfg!(test) { None } else { user_directory() })
    }
}

impl Catalog {
    pub(crate) fn reload(&mut self) {
        *self = Self::load(self.directory.clone());
    }

    pub(crate) fn load(directory: Option<PathBuf>) -> Self {
        let mut catalog = Self {
            directory,
            user: Vec::new(),
            errors: Vec::new(),
        };
        let Some(directory) = &catalog.directory else {
            return catalog;
        };
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return catalog,
            Err(error) => {
                catalog
                    .errors
                    .push(LibraryError::io("Read directory", directory, error));
                return catalog;
            }
        };
        let mut files = Vec::new();
        for entry in entries {
            match entry {
                Ok(entry)
                    if entry
                        .path()
                        .extension()
                        .is_some_and(|extension| extension == "json") =>
                {
                    files.push(entry.path())
                }
                Ok(_) => {}
                Err(error) => {
                    catalog
                        .errors
                        .push(LibraryError::io("Read directory entry", directory, error))
                }
            }
        }
        files.sort();
        for path in files {
            let result = (|| {
                let bytes = read_file(&path)?;
                let library = Library::read(&bytes, false).map_err(|error| error.in_file(&path))?;
                catalog
                    .check_import(&library)
                    .map_err(|error| error.in_file(&path))?;
                Ok::<_, LibraryError>(UserLibrary {
                    library,
                    path: path.clone(),
                    bytes,
                })
            })();
            match result {
                Ok(library) => catalog.user.push(library),
                Err(error) => catalog.errors.push(error),
            }
        }
        catalog
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Library> {
        BUILTIN
            .iter()
            .chain(self.user.iter().map(|file| &file.library))
    }

    pub(crate) fn get(&self, index: usize) -> Option<&Library> {
        self.iter().nth(index)
    }

    pub(crate) fn named(&self, name: &str) -> Result<(usize, &Library), LibraryError> {
        self.iter()
            .enumerate()
            .find(|(_, library)| library.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("No model library named ‘{name}’.").into())
    }

    pub(crate) fn is_bundled(index: usize) -> bool {
        index < BUILTIN.len()
    }

    pub(crate) fn first_user(&self) -> Option<usize> {
        (!self.user.is_empty()).then_some(BUILTIN.len())
    }

    pub(crate) fn find(&self, model: Model) -> Option<&Preset> {
        self.locate(model).map(|(_, preset)| preset)
    }

    pub(crate) fn locate(&self, model: Model) -> Option<(usize, &Preset)> {
        let key = (model.family(), model.id());
        self.iter().enumerate().find_map(|(index, library)| {
            let preset = library
                .presets
                .iter()
                .find(|entry| (entry.model.family(), entry.model.id()) == key)?;
            Some((index, preset))
        })
    }

    fn check_import(&self, library: &Library) -> Result<(), LibraryError> {
        if self
            .iter()
            .any(|stored| stored.name.eq_ignore_ascii_case(&library.name))
        {
            return Err(format!("A library named {} already exists.", library.name).into());
        }
        if let Some(preset) = library
            .presets
            .iter()
            .find(|preset| self.find(preset.model).is_some())
        {
            return Err(format!(
                "Preset {} has the same ID as an installed preset.",
                preset.name
            )
            .into());
        }
        Ok(())
    }

    pub(crate) fn create(&mut self, name: &str) -> Result<usize, LibraryError> {
        self.add(Library {
            name: valid_name(name)?.into(),
            presets: Vec::new(),
        })
    }

    pub(crate) fn import(&mut self, path: &Path) -> Result<usize, LibraryError> {
        self.add(Library::read(&read_file(path)?, false).map_err(|error| error.in_file(path))?)
    }

    fn add(&mut self, library: Library) -> Result<usize, LibraryError> {
        let directory = self
            .directory
            .as_ref()
            .ok_or("No user data directory is available.")?;
        fs::create_dir_all(directory)
            .map_err(|error| LibraryError::io("Create directory", directory, error))?;
        let _lock = lock_directory(directory)?;
        Self::load(Some(directory.clone())).check_import(&library)?;
        let path = directory.join(format!("library-{:08x}.json", nonce()));
        let bytes = library.write();
        write_file(&path, &bytes, Publish::Create)?;
        let index = BUILTIN.len() + self.user.len();
        self.user.push(UserLibrary {
            library,
            path,
            bytes,
        });
        Ok(index)
    }

    pub(crate) fn put_preset(
        &mut self,
        index: usize,
        existing: Option<Model>,
        name: &str,
        model: Model,
    ) -> Result<Model, LibraryError> {
        let name = valid_name(name)?;
        let user = index
            .checked_sub(BUILTIN.len())
            .ok_or("Copy built-in presets to an editable library first.")?;
        let file = self.user.get(user).ok_or("Choose a user library.")?;
        let directory = file.path.parent().ok_or("Missing library directory.")?;
        let _lock = lock_directory(directory)?;
        if read_file(&file.path)? != file.bytes {
            return Err("The JSON file changed on disk. Reload the library before saving.".into());
        }
        let mut next = file.library.clone();
        let editing = existing.map(Model::id);
        check_preset_name(&next.presets, model.family(), name, editing)?;
        let saved = if let Some(existing) = existing {
            let preset = next
                .presets
                .iter_mut()
                .find(|preset| preset.model == existing)
                .ok_or("The preset changed. Reopen it before saving.")?;
            if preset.model.family() != model.family() {
                return Err("A preset's device family is fixed.".into());
            }
            let revision = preset
                .model
                .revision()
                .checked_add(1)
                .ok_or("The preset revision limit was reached. Save a copy.")?;
            preset.name = name.into();
            preset.model = model.as_preset(existing.id(), revision);
            preset.model
        } else {
            let current = Self::load(self.directory.clone());
            let id = std::iter::repeat_with(nonce)
                .find(|&id| current.find(model.as_preset(id, 1)).is_none())
                .unwrap();
            let model = model.as_preset(id, 1);
            next.presets.push(Preset {
                name: name.into(),
                model,
            });
            model
        };
        let bytes = next.write();
        write_file(&file.path, &bytes, Publish::Replace)?;
        let file = &mut self.user[user];
        file.bytes = bytes;
        file.library = next;
        Ok(saved)
    }

    pub(crate) fn export(&self, index: usize, path: &Path) -> Result<(), LibraryError> {
        let library = self.get(index).ok_or("Choose a library to export.")?;
        if Self::is_bundled(index) {
            return Err("Add presets to an editable library to export them.".into());
        }
        if self
            .directory
            .as_ref()
            .and_then(|directory| directory.canonicalize().ok())
            .is_some_and(|directory| parent_directory(path).canonicalize().ok() == Some(directory))
        {
            return Err("Choose an export location outside the Model Libraries folder.".into());
        }
        write_file(path, &library.write(), Publish::Replace)
    }
}

fn read_file(path: &Path) -> Result<Vec<u8>, LibraryError> {
    bounded_file::read(path, MAX_BYTES).map_err(|error| match error {
        bounded_file::Error::Open(error) => LibraryError::io("Open library", path, error),
        bounded_file::Error::Read(error) => LibraryError::io("Read library", path, error),
        bounded_file::Error::TooLarge => {
            LibraryError::from("The library exceeds 8 MiB.").in_file(path)
        }
    })
}

fn lock_directory(directory: &Path) -> Result<fs::File, LibraryError> {
    let path = directory.join(".logicraft-model-library.lock");
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| LibraryError::io("Open library lock", &path, error))?;
    lock.lock()
        .map_err(|error| LibraryError::io("Lock libraries", &path, error))?;
    Ok(lock)
}

fn write_file(path: &Path, bytes: &[u8], publish: Publish) -> Result<(), LibraryError> {
    if bytes.len() > MAX_BYTES {
        return Err("The library exceeds 8 MiB.".into());
    }
    atomic_file::write(path, bytes, publish).map_err(|error| LibraryError::Io {
        action: match error.operation {
            Operation::CreateTemporary => "Create temporary file in",
            Operation::WriteTemporary => "Write temporary file",
            Operation::Publish => "Save library",
        },
        path: error.path,
        source: error.source,
    })
}

fn nonce() -> u32 {
    RandomState::new().hash_one("Logicraft model library") as u32 | 0x8000_0000
}

fn user_directory() -> Option<PathBuf> {
    Some(super::application_data_directory()?.join("Model Libraries"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analog::op_amp as op;
    use logicraft_circuit::model_library::{BUNDLED_JSON, FORMAT};
    use serde_json::{Value, json};
    use std::{collections::HashSet, io};

    #[test]
    fn bundled_libraries_round_trip_and_cover_every_family() {
        let mut families = HashSet::new();
        for (library, original) in BUILTIN.iter().zip(BUNDLED_JSON) {
            let written = library.write();
            assert_eq!(
                serde_json::from_slice::<Value>(&written).unwrap(),
                serde_json::from_slice::<Value>(original).unwrap()
            );
            let reopened = Library::read(&written, true).unwrap();
            assert_eq!(reopened.name, library.name);
            assert_eq!(reopened.presets.len(), library.presets.len());
            for (actual, expected) in reopened.presets.iter().zip(&library.presets) {
                assert_eq!(actual.name, expected.name);
                assert_eq!(actual.model, expected.model);
                families.insert(expected.model.family());
            }
        }
        assert_eq!(families, HashSet::from(Family::ALL));
    }

    #[test]
    fn library_import_preserves_the_path_and_underlying_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("preset.json");
        let mut catalog = Catalog::load(None);
        let missing = catalog.import(&path).unwrap_err();
        assert!(matches!(
            missing,
            LibraryError::Io { path: actual, source, .. }
                if actual == path && source.kind() == io::ErrorKind::NotFound
        ));

        fs::write(&path, b"{").unwrap();
        let malformed = catalog.import(&path).unwrap_err();
        assert!(matches!(
            malformed,
            LibraryError::InFile { path: actual, source }
                if actual == path && matches!(*source, LibraryError::Json(_))
        ));
    }

    #[test]
    fn editing_and_sharing_user_presets_preserves_applied_settings() {
        let folder = tempfile::tempdir().unwrap();
        let other_folder = tempfile::tempdir().unwrap();
        let export_folder = tempfile::tempdir().unwrap();
        let mut catalog = Catalog::load(Some(folder.path().to_owned()));
        let mut stale = Catalog::load(Some(folder.path().to_owned()));
        let index = catalog.create("Bench models").unwrap();
        assert!(stale.create("Bench models").is_err());
        let original = Family::OpAmp.default_model();
        catalog
            .put_preset(index, None, "Bench amp", original)
            .unwrap();
        let snapshot = catalog.get(index).unwrap().presets[0].model;
        assert!(snapshot.id() > u16::MAX.into());
        stale.reload();

        let Model::OpAmp(mut edited) = snapshot else {
            unreachable!()
        };
        edited.set_enabled(op::Effect::FiniteGain, true);
        edited.set_value(op::Parameter::Gain, 40_000.0).unwrap();
        edited
            .set_value(op::Parameter::HighCommonModeHeadroom, 3.25)
            .unwrap();
        edited
            .set_value(op::Parameter::UnityGainBandwidth, 200_000.0)
            .unwrap();
        edited
            .set_value(op::Parameter::NegativeSlewRate, 0.75)
            .unwrap();
        catalog
            .put_preset(index, Some(snapshot), "Lab amp", Model::OpAmp(edited))
            .unwrap();
        assert!(
            stale
                .put_preset(index, Some(snapshot), "Stale edit", original)
                .is_err()
        );
        let updated = catalog.find(snapshot).unwrap();
        assert_eq!(updated.name, "Lab amp");
        assert_eq!(updated.model.id(), snapshot.id());
        assert_eq!(updated.model.revision(), snapshot.revision() + 1);
        assert_eq!(
            updated.model,
            Model::OpAmp(edited).as_preset(snapshot.id(), snapshot.revision() + 1)
        );
        let path = export_folder.path().join("shared.json");
        catalog.export(index, &path).unwrap();
        let mut imported = Catalog::load(Some(other_folder.path().to_owned()));
        let imported_index = imported.import(&path).unwrap();
        assert_eq!(
            imported.get(imported_index).unwrap().presets[0].model,
            updated.model
        );
        assert!(imported.import(&path).is_err());
        assert_eq!(
            Catalog::load(Some(other_folder.path().to_owned()))
                .find(snapshot)
                .unwrap()
                .name,
            "Lab amp"
        );
    }

    #[test]
    fn library_import_rejects_invalid_versions_ids_effects_and_parameters() {
        let original = Family::OpAmp.default_model().as_preset(500, 1);
        let mut doc = json!({"format": FORMAT, "version": 1, "name": "Lab", "presets": [original.write("Model")]});
        assert!(Library::read(&serde_json::to_vec(&doc).unwrap(), false).is_ok());
        for (pointer, value) in [
            ("/version", json!(2)),
            ("/presets/0/id", json!(1)),
            (
                "/presets/0/enabledEffects",
                json!(["FiniteGain", "FiniteGain"]),
            ),
            ("/presets/0/enabledEffects", json!(["Unknown"])),
            ("/presets/0/parameters/Gain", json!(-1)),
        ] {
            let old = std::mem::replace(doc.pointer_mut(pointer).unwrap(), value);
            assert!(
                Library::read(&serde_json::to_vec(&doc).unwrap(), false).is_err(),
                "{pointer}"
            );
            *doc.pointer_mut(pointer).unwrap() = old;
        }
    }
}
