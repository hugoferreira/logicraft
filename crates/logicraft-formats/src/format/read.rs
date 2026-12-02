//! Reads a native document into a circuit.
use super::*;
use crate::subcircuit::ModuleSetting;
use std::fmt;

#[derive(Clone, Copy)]
enum Owner<'a> {
    Document(&'a str),
    Component { number: usize, kind: &'a str },
}

impl fmt::Display for Owner<'_> {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Document(label) => output.write_str(label),
            Self::Component { number, kind } => write!(output, "component {number} ({kind})"),
        }
    }
}

/// The members of one JSON object, consumed as they are read so leftovers can
/// be reported as unknown keys.
struct Members<'a> {
    map: Map<String, Value>,
    owner: Owner<'a>,
    schema: Option<&'a mut Map<String, Value>>,
}

impl Members<'_> {
    fn property(&mut self, key: &str, build: impl FnOnce() -> Value) {
        if let Some(schema) = &mut self.schema {
            schema.insert(key.to_owned(), build());
        }
    }

    fn nested<'a>(&'a mut self, key: &str, map: Map<String, Value>) -> Members<'a> {
        let schema = self.schema.as_deref_mut().map(|schema| {
            let object = &mut schema[key];
            object["properties"] = Value::Object(Map::new());
            object["additionalProperties"] = Value::Bool(false);
            object["properties"].as_object_mut().unwrap()
        });
        Members {
            map,
            owner: self.owner,
            schema,
        }
    }

    fn fail<T>(&self, key: &str, expected: &str) -> Result<T, String> {
        Err(format!("“{key}” on {} must be {expected}.", self.owner))
    }

    fn take(&mut self, key: &str) -> Option<Value> {
        if self.map.is_empty() {
            None
        } else {
            self.map.remove(key)
        }
    }

    fn boolean(&mut self, key: &str) -> Result<Option<bool>, String> {
        self.property(key, || serde_json::json!({"type": "boolean"}));
        match self.take(key) {
            None => Ok(None),
            Some(Value::Bool(value)) => Ok(Some(value)),
            Some(_) => self.fail(key, "true or false"),
        }
    }

    fn text(&mut self, key: &str) -> Result<Option<String>, String> {
        self.property(key, || serde_json::json!({"type": "string"}));
        match self.take(key) {
            None => Ok(None),
            Some(Value::String(value)) => Ok(Some(value)),
            Some(_) => self.fail(key, "a string"),
        }
    }

    /// An unsigned integer, written as a number or as a `0x` string.
    fn unsigned(&mut self, key: &str) -> Result<Option<u64>, String> {
        self.property(key, || serde_json::json!({"anyOf": [{"type": "integer", "minimum": 0}, {"type": "string"}]}));
        match self.take(key) {
            None => Ok(None),
            Some(Value::Number(value)) => match value.as_u64() {
                Some(value) => Ok(Some(value)),
                None => self.fail(key, "a non-negative integer"),
            },
            Some(Value::String(text)) => match crate::circuit::number(&text) {
                Some(value) => Ok(Some(value)),
                None => self.fail(key, "a non-negative integer"),
            },
            Some(_) => self.fail(key, "a non-negative integer"),
        }
    }

    fn narrow_unsigned<T: TryFrom<u64>>(&mut self, key: &str) -> Result<Option<T>, String> {
        Ok(self
            .unsigned(key)?
            .and_then(|value| T::try_from(value).ok()))
    }

    fn optional_real_array<const N: usize>(
        &mut self,
        key: &str,
        expected: &str,
    ) -> Result<Option<[f64; N]>, String> {
        match self.take(key) {
            None => Ok(None),
            Some(value) => match real_array(value) {
                Some(values) => Ok(Some(values)),
                None => self.fail(key, expected),
            },
        }
    }

    /// An integer clamped into `low..=high`.
    fn clamped(&mut self, key: &str, low: u64, high: u64) -> Result<Option<u64>, String> {
        let value = self.unsigned(key)?.map(|value| value.clamp(low, high));
        self.property(key, || serde_json::json!({
            "anyOf": [{"type": "integer", "minimum": low, "maximum": high}, {"type": "string"}],
            "description": "Integer or decimal, binary, or hexadecimal text. Values are clamped to the integer bounds.",
        }));
        Ok(value)
    }

    fn real(&mut self, key: &str) -> Result<Option<f64>, String> {
        self.property(key, || serde_json::json!({"type": "number"}));
        match self.take(key) {
            None => Ok(None),
            Some(Value::Number(value)) => match value.as_f64().filter(|value| value.is_finite()) {
                Some(value) => Ok(Some(value)),
                None => self.fail(key, "a finite number"),
            },
            Some(_) => self.fail(key, "a number"),
        }
    }

    fn choice<T: NativeChoice>(&mut self, key: &str) -> Result<Option<T>, String> {
        let value = self.text(key)?;
        self.property(
            key,
            || serde_json::json!({"type": "string", "enum": T::IDS}),
        );
        let Some(text) = value else {
            return Ok(None);
        };
        match T::from_native_id(&text) {
            Some(option) => Ok(Some(option)),
            None => self.fail(key, &format!("one of {}", T::IDS.join(", "))),
        }
    }

    fn point(&mut self, key: &str) -> Result<Option<Point>, String> {
        self.property(key, || serde_json::json!({"type": "array", "minItems": 2, "maxItems": 2, "items": {"type": "integer", "minimum": -MAX_COORDINATE, "maximum": MAX_COORDINATE}}));
        match self.take(key) {
            None => Ok(None),
            Some(value) => match read_point(&value) {
                Some(point) => Ok(Some(point)),
                None => self.fail(key, "a pair of integer coordinates"),
            },
        }
    }

    fn object(&mut self, key: &str) -> Result<Option<Map<String, Value>>, String> {
        self.property(key, || serde_json::json!({"type": "object"}));
        match self.take(key) {
            None if self.schema.is_some() && matches!(key, "splitter" | "matrix" | "terminal") => {
                Ok(Some(Map::new()))
            }
            None => Ok(None),
            Some(Value::Object(map)) => Ok(Some(map)),
            Some(_) => self.fail(key, "an object"),
        }
    }

    fn finish(&self) -> Result<(), String> {
        match self.map.keys().next() {
            None => Ok(()),
            Some(key) => Err(format!("Unknown property “{key}” on {}.", self.owner)),
        }
    }
}

