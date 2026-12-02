//! Versioned model libraries. Circuit components keep effective model settings of their own.
use crate::analog::{op_amp as op, semiconductor as sc};
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::{error::Error, fmt};

#[derive(Debug)]
pub enum LibraryError {
    Invalid(String),
    Json(serde_json::Error),
    Io {
        action: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    InFile {
        path: PathBuf,
        source: Box<Self>,
    },
}

impl LibraryError {
    pub fn io(action: &'static str, path: &Path, source: io::Error) -> Self {
        Self::Io {
            action,
            path: path.to_owned(),
            source,
        }
    }

    pub fn in_file(self, path: &Path) -> Self {
        Self::InFile {
            path: path.to_owned(),
            source: Box::new(self),
        }
    }
}

impl From<String> for LibraryError {
    fn from(message: String) -> Self {
        Self::Invalid(message)
    }
}

impl From<&str> for LibraryError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(message) => f.write_str(message),
            Self::Json(source) => source.fmt(f),
            Self::Io {
                action,
                path,
                source,
            } => write!(f, "{action} {}: {source}", path.display()),
            Self::InFile { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl Error for LibraryError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Invalid(_) => None,
            Self::Json(source) => Some(source),
            Self::Io { source, .. } => Some(source),
            Self::InFile { source, .. } => Some(source.as_ref()),
        }
    }
}

pub const FORMAT: &str = "logicraft-model-library";
const FIRST_USER_ID: u32 = 256;
const MAX_NAME_CHARS: usize = 96;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Family {
    OpAmp,
    Diode,
    Bjt,
    Mosfet,
}

impl Family {
    pub const ALL: [Self; 4] = [Self::OpAmp, Self::Diode, Self::Bjt, Self::Mosfet];

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|family| family.key() == key)
    }

    fn key(self) -> &'static str {
        match self {
            Self::OpAmp => "opAmp",
            Self::Diode => "diode",
            Self::Bjt => "bjt",
            Self::Mosfet => "mosfet",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OpAmp => "Op-amp",
            Self::Diode => "Diode",
            Self::Bjt => "BJT",
            Self::Mosfet => "MOSFET",
        }
    }

    fn semiconductor(self) -> Option<sc::Family> {
        match self {
            Self::OpAmp => None,
            Self::Diode => Some(sc::Family::Diode),
            Self::Bjt => Some(sc::Family::Bjt),
            Self::Mosfet => Some(sc::Family::Mosfet),
        }
    }

    pub fn default_model(self) -> Model {
        self.semiconductor().map_or_else(
            || Model::OpAmp(op::OpAmpSettings::default()),
            |family| Model::Semiconductor(sc::Settings::new(family)),
        )
    }
}

