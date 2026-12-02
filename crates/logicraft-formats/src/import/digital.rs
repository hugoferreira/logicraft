//! Importer for circuits saved by Digital (`.dig`), including files in the
//! Digital-shaped encoding that earlier Logicraft versions wrote.
use super::Report;
use crate::analog::{Integration, Part as AnalogPart, Settings as AnalogSettings};
use crate::bus::Splitter;
use crate::circuit::{
    BUTTON_CYCLES, ButtonMode, Circuit, DEFAULT_SPEAKER_BUFFER_MS, DIGITAL_MAX_PACED_CLOCK_HZ,
    Kind, MAX_DELAY_CYCLES, MAX_RECTANGLE_STROKE, MAX_SELECTOR_BITS, Node, NumberFormat, PinLayout,
    Point, RECTANGLE_SIZE, SPEAKER_BUFFER_MS, ShiftMode, Symbol, SymbolLayout, Wire, number,
    parse_rgba,
};
use crate::example_catalog::Library;
use crate::format::{NativeChoice, Source, paths};
use crate::keypad::KeypadMode;
use crate::matrix::{MAX_MATRIX_SIZE, MatrixProtocol, MatrixSettings};
use crate::package::{MAX_PACKAGE_PINS, parse_pin_spacing};
use crate::references::{REFERENCE_LIMIT, References};
use crate::rom::{MAX_ADDRESS_BITS, RomImage};
use crate::sdcard::{MAX_SIZE_MIB, Settings as SdSettings};
use crate::subcircuit::Module;
use crate::terminal::{BAUD_RANGE, COLUMNS, KeyboardMode, ROWS, TerminalSettings};
use std::{
    borrow::Cow,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, OnceLock},
};

const PIN_SPACING_KEY: &str = "logicraftPinSpacing";

/// Reads one Digital circuit document and discards the import report.
pub fn from_xml(xml: &str) -> Result<Circuit, String> {
    parse(xml).map(|(circuit, _)| circuit)
}

/// Opens a Digital circuit and the subcircuit files it references.
pub fn load(path: &Path) -> Result<(Circuit, Report), String> {
    load_source(&Source::open(path)?)
}

pub(super) fn load_source(source: &Source) -> Result<(Circuit, Report), String> {
    let mut loader = Loader::for_path(&source.path);
    let circuit = loader.read_root(&source.path, Some(&source.text))?;
    Ok((circuit, loader.report))
}

pub(super) fn module_source(source: &Source) -> Result<Arc<Module>, String> {
    Loader::for_path(&source.path).read_module(&source.path, Some(&source.text), None)
}

/// Reads one Digital circuit document without resolving subcircuit files.
pub fn parse(xml: &str) -> Result<(Circuit, Report), String> {
    let mut report = Report::default();
    let tree = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let root = tree.root_element();
    if !root.has_tag_name("circuit") {
        return Err("This file is not a Digital circuit.".into());
    }
    let mut circuit = Circuit::default();
    for item in root.children().filter(roxmltree::Node::is_element) {
        match item.tag_name().name() {
            "visualElements" => {
                for element in item.children().filter(roxmltree::Node::is_element) {
                    circuit.nodes.push(read_element(element, &mut report)?);
                }
            }
            "wires" => {
                for element in item.children().filter(|n| n.has_tag_name("wire")) {
                    let a = point(child(element, "p1"))?;
                    let b = point(child(element, "p2"))?;
                    if a != b {
                        circuit.wires.push(Wire(a, b));
                    }
                }
            }
            "logicraftAnalog" => {
                let defaults = AnalogSettings::default();
                circuit.analog = Some(AnalogSettings {
                    step_ns: item
                        .attribute("stepNs")
                        .and_then(|value| value.parse().ok())
                        .filter(|ns| AnalogSettings::STEP_RANGE.contains(ns))
                        .unwrap_or(defaults.step_ns),
                    integration: item
                        .attribute("integration")
                        .and_then(Integration::from_native_id)
                        .unwrap_or(defaults.integration),
                });
            }
            "version" => {
                if item
                    .text()
                    .and_then(|v| v.parse::<u32>().ok())
                    .is_some_and(|v| v > 2)
                {
                    return Err("This circuit uses a newer file format.".into());
                }
            }
            "attributes" => read_symbol(item, &mut circuit.symbol, &mut report),
            "measurementOrdering" => {}
            other => report.dropped("circuit", other),
        }
    }
    for node in &circuit.nodes {
        match (circuit.analog, node.kind) {
            (Some(_), Kind::Analog(_) | Kind::Note | Kind::Rectangle)
            | (None, Kind::Note | Kind::Rectangle) => {}
            (Some(_), _) | (None, Kind::Analog(_)) => {
                return Err("The circuit contains a part from another execution kernel.".into());
            }
            (None, _) => {}
        }
    }
    if circuit.analog.is_some() {
        crate::analog::geometry::separate_legacy_leads(&mut circuit);
    }
    // Digital puts an inverted input one grid interval further out.
    circuit.connect_moved_pins();
    // Digital places the select pin inside the body.
    circuit.connect_moved_selectors();
    Ok((circuit, report))
}