fn coordinate(value: &Value) -> Option<i32> {
    value
        .as_i64()
        .filter(|value| (-MAX_COORDINATE..=MAX_COORDINATE).contains(value))
        .map(|value| value as i32)
}

fn real_array<const N: usize>(value: Value) -> Option<[f64; N]> {
    let items: &[Value; N] = value.as_array()?.as_slice().try_into().ok()?;
    let mut numbers = [0.0; N];
    for (number, item) in numbers.iter_mut().zip(items) {
        *number = item.as_f64()?;
    }
    Some(numbers)
}

impl<Effects: TryFrom<u64>> ModelHeader<Effects> {
    fn read(model: &mut Members<'_>, version_expected: &str) -> Result<Option<Self>, String> {
        if model.unsigned("version")? != Some(MODEL_VERSION) {
            return model.fail("version", version_expected);
        }
        let source = model.narrow_unsigned("source")?;
        let revision = model.narrow_unsigned("revision")?;
        let effects = model.narrow_unsigned("effects")?;
        let custom = model.boolean("custom")?;
        Ok(match (source, revision, effects, custom) {
            (Some(source), Some(revision), Some(effects), Some(custom)) => Some(Self {
                source,
                revision,
                effects,
                custom,
            }),
            _ => None,
        })
    }
}

fn read_op_amp(
    map: Map<String, Value>,
    owner: Owner<'_>,
) -> Result<crate::analog::op_amp::OpAmpSettings, String> {
    use crate::analog::op_amp::{Encoding, OpAmpSettings};
    let mut model = Members {
        map,
        owner,
        schema: None,
    };
    let header = ModelHeader::read(&mut model, "1 for a configurable op-amp model")?;
    let values = model.take("values").and_then(real_array);
    let common_mode_headroom = model.optional_real_array("commonModeHeadroom", "two numbers")?;
    let dynamics = model.optional_real_array("dynamics", "three numbers")?;
    model.finish()?;
    let (
        Some(ModelHeader {
            source,
            revision,
            effects,
            custom,
        }),
        Some(values),
    ) = (header, values)
    else {
        return model.fail("opAmp", "a complete configurable op-amp model");
    };
    let Some(settings) = OpAmpSettings::from_encoding(Encoding {
        source,
        revision,
        effects,
        custom,
        values,
        common_mode_headroom,
        dynamics,
    }) else {
        return model.fail("opAmp", "a supported configurable op-amp model");
    };
    Ok(settings)
}

fn read_semiconductor(
    map: Map<String, Value>,
    owner: Owner<'_>,
    family: crate::analog::semiconductor::Family,
) -> Result<crate::analog::semiconductor::Settings, String> {
    use crate::analog::semiconductor::{Encoding, Settings};
    let mut model = Members {
        map,
        owner,
        schema: None,
    };
    let header = ModelHeader::read(&mut model, "1 for a semiconductor model")?;
    let negative = model.boolean("negative")?;
    let values = model.take("values").and_then(|value| {
        value
            .as_array()?
            .iter()
            .map(Value::as_f64)
            .collect::<Option<Vec<_>>>()
    });
    let (
        Some(ModelHeader {
            source,
            revision,
            effects,
            custom,
        }),
        Some(negative),
        Some(values),
    ) = (header, negative, values)
    else {
        return model.fail("semiconductor", "a complete semiconductor model");
    };
    let Some(settings) = Settings::from_encoding(
        family,
        Encoding {
            source,
            revision,
            effects,
            custom,
            negative,
            values,
        },
    ) else {
        return model.fail("semiconductor", "a supported semiconductor model");
    };
    model.finish()?;
    Ok(settings)
}

