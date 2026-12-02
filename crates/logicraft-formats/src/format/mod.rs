//! Native `.logicraft` documents: one JSON encoding for digital and analog
//! circuits. `docs/file-format.md` is the reference for the schema.
use crate::analog::{Choice, Integration, Part as AnalogPart, Settings as AnalogSettings};
use crate::atomic_file::{self, Publish};
use crate::bounded_file;
use crate::bus::Splitter;
use crate::circuit::{
    BUTTON_CYCLES, ButtonMode, CaptionSide, Circuit, Kind, MAX_DELAY_CYCLES, MAX_RECTANGLE_STROKE,
    MAX_SELECTOR_BITS, Node, NumberFormat, PinLayout, Point, RECTANGLE_SIZE, SPEAKER_BUFFER_MS,
    ShiftMode, Symbol, SymbolLayout, Wire,
};
use crate::displays::BusSide;
use crate::keypad::KeypadMode;
use crate::matrix::{MAX_MATRIX_SIZE, MatrixProtocol, MatrixSettings};
use crate::package::{MAX_PACKAGE_PINS, MAX_PIN_SPACING};
use crate::references::{REFERENCE_LIMIT, ReferenceError, References};
use crate::rom::{MAX_ADDRESS_BITS, RomImage};
use crate::sdcard::MAX_SIZE_MIB;
use crate::subcircuit::Module;
use crate::terminal::{BAUD_RANGE, COLUMNS, KeyboardMode, ROWS};
use serde_json::{Map, Value};
use std::{
    collections::HashMap,
    fmt::Write as _,
    path::{Path, PathBuf},
    sync::Arc,
};

pub const FORMAT: &str = "logicraft";
pub const VERSION: u64 = 5;
/// The last version whose multiplexers, demultiplexers and decoders have the
/// select pin inside the body. Later versions place it at the edge.
const LAST_INNER_SELECTORS: u64 = 4;
/// The last version in which a pin or a wire end anywhere along a wire of an
/// analog circuit is connected to it. Later versions connect only at wire ends.
const LAST_ANALOG_CONTACTS_ALONG_WIRES: u64 = 2;
/// The last version whose inverted inputs sit one grid interval further out
/// than the other inputs.
const LAST_OFFSET_INVERTED_PINS: u64 = 1;
pub const EXTENSION: &str = "logicraft";
/// Largest document, in bytes, that a reader accepts.
pub const MAX_FILE_BYTES: u64 = 64 << 20;
pub const MAX_COORDINATE: i64 = 10_000_000;
/// Integers above this value are written as hexadecimal strings, because
/// other JSON tools read numbers as IEEE doubles.
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

type Object = Vec<(&'static str, Value)>;

/// Fields shared by the two versioned device-model payloads.
#[derive(serde::Serialize)]
struct ModelHeader<Effects> {
    source: u32,
    revision: u16,
    effects: Effects,
    custom: bool,
}

#[derive(serde::Deserialize, serde::Serialize)]
struct WirePoint(i32, i32);

const MODEL_VERSION: u64 = 1;

// ---------------------------------------------------------------------------
// Kind identifiers
// ---------------------------------------------------------------------------

pub fn all_kinds() -> impl Iterator<Item = Kind> {
    Kind::library_kinds()
        .chain([Kind::Test, Kind::Subcircuit, Kind::Other])
        .chain(AnalogPart::ALL.iter().copied().map(Kind::Analog))
}

// ---------------------------------------------------------------------------
// Names of enumerated values
// ---------------------------------------------------------------------------

// The IDs belong to the wire format. Each table drives both directions
// and the order in which accepted spellings appear in an error message.
pub(crate) trait NativeChoice: Sized {
    const IDS: &'static [&'static str];

    fn native_id(self) -> &'static str;
    fn from_native_id(id: &str) -> Option<Self>;
}