impl From<sc::Family> for Family {
    fn from(family: sc::Family) -> Self {
        match family {
            sc::Family::Diode => Self::Diode,
            sc::Family::Bjt => Self::Bjt,
            sc::Family::Mosfet => Self::Mosfet,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Model {
    OpAmp(op::OpAmpSettings),
    Semiconductor(sc::Settings),
}

impl Model {
    pub fn family(self) -> Family {
        match self {
            Self::OpAmp(_) => Family::OpAmp,
            Self::Semiconductor(settings) => settings.family().into(),
        }
    }

    pub fn id(self) -> u32 {
        match self {
            Self::OpAmp(settings) => settings.library_id(),
            Self::Semiconductor(settings) => settings.library_id(),
        }
    }

    pub fn revision(self) -> u16 {
        match self {
            Self::OpAmp(settings) => settings.library_revision(),
            Self::Semiconductor(settings) => settings.library_revision(),
        }
    }

    pub fn as_preset(self, id: u32, revision: u16) -> Self {
        match self {
            Self::OpAmp(settings) => Self::OpAmp(settings.with_library_preset(id, revision)),
            Self::Semiconductor(settings) => {
                Self::Semiconductor(settings.with_library_preset(id, revision))
            }
        }
    }

    pub fn write(self, name: &str) -> Value {
        let (effects, parameters, negative): (Vec<_>, _, _) = match self {
            Self::OpAmp(model) => (
                op::Effect::ALL
                    .into_iter()
                    .filter(|&effect| model.enabled(effect))
                    .map(op::Effect::library_key)
                    .collect(),
                write_parameters(
                    op::Parameter::ALL
                        .into_iter()
                        .map(|parameter| (parameter.library_key(), model.value(parameter))),
                ),
                false,
            ),
            Self::Semiconductor(model) => {
                let family = model.family();
                (
                    family
                        .effects()
                        .iter()
                        .copied()
                        .filter(|&effect| model.enabled(effect))
                        .map(sc::Effect::library_key)
                        .collect(),
                    write_parameters(
                        family
                            .all_parameters()
                            .map(|parameter| (parameter.library_key(), model.value(parameter))),
                    ),
                    model.negative(),
                )
            }
        };
        let mut value = json!({"id": self.id(), "revision": self.revision(), "name": name, "family": self.family().key(), "enabledEffects": effects, "parameters": parameters});
        if negative {
            value["negative"] = Value::Bool(true);
        }
        value
    }

    pub fn read(value: &Value, id: u32, revision: u16, family: Family) -> Result<Self, String> {
        let effects = value
            .get("enabledEffects")
            .and_then(Value::as_array)
            .ok_or("Expected an enabledEffects array.")?;
        let parameters = value
            .get("parameters")
            .and_then(Value::as_object)
            .ok_or("Expected a parameters object.")?;
        let negative = value
            .get("negative")
            .map_or(Some(false), Value::as_bool)
            .ok_or("Expected negative to be a boolean.")?;
        let model = if let Some(family) = family.semiconductor() {
            let effects = read_effects(
                effects,
                family
                    .effects()
                    .iter()
                    .copied()
                    .map(|effect| (effect.library_key(), effect.mask())),
            )?;
            let values = read_parameters(
                parameters,
                family.all_parameters().map(sc::Parameter::library_key),
            )?;
            sc::Settings::from_encoding(
                family,
                sc::Encoding {
                    source: id,
                    revision,
                    effects,
                    custom: false,
                    negative,
                    values,
                },
            )
            .map(Self::Semiconductor)
        } else {
            if negative {
                return Err(
                    "Polarity is available only for bipolar transistors and MOSFETs.".into(),
                );
            }
            let effects = read_effects(
                effects,
                op::Effect::ALL
                    .into_iter()
                    .map(|effect| (effect.library_key(), u16::from(effect.mask()))),
            )? as u8;
            let values = read_parameters(
                parameters,
                op::Parameter::ALL
                    .into_iter()
                    .map(op::Parameter::library_key),
            )?;
            values
                .try_into()
                .ok()
                .and_then(|values| {
                    op::OpAmpSettings::from_values(id, revision, effects, false, values)
                })
                .map(Self::OpAmp)
        };
        model.ok_or_else(|| "The parameter values or combination of effects is invalid.".into())
    }
}

fn write_parameters(entries: impl Iterator<Item = (&'static str, f64)>) -> Map<String, Value> {
    entries
        .map(|(key, value)| (key.to_owned(), json!(value)))
        .collect()
}

fn read_parameters(
    parameters: &Map<String, Value>,
    keys: impl Iterator<Item = &'static str>,
) -> Result<Vec<f64>, String> {
    let values = keys
        .map(|key| {
            parameters
                .get(key)
                .and_then(Value::as_f64)
                .ok_or_else(|| format!("Expected a number for {key}."))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if values.len() != parameters.len() {
        return Err("The model has unknown parameters.".into());
    }
    Ok(values)
}

fn read_effects(
    raw: &[Value],
    supported: impl Iterator<Item = (&'static str, u16)> + Clone,
) -> Result<u16, String> {
    raw.iter().try_fold(0, |mask, effect| {
        let name = effect.as_str().ok_or("Expected an effect name.")?;
        let (_, bit) = supported
            .clone()
            .find(|&(key, _)| key == name)
            .ok_or_else(|| format!("Unknown effect {name}."))?;
        if mask & bit != 0 {
            return Err(format!("Effect {name} appears twice."));
        }
        Ok(mask | bit)
    })
}

#[derive(Clone, Debug)]
pub struct Preset {
    pub name: String,
    pub model: Model,
}

#[derive(Clone, Debug)]
pub struct Library {
    pub name: String,
    pub presets: Vec<Preset>,
}

impl Library {
    pub fn read(bytes: &[u8], bundled: bool) -> Result<Self, LibraryError> {
        let doc: Value = serde_json::from_slice(bytes).map_err(LibraryError::Json)?;
        if doc.get("format").and_then(Value::as_str) != Some(FORMAT)
            || doc.get("version").and_then(Value::as_u64) != Some(1)
        {
            return Err("Expected a Logicraft model library, version 1.".into());
        }
        let name = valid_name(doc.get("name").and_then(Value::as_str).unwrap_or_default())?.into();
        let mut presets = Vec::new();
        let mut ids = HashSet::new();
        for raw in doc
            .get("presets")
            .and_then(Value::as_array)
            .ok_or("Expected a presets array.")?
        {
            let name =
                valid_name(raw.get("name").and_then(Value::as_str).unwrap_or_default())?.to_owned();
            let id = raw
                .get("id")
                .and_then(Value::as_u64)
                .and_then(|id| u32::try_from(id).ok())
                .ok_or("Expected a 32-bit preset ID.")?;
            if bundled != (id < FIRST_USER_ID) {
                return Err(format!("Preset {name} uses a reserved or invalid ID.").into());
            }
            let revision = raw
                .get("revision")
                .and_then(Value::as_u64)
                .and_then(|id| u16::try_from(id).ok())
                .filter(|&revision| revision != 0)
                .ok_or("Expected a positive preset revision.")?;
            let family = raw.get("family").and_then(Value::as_str).and_then(Family::from_key)
                .ok_or("Unknown model family.")?;
            if !ids.insert((family, id)) {
                return Err(format!("Duplicate preset ID {id} for {}.", family.label()).into());
            }
            check_preset_name(&presets, family, &name, None)?;
            let model = Model::read(raw, id, revision, family)
                .map_err(|error| format!("{name}: {error}"))?;
            presets.push(Preset { name, model });
        }
        Ok(Self { name, presets })
    }

    pub fn write(&self) -> Vec<u8> {
        let presets: Vec<_> = self
            .presets
            .iter()
            .map(|preset| preset.model.write(&preset.name))
            .collect();
        let mut bytes = serde_json::to_vec_pretty(
            &json!({"format":FORMAT,"version":1,"name":self.name,"presets":presets}),
        )
        .unwrap();
        bytes.push(b'\n');
        bytes
    }
}

pub fn valid_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.chars().any(char::is_control)
    {
        Err("Use a name of 1 to 96 printable characters.".into())
    } else {
        Ok(name)
    }
}

pub fn check_preset_name(
    presets: &[Preset],
    family: Family,
    name: &str,
    editing: Option<u32>,
) -> Result<(), String> {
    if presets.iter().any(|preset| {
        preset.model.family() == family
            && Some(preset.model.id()) != editing
            && preset.name.eq_ignore_ascii_case(name)
    }) {
        return Err(format!(
            "A {} preset named {name} already exists in this library.",
            family.label()
        ));
    }
    Ok(())
}

pub const BUNDLED_JSON: [&[u8]; 2] = [
    include_bytes!("../model-libraries/op-amps.json"),
    include_bytes!("../model-libraries/discrete.json"),
];

pub static BUILTIN: LazyLock<[Library; BUNDLED_JSON.len()]> = LazyLock::new(|| {
    BUNDLED_JSON.map(|bytes| Library::read(bytes, true).expect("valid bundled model library"))
});

pub fn builtin(family: Family, id: u32) -> Model {
    BUILTIN
        .iter()
        .flat_map(|library| &library.presets)
        .find(|preset| preset.model.family() == family && preset.model.id() == id)
        .expect("bundled preset")
        .model
}