fn read_point(value: &Value) -> Option<Point> {
    let WirePoint(x, y) = serde::Deserialize::deserialize(value).ok()?;
    let valid = |value| (-MAX_COORDINATE..=MAX_COORDINATE).contains(&i64::from(value));
    (valid(x) && valid(y)).then_some(Point(x, y))
}

pub(crate) fn read_rgb(text: &str) -> Option<[u8; 3]> {
    let hex = text.strip_prefix('#').filter(|hex| hex.len() == 6)?;
    let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

fn read_rgba(text: &str) -> Option<[u8; 4]> {
    let hex = text.strip_prefix('#').filter(|hex| hex.len() == 8)?;
    u32::from_str_radix(hex, 16).ok().map(u32::to_be_bytes)
}

enum Definition {
    Pending(Value),
    Active,
    Ready(Result<Arc<Module>, String>),
}

/// State shared by every document opened for one top-level circuit.
#[derive(Default)]
pub(super) struct Files {
    cache: HashMap<PathBuf, Result<Arc<Module>, String>>,
    retained: Option<RetainedLinks>,
}

#[derive(Default)]
struct RetainedLinks {
    paths: HashMap<PathBuf, Arc<Module>>,
    // Old MCP documents used the original basename. None marks a name
    // shared by more than one path.
    names: HashMap<String, Option<PathBuf>>,
}

impl Files {
    // Scan N top-level components in expected O(N + P) time and space,
    // where P is the total length of linked paths and old reference names.
    pub(super) fn for_replacement(circuit: &Circuit) -> Self {
        let mut retained = RetainedLinks::default();
        for node in &circuit.nodes {
            let Some(module) = node
                .module
                .as_ref()
                .filter(|module| !module.embedded && !module.built_in)
            else {
                continue;
            };
            retained
                .paths
                .entry(module.path.clone())
                .or_insert_with(|| Arc::clone(module));
            retained
                .names
                .entry(node.original_id.clone())
                .and_modify(|path| {
                    if path.as_ref() != Some(&module.path) {
                        *path = None;
                    }
                })
                .or_insert_with(|| Some(module.path.clone()));
        }
        Self {
            retained: Some(retained),
            ..Self::default()
        }
    }
}

impl RetainedLinks {
    fn find(
        &self,
        canonical: Option<&Path>,
        reference: &Path,
    ) -> Result<Option<&Arc<Module>>, String> {
        if let Some(path) = canonical {
            return Ok(self.paths.get(path));
        }
        if reference.file_name() != Some(reference.as_os_str()) {
            return Ok(None);
        }
        match reference.to_str().and_then(|name| self.names.get(name)) {
            Some(Some(path)) => Ok(self.paths.get(path)),
            Some(None) => Err(format!(
                "The subcircuit name {} is ambiguous. Use the individual file path.",
                reference.display()
            )),
            None => Ok(None),
        }
    }
}

fn file_reference_error(error: ReferenceError) -> String {
    match error {
        ReferenceError::Cycle => "A subcircuit file refers back to itself.".into(),
        ReferenceError::Depth => "Subcircuits are nested too deeply.".into(),
    }
}

/// One document: its embedded definitions and the folder that relative
/// references start from.
struct Scope<'a> {
    files: &'a mut Files,
    directory: Option<PathBuf>,
    definitions: HashMap<String, Definition>,
    version: u64,
}