macro_rules! native_choices {
    ($($choice:ty { $($variant:ident => $id:literal),+ $(,)? })+) => {
        $(
            impl NativeChoice for $choice {
                const IDS: &'static [&'static str] = &[$($id),+];

                fn native_id(self) -> &'static str {
                    match self {
                        $(Self::$variant => $id,)+
                    }
                }

                fn from_native_id(id: &str) -> Option<Self> {
                    match id {
                        $($id => Some(Self::$variant),)+
                        _ => None,
                    }
                }
            }
        )+
    };
}

native_choices! {
    NumberFormat {
        Automatic => "automatic",
        Decimal => "decimal",
        Binary => "binary",
        Hexadecimal => "hexadecimal",
        Octal => "octal",
    }
    ShiftMode {
        Logical => "logical",
        Arithmetic => "arithmetic",
        Rotate => "rotate",
    }
    MatrixProtocol {
        Parallel => "parallel",
        Serial => "serial",
        Ili9341 => "ili9341",
    }
    KeyboardMode {
        Uart => "uart",
        Ps2 => "ps2",
        Matrix => "matrix",
    }
    ButtonMode {
        Hold => "hold",
        Toggle => "toggle",
        Clocked => "clocked",
    }
    KeypadMode {
        Bus => "bus",
        Tone => "tone",
    }
    PinLayout {
        Default => "default",
        Split => "split",
        AllLeft => "left",
        AllRight => "right",
    }
    CaptionSide {
        Automatic => "automatic",
        Above => "above",
        Below => "below",
        Left => "left",
        Right => "right",
        Hidden => "hidden",
    }
    BusSide {
        Left => "left",
        Right => "right",
        Top => "top",
        Bottom => "bottom",
    }
    Integration {
        Trapezoidal => "trapezoidal",
        BackwardEuler => "backwardEuler",
        ExactRcRl => "exactRcRl",
    }
}

/// Reads a text file, rejecting files that are too large or not UTF-8.
pub fn read_text(path: &Path) -> Result<String, String> {
    let bytes = bounded_file::read(path, MAX_FILE_BYTES as usize).map_err(|error| match error {
        bounded_file::Error::Open(error) | bounded_file::Error::Read(error) => error.to_string(),
        bounded_file::Error::TooLarge => "The file is too large to be a circuit.".into(),
    })?;
    String::from_utf8(bytes).map_err(|_| "The file is not UTF-8 text.".into())
}

/// Text and its canonical origin, kept together through detection and decoding.
pub(crate) struct Source {
    pub(crate) path: PathBuf,
    pub(crate) text: String,
}

impl Source {
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        let text = read_text(&path)?;
        Ok(Self { path, text })
    }

    pub(crate) fn native(&self) -> Result<Circuit, String> {
        let references = References::root(Some(&self.path), REFERENCE_LIMIT);
        read_document(
            &self.text,
            self.path.parent(),
            &mut Files::default(),
            &references,
        )
    }
}

/// Encodes a circuit as a native document.
pub fn encode(circuit: &Circuit) -> String {
    circuit.to_json()
}

/// Decodes a native document without resolving external references.
pub fn decode(text: &str) -> Result<Circuit, String> {
    Circuit::from_json(text)
}

/// Encodes a document for transfer in memory without losing linked file
/// identities. Resolved file paths use their absolute locations.
pub fn encode_with_links(circuit: &Circuit) -> String {
    write_document(
        circuit,
        paths::Destination::File {
            canonical_directory: None,
        },
    )
}

/// Reads a replacement with the same reference rules as a native file.
/// A saved document provides the base for relative links. Keep already loaded
/// top-level definitions by exact path so editing the circuit does not reload them.
pub fn decode_replacement(
    text: &str,
    origin: Option<&Path>,
    current: &Circuit,
) -> Result<Circuit, String> {
    let origin = origin.map(|path| {
        path.canonicalize()
            .or_else(|_| {
                let directory = atomic_file::parent_directory(path).canonicalize()?;
                Ok(directory.join(path.file_name().unwrap_or_default()))
            })
            .or_else(|_: std::io::Error| std::path::absolute(path))
            .unwrap_or_else(|_| path.to_owned())
    });
    let references = References::root(origin.as_deref(), REFERENCE_LIMIT);
    read_document(
        text,
        origin.as_deref().and_then(Path::parent),
        &mut Files::for_replacement(current),
        &references,
    )
}