/// The component kind that a Digital element name stands for.
fn kind_of(id: &str) -> Kind {
    static KINDS: LazyLock<HashMap<&str, Kind>> = LazyLock::new(|| {
        let mut kinds = HashMap::from([
            ("DipSwitch", Kind::DipSwitch),
            ("DriverInvSel", Kind::Driver),
        ]);
        for kind in AnalogPart::ALL
            .iter()
            .copied()
            .map(Kind::Analog)
            .chain(Kind::library_kinds())
            .chain([Kind::Test])
        {
            // Keep the first match when legacy identifiers have more than one meaning.
            kinds.entry(kind.id()).or_insert(kind);
        }
        kinds
    });
    KINDS.get(id).copied().unwrap_or_else(|| {
        if id
            .as_bytes()
            .last_chunk::<4>()
            .is_some_and(|suffix| suffix.eq_ignore_ascii_case(b".dig"))
        {
            Kind::Subcircuit
        } else {
            Kind::Other
        }
    })
}

fn number_format(name: &str) -> Option<NumberFormat> {
    Some(match name {
        "def" => NumberFormat::Automatic,
        "dec" => NumberFormat::Decimal,
        "bin" => NumberFormat::Binary,
        "hex" => NumberFormat::Hexadecimal,
        "oct" => NumberFormat::Octal,
        _ => return None,
    })
}

/// An `awt-color` element.
fn color(node: roxmltree::Node<'_, '_>) -> Option<[u8; 3]> {
    let channel = |name| {
        node.children()
            .find(|n| n.has_tag_name(name))?
            .text()?
            .parse()
            .ok()
    };
    Some([channel("red")?, channel("green")?, channel("blue")?])
}

/// Memory contents, either as Digital's word list or as the run-length text
/// that earlier Logicraft versions stored.
fn rom_image(value: roxmltree::Node<'_, '_>) -> Result<RomImage, &'static str> {
    let mut fields = value.children().filter(roxmltree::Node::is_element);
    let Some(length) = fields.next() else {
        return RomImage::from_text(value.text().unwrap_or_default());
    };
    let length = length
        .text()
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&n| n <= crate::rom::CAPACITY)
        .ok_or("Invalid ROM length.")?;
    let mut image = RomImage::default();
    for field in fields {
        let word = field
            .text()
            .and_then(|s| s.parse::<i64>().ok())
            .ok_or("Invalid ROM word.")?;
        image.push(1, word as u64)?;
    }
    if image.len() > length {
        return Err("ROM data exceeds its declared length.");
    }
    if image.len() < length {
        image.push(length - image.len(), 0)?;
    }
    Ok(image)
}

/// Terminal settings in the comma-separated form that earlier Logicraft
/// versions stored: columns, rows, depth, baud, flags, port, keyboard mode.
fn terminal_settings(text: &str) -> Option<TerminalSettings> {
    let mut fields = text.split(',');
    let columns = fields
        .next()?
        .parse::<u8>()
        .ok()?
        .clamp(*COLUMNS.start(), *COLUMNS.end());
    let rows = fields
        .next()?
        .parse::<u8>()
        .ok()?
        .clamp(*ROWS.start(), *ROWS.end());
    let depth = match fields.next()? {
        "1" => 1,
        "8" => 8,
        _ => 4,
    };
    let baud = fields
        .next()?
        .parse::<u32>()
        .ok()?
        .clamp(*BAUD_RANGE.start(), *BAUD_RANGE.end());
    let flags = fields.next()?.parse::<u8>().ok()?;
    let port = fields.next()?.parse::<u16>().ok()?.max(1);
    let keyboard_mode = match fields.next()? {
        "ps2" => KeyboardMode::Ps2,
        "matrix" => KeyboardMode::Matrix,
        _ => KeyboardMode::Uart,
    };
    Some(TerminalSettings {
        columns,
        rows,
        depth,
        baud,
        rx: flags & 1 != 0,
        tx: flags & 2 != 0,
        local_echo: flags & 4 != 0,
        telnet: flags & 8 != 0,
        port,
        keyboard_mode,
    })
}

/// Element state that depends on several attributes, applied once all of
/// them are read.
struct Pending {
    splitter: Option<Box<Splitter>>,
    analog_geometry: Option<Vec<Point>>,
}

/// Reads one `visualElement`.
fn read_element(element: roxmltree::Node<'_, '_>, report: &mut Report) -> Result<Node, String> {
    let id = child(element, "elementName")
        .and_then(|n| n.text())
        .ok_or("A component is missing its type.")?;
    let pos = point(child(element, "pos"))?;
    let mut node = Node::new(kind_of(id), pos, "");
    if matches!(node.kind, Kind::Subcircuit | Kind::Other) {
        node.original_id = id.into();
    }
    node.select_active_low = id == "DriverInvSel";
    if id == "DipSwitch" {
        node.bits = 1;
    }
    let mut pending = Pending {
        splitter: node.splitter.take(),
        analog_geometry: None,
    };
    if let Some(attrs) = child(element, "elementAttributes") {
        for entry in attrs.children().filter(roxmltree::Node::is_element) {
            let mut fields = entry.children().filter(roxmltree::Node::is_element);
            if let (Some(key), Some(value)) = (fields.next().and_then(|n| n.text()), fields.next())
            {
                let value = resolve_reference(value)
                    .ok_or_else(|| format!("Could not resolve the {key} property on {id}."))?;
                apply_attribute(&mut node, &mut pending, id, key, value, report)?;
            }
        }
    }
    // Throw count, position and geometry can arrive in any order.
    if let Kind::Analog(part) = node.kind {
        if part.mechanical() {
            node.initial = node.initial.min(node.analog.max_switch_position(part));
        }
        if let Some(pins) = pending.analog_geometry {
            node.analog.set_geometry(part, &pins);
        }
    }
    node.splitter = pending
        .splitter
        .map(|spec| Box::new(Splitter::new(spec.inputs, spec.outputs, spec.spacing)));
    for extra in element.children().filter(roxmltree::Node::is_element) {
        let tag = extra.tag_name().name();
        if !matches!(tag, "elementName" | "pos" | "elementAttributes") {
            report.dropped(id, tag);
        }
    }
    if node.kind == Kind::Other {
        report.unsupported(id);
    }
    Ok(node)
}