impl Scope<'_> {
    fn definition(
        &mut self,
        name: &str,
        references: &References<'_>,
    ) -> Result<Arc<Module>, String> {
        match self.definitions.get_mut(name) {
            None => Err(format!("The definition “{name}” is missing.")),
            Some(Definition::Ready(result)) => result.clone(),
            Some(Definition::Active) => Err(format!("The definition “{name}” contains itself.")),
            Some(slot @ Definition::Pending(_)) => {
                let Definition::Pending(value) = std::mem::replace(slot, Definition::Active) else {
                    unreachable!()
                };
                let result = references
                    .embedded()
                    .map_err(|_| "Subcircuits are nested too deeply.".to_owned())
                    .and_then(|references| {
                        let circuit = self.circuit(
                            value,
                            &format!("definition “{name}”"),
                            false,
                            &references,
                        )?;
                        let mut module = Module::from_circuit(PathBuf::from(name), circuit)?;
                        module.embedded = true;
                        Ok(Arc::new(module))
                    });
                self.definitions
                    .insert(name.into(), Definition::Ready(result.clone()));
                result
            }
        }
    }

    fn file(
        &mut self,
        reference: &str,
        references: &References<'_>,
    ) -> Result<Arc<Module>, String> {
        let missing = || format!("Could not find subcircuit {reference}.");
        let normalized = paths::normalize_reference(reference);
        let literal = Path::new(reference);
        let reference = if literal.is_absolute() {
            literal
        } else {
            Path::new(normalized.as_ref())
        };
        let candidate = match &self.directory {
            Some(directory) => Some(directory.join(reference)),
            None if self.files.retained.is_some() && reference.is_absolute() => {
                Some(reference.to_owned())
            }
            None => None,
        };
        let retained = self
            .files
            .retained
            .as_ref()
            .filter(|_| references.is_root());
        if let Some(module) =
            retained.and_then(|retained| retained.paths.get(candidate.as_deref()?))
        {
            references
                .file(&module.path)
                .map_err(file_reference_error)?;
            return Ok(Arc::clone(module));
        }
        let path = candidate
            .as_deref()
            .and_then(|candidate| candidate.canonicalize().ok());
        if let Some(retained) = retained
            && let Some(module) = retained.find(path.as_deref(), reference)?
        {
            references
                .file(&module.path)
                .map_err(file_reference_error)?;
            return Ok(Arc::clone(module));
        }
        let path = path.ok_or_else(missing)?;
        let child = references.file(&path).map_err(file_reference_error)?;
        if let Some(result) = self.files.cache.get(&path) {
            return result.clone();
        }
        let result = (|| {
            let text = read_text(&path)?;
            let circuit = read_document(&text, path.parent(), self.files, &child)?;
            Module::from_circuit(path.clone(), circuit).map(Arc::new)
        })();
        self.files.cache.insert(path, result.clone());
        result
    }

    fn node(
        &mut self,
        value: Value,
        index: usize,
        references: &References<'_>,
        schema: Option<&mut Map<String, Value>>,
    ) -> Result<Node, String> {
        let Value::Object(mut map) = value else {
            return Err(format!("Component {} must be an object.", index + 1));
        };
        let Some(Value::String(kind_name)) = map.remove("kind") else {
            return Err(format!("Component {} needs a “kind”.", index + 1));
        };
        let kind = kind_from_id(&kind_name)
            .ok_or_else(|| format!("Unknown component kind “{kind_name}”."))?;
        let owner = Owner::Component {
            number: index + 1,
            kind: &kind_name,
        };
        let mut members = Members { map, owner, schema };
        let pos = members
            .point("at")?
            .ok_or_else(|| format!("“at” is missing on {owner}."))?;
        let mut node = Node::new(kind, pos, "");

        if kind == Kind::Subcircuit {
            let builtin = members.text("builtin")?;
            let definition = members.text("definition")?;
            let file = members.text("file")?;
            let resolved = match (builtin, definition, file) {
                (Some(chip), None, None) => {
                    node.original_id = format!("{chip}.dig");
                    crate::chips::find(&node.original_id)
                        .map(crate::chips::definition)
                        .ok_or_else(|| format!("Could not find the built-in chip {chip}."))
                }
                (None, Some(name), None) => {
                    node.original_id = name.clone();
                    self.definition(&name, references)
                }
                (None, None, Some(reference)) => {
                    let resolved = self.file(&reference, references);
                    // A resolved reference is rewritten from the module's path
                    // on save. An unresolved one is kept as written.
                    node.original_id = match &resolved {
                        Ok(module) => module
                            .path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                        Err(_) => reference,
                    };
                    resolved
                }
                _ => {
                    return Err(format!(
                        "The {owner} needs exactly one of “builtin”, “definition” and “file”."
                    ));
                }
            };
            match resolved {
                Ok(module) => node.module = Some(module),
                Err(error) => node.module_error = Some(error),
            }
        } else if let Some(element) = members.text("element")? {
            if kind == Kind::Other {
                node.original_id = element;
            } else if element == "DriverInvSel" {
                // Written by the first builds of this format.
                node.select_active_low = true;
            }
        }
        if let Some(label) = members.text("label")? {
            node.label = label;
        }
        macro_rules! number {
            (@in $members:ident, $key:literal, $field:expr, $low:expr, $high:expr) => {
                if let Some(value) = $members.clamped($key, u64::from($low), u64::from($high))? {
                    $field = value as _;
                }
            };
            ($key:literal, $field:expr, $low:expr, $high:expr) => {
                number!(@in members, $key, $field, $low, $high)
            };
        }
        macro_rules! flag {
            ($key:literal, $field:expr) => {
                if let Some(value) = members.boolean($key)? {
                    $field = value;
                }
            };
        }
        if let Some(rotation) = members.unsigned("rotation")? {
            node.rotation = (rotation % 4) as u8;
        }
        members.property(
            "rotation",
            || serde_json::json!({"type": "integer", "minimum": 0, "maximum": 3}),
        );
        flag!("mirrored", node.mirrored);
        if let Kind::Analog(part) = kind {
            if let Some(side) = members.choice("caption")? {
                node.caption = side;
            }
            flag!("captionValue", node.caption_value);
            if let Some(family) = part.semiconductor_family()
                && let Some(model) = members.object("semiconductor")?
            {
                let settings = read_semiconductor(model, owner, family)?;
                node.set_semiconductor_settings(settings)
                    .map_err(str::to_owned)?;
            }
            if let Some(value) = members.real("value")? {
                node.analog.set_value(part, value);
            }
            if let Some((unit, _, range)) = part.parameter() {
                members.property("value", || {
                    serde_json::json!({
                        "type": "number", "minimum": range.start(), "maximum": range.end(),
                        "description": unit,
                    })
                });
            }
            if let Some(value) = members.real("frequency")? {
                node.analog.set_frequency(value);
            }
            if let Some(value) = members.real("seriesResistance")? {
                node.analog.set_series_resistance(value);
            }
            // The throw count sets how many terminals the geometry describes.
            if let Some(throws) = members.clamped("throws", 2, 255)?
                && part == AnalogPart::Spdt
            {
                node.analog.set_throw_count(throws as u8);
            }
            for (index, field) in part.structure().iter().enumerate() {
                let value = match field.choice {
                    Choice::Count { min, max, .. } => members
                        .clamped(field.key, min.into(), max.into())?
                        .map(|count| count as u8),
                    Choice::Flag => {
                        members.property(field.key, || serde_json::json!({"type": "boolean"}));
                        members
                            .take(field.key)
                            .map(|flag| u8::from(flag == Value::Bool(true)))
                    }
                    Choice::Named(_, keys) => {
                        members.property(
                            field.key,
                            || serde_json::json!({"type": "string", "enum": keys}),
                        );
                        members.take(field.key).and_then(|name| {
                            keys.iter()
                                .position(|key| name.as_str() == Some(key))
                                .map(|choice| choice as u8)
                        })
                    }
                };
                if let Some(value) = value {
                    node.analog.set_structure(part, index, value);
                }
            }
            if part.is_flip_flop()
                && let Some(controls) = members.clamped("controls", 0, 2)?
            {
                node.analog.set_control_pins(part, controls as u8);
            }
            if part.is_gate()
                && part != AnalogPart::NotGate
                && let Some(inputs) = members.clamped("inputs", 2, 255)?
            {
                node.analog.set_gate_inputs(inputs.min(255) as u8);
            }
            members.property("extra", || {
                serde_json::json!({
                    "type": "array", "items": {"type": "number"}, "maxItems": part.extras().len(),
                })
            });
            if let Some(extra) = members.take("extra") {
                let values = extra
                    .as_array()
                    .map(|items| items.iter().map(Value::as_f64).collect::<Option<Vec<_>>>());
                let Some(Some(values)) = values else {
                    return members.fail("extra", "a list of numbers");
                };
                for (slot, value) in values.into_iter().enumerate() {
                    if value.is_finite() {
                        node.analog.set_extra(part, slot, value);
                    }
                }
            }
            if part == AnalogPart::ConfigurableOpAmp
                && let Some(map) = members.object("opAmp")?
            {
                node.analog.set_op_amp(read_op_amp(map, owner)?);
            }
            members.property("geometry", || {
                serde_json::json!({
                    "type": "array", "items": {
                        "type": "array", "minItems": 2, "maxItems": 2, "items": {"type": "integer"}
                    }
                })
            });
            if let Some(geometry) = members.take("geometry") {
                let pins = geometry
                    .as_array()
                    .map(|items| items.iter().map(read_point).collect::<Option<Vec<_>>>());
                let Some(Some(pins)) = pins else {
                    return members.fail("geometry", "a list of coordinate pairs");
                };
                node.analog.set_geometry(part, &pins);
            }
            if let Some(position) = members.unsigned("initial")? {
                node.initial = if part.mechanical() {
                    position.min(node.analog.max_switch_position(part))
                } else if part == AnalogPart::Switch {
                    position.min(1)
                } else {
                    position
                };
            }
        } else {
            number!("frequency", node.frequency, 1u32, i32::MAX as u32);
        }
        number!("bits", node.bits, 1u8, 64u8);
        number!("outputBits", node.output_bits, 1u8, 64u8);
        if !matches!(kind, Kind::Analog(part) if part.is_gate() && part != AnalogPart::NotGate) {
            number!("inputs", node.inputs, 2u8, 62u8);
        }
        number!("selectorBits", node.selector_bits, 1u8, MAX_SELECTOR_BITS);
        flag!("flipSelector", node.flip_selector);
        flag!("selectActiveLow", node.select_active_low);
        if kind == Kind::LookupTable {
            number!("addressBits", node.address_bits, 2u8, 20u8);
        } else {
            number!("addressBits", node.address_bits, 1u8, MAX_ADDRESS_BITS);
        }
        number!("busSpacing", node.bus_spacing, 1u8, 16u8);
        if let Some(map) = members.object("splitter")? {
            let mut splitter = members.nested("splitter", map);
            let fresh = Splitter::default();
            let inputs = splitter.text("inputs")?.unwrap_or(fresh.inputs);
            let outputs = splitter.text("outputs")?.unwrap_or(fresh.outputs);
            let spacing = splitter.clamped("spacing", 1, 20)?.unwrap_or(1) as u8;
            splitter.finish()?;
            if kind == Kind::Splitter {
                node.splitter = Some(Box::new(Splitter::new(inputs, outputs, spacing)));
            }
        }
        if let Some(initial) = members.unsigned("initial")? {
            node.initial = initial;
        }
        flag!("rememberSwitches", node.remember_dip);
        flag!("highZ", node.high_z);
        flag!("threeState", node.three_state);
        node.bidirectional = members.boolean("bidirectional")?;
        flag!("avoidActiveLow", node.avoid_active_low);
        if let Some(pins) = members.unsigned("invertedPins")? {
            node.async_invert = pins;
        }
        flag!("invertOutput", node.invert_output);
        flag!("enable", node.with_enable);
        flag!("signed", node.signed);
        flag!("remainderPositive", node.remainder_positive);
        number!("countMax", node.count_max, 0u32, u32::MAX);
        flag!("shiftRight", node.shift_right);
        if let Some(mode) = members.choice("shiftMode")? {
            node.shift_mode = mode;
        }
        number!("duty", node.duty, 1u8, 99u8);
        flag!("realtime", node.realtime);
        if kind == Kind::PropagationDelay {
            number!("delayCycles", node.delay_cycles, 1u16, 20u16);
        } else {
            number!("delayCycles", node.delay_cycles, 1u16, MAX_DELAY_CYCLES);
        }
        flag!("wide", node.wide);
        if let Some(format) = members.choice("numberFormat")? {
            node.number_format = format;
        }
        if let Some(layout) = members.choice("pinLayout")? {
            node.pin_layout = layout;
        }
        node.pin_number = members
            .clamped("pinNumber", 1, u64::from(MAX_PACKAGE_PINS))?
            .map(|number| number as u16);
        node.module_layout = members
            .text("symbol")?
            .map(|layout| SymbolLayout::from_id(&layout));
        flag!("chipView", node.chip_view);
        node.chip_pin_spacing = members
            .clamped("pinSpacing", 1, u64::from(MAX_PIN_SPACING))?
            .map(|spacing| spacing as u16);
        number!("size", node.display.size, 1u8, 5u8);
        flag!("commonPin", node.display.common);
        flag!("commonAnode", node.display.anode);
        node.display.bus_side = members.choice("segmentBus")?;
        flag!("decimalPoint", node.display.decimal_point);
        flag!("segmentsActiveLow", node.display.active_low);
        if let Some(color) = members.text("color")? {
            match read_rgb(&color) {
                Some(color) => node.display.color = Some(color),
                None => return members.fail("color", "a colour such as #ff8800"),
            }
        }
        if let Some(map) = members.object("matrix")? {
            let mut matrix = members.nested("matrix", map);
            number!(@in matrix, "width", node.matrix.width, 1u16, MAX_MATRIX_SIZE);
            number!(@in matrix, "height", node.matrix.height, 1u16, MAX_MATRIX_SIZE);
            let depth = matrix.unsigned("depth")?;
            matrix.property("depth", || {
                serde_json::json!({
                    "enum": MatrixSettings::DEPTHS.map(|(depth, _)| depth),
                })
            });
            if let Some(depth) = depth {
                if !MatrixSettings::DEPTHS
                    .iter()
                    .any(|&(supported, _)| u64::from(supported) == depth)
                {
                    return matrix.fail("depth", "a supported colour depth");
                }
                node.matrix.depth = depth as u8;
            }
            if let Some(protocol) = matrix.choice("protocol")? {
                node.matrix.protocol = protocol;
            }
            matrix.finish()?;
        }
        if let Some(map) = members.object("terminal")? {
            let mut terminal = members.nested("terminal", map);
            let settings = &mut node.terminal;
            number!(@in terminal, "baud", settings.baud, *BAUD_RANGE.start(), *BAUD_RANGE.end());
            number!(@in terminal, "columns", settings.columns, *COLUMNS.start(), *COLUMNS.end());
            number!(@in terminal, "rows", settings.rows, *ROWS.start(), *ROWS.end());
            if let Some(depth) = terminal.unsigned("depth")? {
                settings.depth = match depth {
                    1 => 1,
                    8 => 8,
                    _ => 4,
                };
            }
            if let Some(value) = terminal.boolean("rx")? {
                settings.rx = value;
            }
            if let Some(value) = terminal.boolean("tx")? {
                settings.tx = value;
            }
            if let Some(value) = terminal.boolean("localEcho")? {
                settings.local_echo = value;
            }
            if let Some(value) = terminal.boolean("telnet")? {
                settings.telnet = value;
            }
            number!(@in terminal, "port", settings.port, 1u16, u16::MAX);
            if let Some(mode) = terminal.choice("keyboardMode")? {
                settings.keyboard_mode = mode;
            }
            terminal.finish()?;
        }
        if let Some(mode) = members.choice("keypadMode")? {
            node.keypad_mode = mode;
        }
        if let Some(mode) = members.choice("buttonMode")? {
            node.button.mode = mode;
        }
        flag!("activeLow", node.button.active_low);
        number!(
            "buttonCycles",
            node.button.cycles,
            *BUTTON_CYCLES.start(),
            *BUTTON_CYCLES.end()
        );
        number!("volume", node.volume, 0u8, 100u8);
        number!(
            "speakerBufferMs",
            node.speaker_buffer_ms,
            *SPEAKER_BUFFER_MS.start(),
            *SPEAKER_BUFFER_MS.end()
        );
        for (key, slot) in [("rom", &mut node.rom), ("ram", &mut node.ram_image)] {
            if let Some(text) = members.text(key)? {
                let image = RomImage::from_text(&text)
                    .map_err(|error| format!("“{key}” on {owner}: {error}"))?;
                *slot = Some(Arc::new(image));
            }
        }
        if node.kind.read_only_memory() {
            flag!("programMemory", node.program_memory);
        }
        if let Some(image) = members.text("sdImage")? {
            node.sd_card.image = paths::resolve_image(self.directory.as_deref(), image);
        }
        number!("sdSizeMiB", node.sd_card.size_mib, 1u32, MAX_SIZE_MIB);
        if let Some(Point(width, height)) = members.point("dimensions")? {
            let clamp = |side: i32| side.clamp(*RECTANGLE_SIZE.start(), *RECTANGLE_SIZE.end());
            node.dimensions = Point(clamp(width), clamp(height));
        }
        if let Some(stroke) = members.text("stroke")? {
            match read_rgba(&stroke) {
                Some(stroke) => node.rectangle.stroke = Some(stroke),
                None => return members.fail("stroke", "a colour such as #ff8800ff"),
            }
        }
        number!(
            "strokeWidth",
            node.rectangle.stroke_width,
            0u8,
            MAX_RECTANGLE_STROKE
        );
        if let Some(fill) = members.text("fill")? {
            match read_rgba(&fill) {
                Some(fill) => node.rectangle.fill = fill,
                None => return members.fail("fill", "a colour such as #ff8800ff"),
            }
        }
        flag!("unsupportedOptions", node.unsupported_options);
        node.test_data = members.text("testData")?.map(Arc::from);
        let port = members.unsigned("portId")?;
        let parameter = members.unsigned("parameterId")?;
        let overrides = members.object("parameters")?;
        node.module_setting = match (port, parameter, overrides) {
            (None, None, None) => None,
            (Some(id), None, None)
                if id != 0 && matches!(kind, Kind::Input | Kind::Output | Kind::Clock) =>
            {
                Some(Arc::new(ModuleSetting::Port(id)))
            }
            (None, Some(id), None) if id != 0 && kind == Kind::Constant => {
                Some(Arc::new(ModuleSetting::Parameter(id)))
            }
            (None, None, Some(map)) if kind == Kind::Subcircuit => {
                let mut values = std::collections::BTreeMap::new();
                let mut encoded = Members {
                    map,
                    owner,
                    schema: None,
                };
                for key in encoded.map.keys().cloned().collect::<Vec<_>>() {
                    let id = key
                        .parse::<u64>()
                        .ok()
                        .filter(|&id| id != 0)
                        .ok_or_else(|| format!("Invalid parameter ID on {owner}: {key}."))?;
                    let value = encoded.unsigned(&key)?.unwrap();
                    if values.insert(id, value).is_some() {
                        return Err(format!("Duplicate parameter ID on {owner}: {key}."));
                    }
                }
                if let Some(module) = &node.module {
                    module.validate_overrides(&values)?;
                }
                Some(Arc::new(ModuleSetting::Overrides(values)))
            }
            _ => return members.fail("subcircuit setting", "valid for this type of component"),
        };
        members.finish()?;
        Ok(node)
    }

    fn circuit(
        &mut self,
        value: Value,
        owner: &str,
        top: bool,
        references: &References<'_>,
    ) -> Result<Circuit, String> {
        let Value::Object(map) = value else {
            return Err(format!("The {owner} must be an object."));
        };
        let owner = Owner::Document(owner);
        let mut members = Members {
            map,
            owner,
            schema: None,
        };
        let mut circuit = Circuit::default();
        let domain = members.text("domain")?;
        let simulation = members.object("simulation")?;
        match domain.as_deref() {
            Some("analog") => {
                let mut settings = AnalogSettings::default();
                if let Some(map) = simulation {
                    let mut simulation = Members {
                        map,
                        owner,
                        schema: None,
                    };
                    if let Some(step) = simulation.clamped(
                        "stepNs",
                        u64::from(*AnalogSettings::STEP_RANGE.start()),
                        u64::from(*AnalogSettings::STEP_RANGE.end()),
                    )? {
                        settings.step_ns = step as u32;
                    }
                    if let Some(integration) = simulation.choice("integration")? {
                        settings.integration = integration;
                    }
                    simulation.finish()?;
                }
                circuit.analog = Some(settings);
            }
            Some("digital") | None if simulation.is_none() => {}
            Some("digital") | None => {
                return members.fail("simulation", "omitted for a digital circuit");
            }
            Some(_) => return members.fail("domain", "digital or analog"),
        }
        if top && domain.is_none() {
            return Err("The document needs a “domain”.".into());
        }
        if let Some(map) = members.object("symbol")? {
            let mut symbol = Members {
                map,
                owner,
                schema: None,
            };
            let target = &mut circuit.symbol;
            if let Some(generic) = symbol.boolean("generic")? {
                target.generic = generic;
            }
            if let Some(explicit_ports) = symbol.boolean("explicitPorts")? {
                target.explicit_ports = explicit_ports;
            }
            if let Some(layout) = symbol.text("layout")? {
                target.layout = SymbolLayout::from_id(&layout);
            }
            if let Some(width) = symbol.clamped(
                "width",
                u64::from(*Symbol::WIDTH.start()),
                u64::from(*Symbol::WIDTH.end()),
            )? {
                target.width = width as u16;
            }
            if let Some(count) = symbol.clamped("pinCount", 0, u64::from(MAX_PACKAGE_PINS))? {
                target.pin_count = count as u16;
            }
            if let Some(spacing) = symbol.clamped("pinSpacing", 1, u64::from(MAX_PIN_SPACING))? {
                target.pin_spacing = spacing as u16;
            }
            if let Some(pins) = symbol.object("pins")? {
                for (name, position) in pins {
                    let Some(position) = read_point(&position) else {
                        return symbol.fail("pins", "a map from pin label to coordinates");
                    };
                    target.custom_pins.insert(name, position);
                }
            }
            symbol.finish()?;
        }
        match members.take("subcircuits") {
            Some(Value::Array(names)) if circuit.analog.is_none() => {
                let mut seen = std::collections::HashSet::new();
                for name in names {
                    let Some(name) = name.as_str().filter(|name| seen.insert(name.to_string()))
                    else {
                        return members.fail("subcircuits", "a list of distinct definition names");
                    };
                    circuit.subcircuits.push(self.definition(name, references)?);
                }
            }
            None => {}
            Some(_) => return members.fail("subcircuits", "a list of digital definition names"),
        }
        match members.take("components") {
            Some(Value::Array(components)) => {
                circuit.nodes.reserve(components.len());
                for (index, component) in components.into_iter().enumerate() {
                    circuit
                        .nodes
                        .push(self.node(component, index, references, None)?);
                }
            }
            None => {}
            Some(_) => return members.fail("components", "a list"),
        }
        match members.take("wires") {
            Some(Value::Array(wires)) => {
                circuit.wires.reserve(wires.len());
                for wire in wires {
                    let ends = wire.as_array().and_then(|ends| match ends.as_slice() {
                        [ax, ay, bx, by] => Some((
                            Point(coordinate(ax)?, coordinate(ay)?),
                            Point(coordinate(bx)?, coordinate(by)?),
                        )),
                        _ => None,
                    });
                    let Some((a, b)) = ends else {
                        return members.fail("wires", "a list of [x1, y1, x2, y2] segments");
                    };
                    if a != b {
                        circuit.wires.push(Wire(a, b));
                    }
                }
            }
            None => {}
            Some(_) => return members.fail("wires", "a list"),
        }
        members.finish()?;
        if self.version <= LAST_OFFSET_INVERTED_PINS {
            circuit.connect_moved_pins();
        }
        if self.version <= LAST_INNER_SELECTORS {
            circuit.connect_moved_selectors();
        }
        if self.version <= LAST_ANALOG_CONTACTS_ALONG_WIRES && circuit.analog.is_some() {
            // Keep what was connected: split each wire where something touched it.
            circuit.join_contacts();
        }
        for node in &circuit.nodes {
            let analog_part = matches!(node.kind, Kind::Analog(_));
            let shared = matches!(node.kind, Kind::Note | Kind::Rectangle | Kind::Tunnel);
            if !shared && analog_part != circuit.analog.is_some() {
                return Err("The circuit contains a part from another execution kernel.".into());
            }
        }
        Ok(circuit)
    }
}