/// Opens a native document and resolves its file references.
pub fn load(path: &Path) -> Result<Circuit, String> {
    Circuit::load(path)
}

/// Publishes a native document atomically.
pub fn save(circuit: &Circuit, path: &Path) -> Result<(), String> {
    circuit.save(path)
}

/// The native decoder's property types and bounds for a component object.
/// Some accepted storage fields only affect particular component kinds.
pub fn component_properties(component: Value) -> Result<(Node, Map<String, Value>), String> {
    read::component_properties(component)
}

/// One component as the native writer stores it. `explicit` includes the
/// properties that are at their default. A subcircuit names its definition
/// without the definition itself.
pub fn component_json(node: &Node, explicit: bool) -> String {
    let mut writer = write::Writer {
        destination: paths::Destination::Memory,
        explicit,
        definitions: Vec::new(),
        subcircuit_settings: false,
        selectors: false,
    };
    let mut out = String::new();
    write::inline_object(&mut out, &writer.node(node));
    out
}

pub fn reference_from(directory: &Path, target: &Path) -> String {
    let directory = directory.canonicalize().ok();
    paths::relative_reference(directory.as_deref(), target)
}

/// Native document operations for a schematic.
pub trait CircuitDocument: Sized {
    fn to_json(&self) -> String;
    fn from_json(text: &str) -> Result<Self, String>;
    fn load(path: &Path) -> Result<Self, String>;
    fn save(&self, path: &Path) -> Result<(), String>;
}

impl CircuitDocument for Circuit {
    /// The native document for this circuit. External subcircuit references
    /// keep the text they were loaded with.
    fn to_json(&self) -> String {
        write_document(self, paths::Destination::Memory)
    }

    /// Reads a native document. References to other files stay unresolved.
    fn from_json(text: &str) -> Result<Self, String> {
        let references = References::root(None, REFERENCE_LIMIT);
        read_document(text, None, &mut Files::default(), &references)
    }

    /// Opens a native `.logicraft` file and the files it references.
    fn load(path: &Path) -> Result<Self, String> {
        Source::open(path)?.native()
    }

    /// Saves the native document, replacing `path` atomically.
    fn save(&self, path: &Path) -> Result<(), String> {
        let first_reference = self
            .nodes
            .iter()
            .position(|node| node.module.is_some() || !node.sd_card.image.is_empty());
        let canonical_directory = (first_reference.is_some() || !self.subcircuits.is_empty())
            .then(|| atomic_file::parent_directory(path).canonicalize().ok())
            .flatten();
        let referenced_nodes = first_reference.map_or(&[][..], |start| &self.nodes[start..]);
        let mut modules = referenced_nodes
            .iter()
            .filter_map(|node| node.module.as_deref())
            .chain(self.subcircuits.iter().map(Arc::as_ref))
            .peekable();
        if modules.peek().is_some() {
            let target = path.canonicalize().ok().or_else(|| {
                canonical_directory
                    .as_ref()
                    .zip(path.file_name())
                    .map(|(directory, name)| directory.join(name))
            });
            if target.is_some_and(|target| modules.any(|module| module.depends_on(&target))) {
                return Err("Saving here would make a subcircuit reference itself.".into());
            }
        }
        let text = write_document(
            self,
            paths::Destination::File {
                canonical_directory: canonical_directory.as_deref(),
            },
        );
        atomic_file::write(path, text.as_bytes(), Publish::Replace)
            .map_err(|error| error.source.to_string())
    }
}

mod kinds;
pub(crate) mod paths;
mod read;
mod write;

use kinds::kind_from_id;
pub use kinds::kind_id;
pub(crate) use read::read_rgb;
use read::{Files, read_document};
use write::write_document;

#[cfg(test)]
mod tests;