/// Applies one entry of an element's attribute list to the component.
fn apply_attribute(
    node: &mut Node,
    pending: &mut Pending,
    id: &str,
    key: &str,
    value: roxmltree::Node<'_, '_>,
    report: &mut Report,
) -> Result<(), String> {
    let value_text = value.text().unwrap_or_default();
    match key {
        "Input Splitting" | "Output Splitting" | "splitterSpreading"
            if pending.splitter.is_some() =>
        {
            let spec = pending.splitter.as_mut().unwrap();
            match key {
                "Input Splitting" => spec.inputs = value_text.into(),
                "Output Splitting" => spec.outputs = value_text.into(),
                _ => spec.spacing = value_text.parse::<i32>().unwrap_or(1).clamp(1, 20) as u8,
            }
        }
        "NetName" if node.kind == Kind::Tunnel => node.label = value_text.into(),
        "Size" if node.kind.display() => {
            node.display.size = value_text.parse::<u8>().unwrap_or(1).min(5)
        }
        "commonCathode" if node.kind == Kind::SevenSegment => {
            node.display.common = value_text == "true"
        }
        "commonConnectionType" if node.kind == Kind::SevenSegment => {
            node.display.anode = value_text == "anode"
        }
        "Color" if node.kind.light_color() => node.display.color = color(value),
        "intFormat" if node.kind.number_format() => {
            if let Some(format) = number_format(value_text) {
                node.number_format = format;
            } else {
                report.dropped(id, key);
            }
        }
        "dipDefault" if id == "DipSwitch" => {
            node.initial = u64::from(value_text == "true");
        }
        "shapeType" if node.kind == Kind::Subcircuit => {
            node.module_layout = Some(SymbolLayout::from_id(value_text));
        }
        "logicraftBuiltinChip" if node.kind == Kind::Subcircuit && value_text == "true" => {
            node.module = crate::chips::find(id).map(crate::chips::definition);
        }
        PIN_SPACING_KEY if node.kind == Kind::Subcircuit || node.supports_chip_view() => {
            node.chip_pin_spacing = parse_pin_spacing(value_text);
        }
        "logicraftChip" if node.supports_chip_view() => {
            node.chip_view = value_text == "true";
        }
        "pinNumber" if node.kind.public_port() => {
            node.pin_number = value_text
                .trim()
                .parse::<u16>()
                .ok()
                .filter(|&n| (1..=MAX_PACKAGE_PINS).contains(&n));
            if node.pin_number.is_none() {
                report.dropped(id, key);
            }
        }
        "inverterConfig" if node.kind.fan_in() || !node.kind.inverted_pin_names().is_empty() => {
            for pin in value.children().filter(roxmltree::Node::is_element) {
                let name = pin.text().unwrap_or_default();
                let index = if node.kind.fan_in() {
                    name.strip_prefix("In_")
                        .and_then(|number| number.parse::<usize>().ok())
                        .filter(|number| (1..=62).contains(number))
                        .map(|number| number - 1)
                } else {
                    node.kind
                        .inverted_pin_names()
                        .iter()
                        .position(|&pin| !pin.is_empty() && pin == name)
                };
                if let Some(index) = index {
                    node.async_invert |= 1 << index;
                } else {
                    node.unsupported_options = true;
                    report.dropped(id, key);
                }
            }
        }
        "withEnable" if node.kind == Kind::TFlipFlop => {
            node.with_enable = value_text != "false";
        }
        "Label" if !matches!(node.kind, Kind::Note | Kind::Tunnel) => {
            node.label = value_text.into()
        }
        "Description" if node.kind == Kind::Note => node.label = value_text.into(),
        "rotation" => {
            node.rotation = value
                .attribute("rotation")
                .and_then(|v| v.parse::<u8>().ok())
                .unwrap_or(0)
                % 4
        }
        "Bits" if node.kind == Kind::DigitKeypad => {}
        "Bits" if node.kind.width_editable() => {
            node.bits = value_text.parse::<u8>().unwrap_or(1).clamp(1, 64)
        }
        "inputBits" if node.kind == Kind::BitExtend => {
            node.bits = value_text.parse::<u8>().unwrap_or(8).clamp(1, 64);
        }
        "outputBits" if node.kind == Kind::BitExtend => {
            node.output_bits = value_text.parse::<u8>().unwrap_or(16).clamp(1, 64);
        }
        "direction" if node.kind == Kind::Shift => {
            node.shift_right = value_text == "right";
        }
        "barrelSigned" if node.kind == Kind::Shift => {
            node.signed = value_text == "true";
        }
        "barrelShifterMode" if node.kind == Kind::Shift => {
            node.shift_mode = match value_text {
                "arithmetic" => ShiftMode::Arithmetic,
                "rotate" => ShiftMode::Rotate,
                _ => ShiftMode::Logical,
            };
        }
        "remainderPositive" if node.kind == Kind::DigitalDivide => {
            node.remainder_positive = value_text == "true";
        }
        "Signed" if node.kind.signed_arithmetic() => {
            node.signed = value_text == "true";
        }
        "maxValue" if node.kind == Kind::CounterPreset => {
            node.count_max = value_text.parse::<i32>().unwrap_or(0) as u32;
        }
        "AddrBits"
            if node.kind.writable_memory() || matches!(node.kind, Kind::Rom | Kind::RomDual) =>
        {
            node.address_bits = value_text
                .parse::<u8>()
                .unwrap_or(2)
                .clamp(1, MAX_ADDRESS_BITS);
        }
        "logicraftSdImage" if node.kind == Kind::SdCard => {
            node.sd_card.image = value_text.into();
        }
        "logicraftSdSizeMiB" if node.kind == Kind::SdCard => {
            node.sd_card.size_mib = value_text
                .parse::<u32>()
                .unwrap_or(SdSettings::default().size_mib)
                .clamp(1, MAX_SIZE_MIB);
        }
        "logicraftPinLayout" => {
            node.pin_layout = PinLayout::from_native_id(value_text).unwrap_or_default();
        }
        "isProgramMemory" if node.kind.read_only_memory() => {
            node.program_memory = value_text == "true";
        }
        "Data" if node.kind.read_only_memory() => match rom_image(value) {
            Ok(image) => node.rom = Some(Arc::new(image)),
            Err(_) => {
                node.unsupported_options = true;
                report.dropped(id, key);
            }
        },
        "Data" if node.kind == Kind::Eeprom => {
            node.ram_image = Some(Arc::new(rom_image(value)?));
        }
        "splitterSpreading" if node.kind == Kind::BusTransceiver => {
            node.bus_spacing = value_text.parse::<u8>().unwrap_or(1).clamp(1, 16);
        }
        "termWidth" if node.kind == Kind::ParallelTerminal => {
            node.terminal.columns = value_text
                .parse::<u8>()
                .unwrap_or(node.terminal.columns)
                .clamp(
                    *crate::terminal::COLUMNS.start(),
                    *crate::terminal::COLUMNS.end(),
                );
        }
        "termHeight" if node.kind == Kind::ParallelTerminal => {
            node.terminal.rows = value_text
                .parse::<u8>()
                .unwrap_or(node.terminal.rows)
                .clamp(*crate::terminal::ROWS.start(), *crate::terminal::ROWS.end());
        }
        "logicraftRamData" if node.kind.writable_memory() => match rom_image(value) {
            Ok(image) => node.ram_image = Some(Arc::new(image)),
            Err(_) => {
                node.unsupported_options = true;
                report.dropped(id, key);
            }
        },
        "autoReload" if matches!(node.kind, Kind::Rom | Kind::RomDual) => {
            node.unsupported_options |= value_text == "true";
            report.dropped(id, key);
        }
        "Blown" | "blown" if node.kind.can_blow() => {
            node.initial = u64::from(value_text == "true");
        }
        "invertOutput" if node.kind == Kind::StartupReset => {
            node.invert_output = value_text == "true";
        }
        "Inputs" if node.kind == Kind::LookupTable => {
            node.address_bits = value_text.parse::<u8>().unwrap_or(2).clamp(2, 20);
        }
        "invertDriverOutput" if node.kind == Kind::Driver => {
            node.invert_output = value_text == "true";
        }
        "Inputs" if node.kind.fan_in() => {
            node.inputs = value_text.parse::<u8>().unwrap_or(2).clamp(2, 62)
        }
        "Default" if node.kind.initial_storage_value() || node.kind == Kind::Demux => {
            node.initial = number(value_text).unwrap_or(0)
        }
        "Value" if node.kind == Kind::Constant => node.initial = number(value_text).unwrap_or(1),
        "Selector Bits"
            if node.kind.has_selector()
                || matches!(node.kind, Kind::BitSelect | Kind::PinPriorityEncoder) =>
        {
            node.selector_bits = value_text
                .parse::<u8>()
                .unwrap_or(1)
                .clamp(1, MAX_SELECTOR_BITS);
        }
        "flipSelPos"
            if node.kind.has_selector() || matches!(node.kind, Kind::Driver | Kind::BitSelect) =>
        {
            node.flip_selector = value_text == "true"
        }
        "InDefault" if matches!(node.kind, Kind::Input | Kind::DipSwitch) => {
            node.initial = value.attribute("v").and_then(number).unwrap_or(0);
            node.high_z = value.attribute("z") == Some("true");
        }
        "logicraftInOut" if node.kind == Kind::Input => {
            node.bidirectional = match value_text {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            };
        }
        "isHighZ" if node.kind == Kind::Input => node.three_state = value_text == "true",
        "avoidActiveLow" if node.kind == Kind::Input => {
            node.avoid_active_low = value_text == "true"
        }
        "Frequency" if node.kind == Kind::Clock => {
            let frequency = value_text.parse::<i32>().unwrap_or(1).max(1) as u32;
            // Digital runs these clocks at maximum speed. Logicraft paces
            // native clocks beyond this frequency.
            node.frequency = if frequency > DIGITAL_MAX_PACED_CLOCK_HZ {
                i32::MAX as u32
            } else {
                frequency
            };
        }
        "logicraftDuty" if node.kind == Kind::Clock => {
            node.duty = value_text.parse::<u8>().unwrap_or(50).clamp(1, 99);
        }
        "delayTime" if node.kind == Kind::PropagationDelay => {
            node.delay_cycles = value_text.parse::<u16>().unwrap_or(1).clamp(1, 20);
        }
        "logicraftDelayCycles" if node.kind == Kind::DelayedBuffer => {
            node.delay_cycles = value_text
                .parse::<i32>()
                .unwrap_or(1)
                .clamp(1, i32::from(MAX_DELAY_CYCLES)) as u16;
        }
        "logicraftVolume" if node.kind == Kind::Speaker => {
            node.volume = value_text.parse::<u8>().unwrap_or(50).min(100);
        }
        "logicraftSpeakerBuffer" if node.kind == Kind::Speaker => {
            node.speaker_buffer_ms = value_text
                .parse::<u16>()
                .unwrap_or(DEFAULT_SPEAKER_BUFFER_MS)
                .clamp(*SPEAKER_BUFFER_MS.start(), *SPEAKER_BUFFER_MS.end());
        }
        "logicraftMatrixWidth" if node.kind == Kind::MatrixDisplay => {
            node.matrix.width = value_text
                .parse::<u16>()
                .unwrap_or(node.matrix.width)
                .clamp(1, MAX_MATRIX_SIZE);
        }
        "logicraftMatrixHeight" if node.kind == Kind::MatrixDisplay => {
            node.matrix.height = value_text
                .parse::<u16>()
                .unwrap_or(node.matrix.height)
                .clamp(1, MAX_MATRIX_SIZE);
        }
        "logicraftMatrixDepth" if node.kind == Kind::MatrixDisplay => {
            if let Ok(depth) = value_text.parse::<u8>()
                && MatrixSettings::DEPTHS
                    .iter()
                    .any(|&(supported, _)| supported == depth)
            {
                node.matrix.depth = depth;
            }
        }
        "logicraftMatrixProtocol" if node.kind == Kind::MatrixDisplay => {
            node.matrix.protocol = match value_text {
                "serial" => MatrixProtocol::Serial,
                "ili9341" => MatrixProtocol::Ili9341,
                _ => MatrixProtocol::Parallel,
            };
        }
        "logicraftTerminal" if matches!(node.kind, Kind::Terminal | Kind::Keyboard) => {
            node.terminal = terminal_settings(value_text).unwrap_or_default();
        }
        "logicraftKeypadMode" if node.kind == Kind::DigitKeypad => {
            node.keypad_mode = match value_text {
                "tone" => KeypadMode::Tone,
                _ => KeypadMode::Bus,
            };
        }
        "activeLow" if node.kind.button() => {
            node.button.active_low = value_text == "true";
        }
        "logicraftButtonMode" if node.kind.button() => {
            node.button.mode = match value_text {
                "toggle" => ButtonMode::Toggle,
                "clocked" => ButtonMode::Clocked,
                _ => ButtonMode::Hold,
            };
        }
        "logicraftButtonCycles" if node.kind.button() => {
            node.button.cycles = value_text
                .parse::<u16>()
                .unwrap_or(1)
                .clamp(*BUTTON_CYCLES.start(), *BUTTON_CYCLES.end());
        }
        "runRealTime" if node.kind == Kind::Clock => node.realtime = value_text == "true",
        "wideShape" if Kind::GATES.contains(&node.kind) => node.wide = value_text == "true",
        "RectWidth" if node.kind == Kind::Rectangle => {
            node.dimensions.0 = value_text
                .parse::<i32>()
                .unwrap_or(3)
                .clamp(*RECTANGLE_SIZE.start(), *RECTANGLE_SIZE.end());
        }
        "RectHeight" if node.kind == Kind::Rectangle => {
            node.dimensions.1 = value_text
                .parse::<i32>()
                .unwrap_or(3)
                .clamp(*RECTANGLE_SIZE.start(), *RECTANGLE_SIZE.end());
        }
        "logicraftRectStroke" if node.kind == Kind::Rectangle => {
            node.rectangle.stroke = parse_rgba(value_text);
        }
        "logicraftRectStrokeWidth" if node.kind == Kind::Rectangle => {
            node.rectangle.stroke_width = value_text
                .parse::<u8>()
                .unwrap_or(1)
                .min(MAX_RECTANGLE_STROKE);
        }
        "logicraftRectFill" if node.kind == Kind::Rectangle => {
            node.rectangle.fill = parse_rgba(value_text).unwrap_or_default();
        }
        "logicraftAnalogValue" if matches!(node.kind, Kind::Analog(_)) => {
            if let (Kind::Analog(part), Ok(value)) = (node.kind, value_text.parse()) {
                node.analog.set_value(part, value);
            }
        }
        "logicraftAnalogFrequency" if matches!(node.kind, Kind::Analog(part) if part.periodic()) => {
            if let Ok(value) = value_text.parse() {
                node.analog.set_frequency(value);
            }
        }
        "logicraftAnalogSeriesResistance" if matches!(node.kind, Kind::Analog(part) if part.has_series_resistance()) => {
            if let Ok(value) = value_text.parse() {
                node.analog.set_series_resistance(value);
            }
        }
        "logicraftAnalogPosition" if matches!(node.kind, Kind::Analog(part) if part.mechanical()) => {
            if let Ok(position) = value_text.parse() {
                node.initial = position;
            }
        }
        "logicraftAnalogThrows" if node.kind == Kind::Analog(AnalogPart::Spdt) => {
            if let Ok(count) = value_text.parse() {
                node.analog.set_throw_count(count);
            }
        }
        "logicraftAnalogGeometry" if matches!(node.kind, Kind::Analog(_)) => {
            pending.analog_geometry = value_text
                .split_whitespace()
                .map(|pair| {
                    let (x, y) = pair.split_once(',')?;
                    Some(Point(x.parse().ok()?, y.parse().ok()?))
                })
                .collect::<Option<Vec<_>>>();
        }
        key if key.starts_with("logicraftAnalogExtra") && matches!(node.kind, Kind::Analog(_)) => {
            if let (Kind::Analog(part), Ok(index), Ok(value)) = (
                node.kind,
                key["logicraftAnalogExtra".len()..].parse(),
                value_text.parse(),
            ) {
                node.analog.set_extra(part, index, value);
            }
        }
        "logicraftAnalogClosed" if node.kind == Kind::Analog(AnalogPart::Switch) => {
            node.initial = u64::from(value_text == "true");
        }
        "Testdata" if node.kind == Kind::Test => {
            node.test_data = value
                .descendants()
                .find(|n| n.has_tag_name("dataString"))
                .and_then(|n| n.text())
                .map(Arc::from);
        }
        "mirror" => node.mirrored = value_text == "true",
        _ => {
            if key == "inverterConfig"
                || key == "ledPersistence"
                    && node.kind == Kind::SevenSegment
                    && value_text == "true"
            {
                node.unsupported_options = true;
            }
            report.dropped(id, key);
        }
    }
    Ok(())
}