pub(super) fn read_document(
    text: &str,
    directory: Option<&Path>,
    files: &mut Files,
    references: &References<'_>,
) -> Result<Circuit, String> {
    let value: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|error| format!("The file is not valid JSON: {error}."))?;
    let Value::Object(mut map) = value else {
        return Err("This file is not a Logicraft circuit.".into());
    };
    if map.remove("format").as_ref().and_then(Value::as_str) != Some(FORMAT) {
        return Err("This file is not a Logicraft circuit.".into());
    }
    let version = match map.remove("version").as_ref().and_then(Value::as_u64) {
        Some(version @ 1..=VERSION) => version,
        Some(version) if version > VERSION => {
            return Err("This circuit uses a newer file format.".into());
        }
        _ => return Err("The document has no valid format version.".into()),
    };
    let definitions = match map.remove("definitions") {
        None => HashMap::new(),
        Some(Value::Object(definitions)) => definitions
            .into_iter()
            .map(|(name, value)| (name, Definition::Pending(value)))
            .collect(),
        Some(_) => return Err("“definitions” must be an object.".into()),
    };
    let mut scope = Scope {
        files,
        directory: directory.map(Path::to_owned),
        definitions,
        version,
    };
    let circuit = scope.circuit(Value::Object(map), "document", true, references)?;
    Ok(circuit)
}

// Run the component decoder on the same minimal object used by discovery.
// Its field readers publish the accepted JSON syntax and data bounds.
pub(super) fn component_properties(component: Value) -> Result<(Node, Map<String, Value>), String> {
    let mut files = Files::default();
    let mut scope = Scope {
        files: &mut files,
        directory: None,
        definitions: HashMap::new(),
        version: VERSION,
    };
    let mut properties = Map::new();
    let references = References::root(None, REFERENCE_LIMIT);
    let node = scope.node(component, 0, &references, Some(&mut properties))?;
    Ok((node, properties))
}