fn attribute<'a, 'input>(
    attributes: Option<roxmltree::Node<'a, 'input>>,
    name: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    attributes?.children().find_map(|entry| {
        let mut fields = entry.children().filter(roxmltree::Node::is_element);
        (fields.next()?.text()? == name)
            .then(|| fields.next())
            .flatten()
    })
}

fn read_symbol(attributes: roxmltree::Node<'_, '_>, symbol: &mut Symbol, report: &mut Report) {
    for entry in attributes.children().filter(roxmltree::Node::is_element) {
        let mut fields = entry.children().filter(roxmltree::Node::is_element);
        let (Some(key), Some(value)) = (fields.next().and_then(|n| n.text()), fields.next()) else {
            continue;
        };
        let text = value.text().unwrap_or_default();
        match key {
            "isGeneric" => symbol.generic = text == "true",
            "Width" => {
                symbol.width = text
                    .parse::<u16>()
                    .unwrap_or(Symbol::DEFAULT_WIDTH)
                    .clamp(*Symbol::WIDTH.start(), *Symbol::WIDTH.end());
            }
            "shapeType" => symbol.layout = SymbolLayout::from_id(text),
            "pinCount" => {
                symbol.pin_count = text.parse::<u16>().unwrap_or(0).min(MAX_PACKAGE_PINS);
            }
            PIN_SPACING_KEY => {
                if let Some(spacing) = parse_pin_spacing(text) {
                    symbol.pin_spacing = spacing;
                }
            }
            "customShape" => {
                for pin in value
                    .children()
                    .find(|n| n.has_tag_name("pins"))
                    .into_iter()
                    .flat_map(|n| n.children())
                    .filter(|n| n.has_tag_name("entry"))
                {
                    let name = pin
                        .children()
                        .find(|n| n.has_tag_name("string"))
                        .and_then(|n| n.text());
                    let pos = pin.descendants().find(|n| n.has_tag_name("pos"));
                    if let (Some(name), Some(pos)) = (name, pos)
                        && let (Some(x), Some(y)) = (coordinate(pos, "x"), coordinate(pos, "y"))
                    {
                        symbol.custom_pins.insert(name.into(), Point(x, y));
                    }
                }
                if value
                    .children()
                    .any(|n| n.has_tag_name("drawables") && n.has_children())
                {
                    report.note("Custom symbol drawings were dropped; pin positions were kept.");
                }
            }
            // Stored ROM contents are applied to the memories they name.
            "romContent" => {}
            other => report.dropped("circuit", other),
        }
    }
}

fn coordinate(node: roxmltree::Node<'_, '_>, name: &str) -> Option<i32> {
    node.attribute(name)?
        .parse::<i32>()
        .ok()
        .filter(|v| v.abs_diff(0) <= 1_000_000)
}

pub struct Loader {
    library: PathBuf,
    cache: HashMap<PathBuf, Arc<Module>>,
    files_by_name: Option<HashMap<String, Option<PathBuf>>>,
    installed_library: OnceLock<Option<PathBuf>>,
    installed_files: Option<HashMap<String, Option<PathBuf>>>,
    pub report: Report,
}

impl Loader {
    pub fn new(path: &Path) -> Self {
        let canonical = path.canonicalize().ok();
        Self::for_path(canonical.as_deref().unwrap_or(path))
    }

    fn for_path(path: &Path) -> Self {
        let parent = path.parent().unwrap_or(Path::new("."));
        if let Some(examples) = parent.ancestors().find(|folder| {
            folder.file_name().is_some_and(|name| name == "examples")
                && folder
                    .parent()
                    .is_some_and(|install| install.join("Digital.jar").is_file())
        }) {
            return Self::for_examples(examples);
        }
        Self::with_library(parent, OnceLock::new())
    }

    fn find_installed_library() -> Option<PathBuf> {
        Library::Digital.locations().find_map(|folder| {
            let folder = folder.canonicalize().ok()?;
            let library = if folder.join("examples").is_dir() {
                folder.join("lib")
            } else {
                folder.parent()?.join("lib")
            };
            library.is_dir().then_some(library)
        })
    }

    fn with_library(library: &Path, installed_library: OnceLock<Option<PathBuf>>) -> Self {
        Self {
            library: library.to_owned(),
            cache: HashMap::new(),
            files_by_name: None,
            installed_library,
            installed_files: None,
            report: Report::default(),
        }
    }

    pub fn for_examples(examples: &Path) -> Self {
        Self::with_library(
            examples,
            OnceLock::from(examples.parent().map(|directory| directory.join("lib"))),
        )
    }

    pub fn circuit(&mut self, path: &Path) -> Result<Circuit, String> {
        let canonical = path.canonicalize().map_err(|e| e.to_string())?;
        self.read_root(&canonical, None)
    }

    pub fn module(&mut self, path: &Path) -> Result<Arc<Module>, String> {
        self.module_at(path, None)
    }

    fn module_at(
        &mut self,
        path: &Path,
        parent: Option<&References<'_>>,
    ) -> Result<Arc<Module>, String> {
        let canonical = path.canonicalize().map_err(|e| e.to_string())?;
        self.read_module(&canonical, None, parent)
    }

    fn read_module(
        &mut self,
        canonical: &Path,
        text: Option<&str>,
        parent: Option<&References<'_>>,
    ) -> Result<Arc<Module>, String> {
        if let Some(module) = self.cache.get(canonical) {
            return Ok(Arc::clone(module));
        }
        let circuit = if let Some(parent) = parent {
            let references = parent
                .file(canonical)
                .map_err(|_| "Circular or excessively deep subcircuit reference.")?;
            self.read(canonical, text, &references)?
        } else {
            self.read_root(canonical, text)?
        };
        let mut module = Module::from_circuit(canonical.to_owned(), circuit)?;
        module.embedded = true;
        let module = Arc::new(module);
        self.cache.insert(canonical.to_owned(), Arc::clone(&module));
        Ok(module)
    }

    fn resolve(&mut self, parent: &Path, reference: &str) -> Option<PathBuf> {
        let normalized = paths::normalize_reference(reference);
        let normalized: &str = normalized.as_ref();
        let candidate = parent.join(normalized);
        if candidate.is_file() {
            return Some(candidate);
        }
        // A bare filename can refer to a circuit in a subfolder of the top file's library.
        if Path::new(normalized).components().count() != 1 {
            return None;
        }
        if let Some(path) = self
            .files_by_name
            .get_or_insert_with(|| index_files(&self.library))
            .get(normalized)
        {
            return path.clone();
        }
        // Probe Digital's installation only after local files cannot satisfy
        // a reference. Standalone circuits need no installed chip library.
        let library = self
            .installed_library
            .get_or_init(Self::find_installed_library)
            .as_ref()?;
        self.installed_files
            .get_or_insert_with(|| index_files(library))
            .get(normalized)
            .and_then(Clone::clone)
    }

    fn read_root(&mut self, canonical: &Path, text: Option<&str>) -> Result<Circuit, String> {
        // Digital's file limit includes its root document.
        let references = References::root(Some(canonical), REFERENCE_LIMIT - 1);
        self.read(canonical, text, &references)
    }

    fn read(
        &mut self,
        canonical: &Path,
        text: Option<&str>,
        references: &References<'_>,
    ) -> Result<Circuit, String> {
        let xml = match text {
            Some(text) => Cow::Borrowed(text),
            None => Cow::Owned(super::read_text(canonical)?),
        };
        let (mut circuit, report) = parse(&xml)?;
        self.report.merge(report);
        let parent = canonical.parent().unwrap_or(Path::new("."));
        for node in &mut circuit.nodes {
            if node.kind == Kind::SdCard {
                node.sd_card.image =
                    paths::resolve_image(Some(parent), std::mem::take(&mut node.sd_card.image));
            }
            if node.kind != Kind::Subcircuit || node.module.is_some() {
                continue;
            }
            let module = if let Some(path) = self.resolve(parent, &node.original_id) {
                self.module_at(&path, Some(references))
            } else {
                crate::chips::find(&node.original_id)
                    .map(crate::chips::definition)
                    .ok_or_else(|| format!("Could not find subcircuit {}.", node.original_id))
            };
            match module {
                Ok(definition) => node.module = Some(definition),
                Err(error) => node.module_error = Some(error),
            }
        }
        apply_stored_roms(&mut circuit, &xml)?;
        Ok(circuit)
    }
}

fn apply_stored_roms(circuit: &mut Circuit, xml: &str) -> Result<(), String> {
    if !xml.contains("<storedRoms>") {
        return Ok(());
    }
    let attributes = roxmltree::Document::parse(xml).map_err(|error| error.to_string())?;
    let root = attributes
        .root_element()
        .children()
        .find(|item| item.has_tag_name("attributes"));
    let Some(roms) = attribute(root, "romContent").filter(|roms| roms.has_tag_name("storedRoms"))
    else {
        return Ok(());
    };
    for node in &mut circuit.nodes {
        let Some(data) = attribute(Some(roms), &node.label) else {
            continue;
        };
        let image = Arc::new(rom_image(data)?);
        if node.kind.read_only_memory() {
            node.rom = Some(image);
        } else if node.kind == Kind::Eeprom {
            node.ram_image = Some(image);
        } else if let Some(module) = &mut node.module
            && module
                .circuit
                .nodes
                .iter()
                .any(|part| part.kind == Kind::Eeprom && part.label == "*")
        {
            for part in &mut Arc::make_mut(module).circuit.nodes {
                if part.kind == Kind::Eeprom && part.label == "*" {
                    part.ram_image = Some(Arc::clone(&image));
                }
            }
        }
    }
    Ok(())
}

fn index_files(folder: &Path) -> HashMap<String, Option<PathBuf>> {
    let mut files = HashMap::new();
    let mut pending = vec![folder.to_owned()];
    let mut visited = 0;
    while let Some(dir) = pending.pop() {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > 10_000 {
                return files;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() && entry.path().extension().is_some_and(|ext| ext == "dig") {
                let name = entry.file_name().to_string_lossy().into_owned();
                files
                    .entry(name)
                    .and_modify(|value| *value = None)
                    .or_insert_with(|| Some(entry.path()));
            }
        }
    }
    files
}

fn child<'a, 'b>(node: roxmltree::Node<'a, 'b>, name: &str) -> Option<roxmltree::Node<'a, 'b>> {
    node.children().find(|c| c.has_tag_name(name))
}

fn resolve_reference<'a, 'b>(mut node: roxmltree::Node<'a, 'b>) -> Option<roxmltree::Node<'a, 'b>> {
    for _ in 0..32 {
        let Some(reference) = node.attribute("reference") else {
            return Some(node);
        };
        let path = if let Some(path) = reference.strip_prefix('/') {
            node = node.document().root();
            path
        } else {
            reference
        };
        for step in path.split('/') {
            if step == ".." {
                node = node.parent()?;
            } else if step != "." {
                let (tag, number) = match step.split_once('[') {
                    Some((tag, n)) => (
                        tag,
                        n.strip_suffix(']')?.parse::<usize>().ok()?.checked_sub(1)?,
                    ),
                    None => (step, 0),
                };
                node = node
                    .children()
                    .filter(|c| c.has_tag_name(tag))
                    .nth(number)?;
            }
        }
    }
    None
}

fn point(node: Option<roxmltree::Node<'_, '_>>) -> Result<Point, String> {
    let coord = |name| {
        node.and_then(|n| n.attribute(name))
            .and_then(|v| v.parse::<i32>().ok())
            .filter(|v| (-10_000_000..=10_000_000).contains(v))
            .ok_or("Invalid circuit coordinates.".to_string())
    };
    Ok(Point(coord("x")?, coord("y")?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digital_import_preserves_blown_diodes_and_fuses() {
        for kind in [Kind::DiodeForward, Kind::DiodeBackward, Kind::Fuse] {
            for (key, blown) in [("Blown", true), ("Blown", false), ("blown", true)] {
                let id = kind.id();
                let xml = format!(
                    r#"<circuit><visualElements><visualElement>
                        <elementName>{id}</elementName>
                        <elementAttributes><entry><string>{key}</string><boolean>{blown}</boolean></entry></elementAttributes>
                        <pos x="0" y="0"/>
                    </visualElement></visualElements></circuit>"#
                );
                let circuit = from_xml(&xml).unwrap();
                assert_eq!(circuit.nodes[0].kind, kind);
                assert_eq!(circuit.nodes[0].initial, u64::from(blown), "{id} {key}");
            }
        }
    }

    #[test]
    fn standalone_circuits_and_sibling_references_skip_library_discovery() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Root.dig");
        let sibling = directory.path().join("Sibling.dig");
        fs::write(&sibling, "<circuit/>").unwrap();
        let mut loader = Loader::for_path(&path);

        loader.read_root(&path, Some("<circuit/>")).unwrap();
        assert_eq!(
            loader.resolve(directory.path(), "Sibling.dig"),
            Some(sibling)
        );
        assert!(loader.installed_library.get().is_none());
    }

    #[test]
    fn legacy_element_lookup_preserves_aliases_and_subcircuit_suffixes() {
        for (id, kind) in [
            ("DipSwitch", Kind::DipSwitch),
            ("DriverInvSel", Kind::Driver),
            ("Terminal", Kind::ParallelTerminal),
            ("LogicraftVt100", Kind::Terminal),
            ("PriorityEncoder", Kind::PinPriorityEncoder),
            ("AnalogResistor", Kind::Analog(AnalogPart::Resistor)),
            ("Parts/adder.DIG", Kind::Subcircuit),
            (".dig", Kind::Subcircuit),
            ("adder.dig/", Kind::Other),
            ("terminal", Kind::Other),
        ] {
            assert_eq!(kind_of(id), kind, "{id}");
        }
    }
}
