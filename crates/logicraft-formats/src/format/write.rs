//! Writes a circuit as a native document.
use super::*;

fn choice(value: impl NativeChoice) -> Value {
    value.native_id().into()
}

#[derive(serde::Serialize)]
struct ModelPayload<Effects, Values, Details> {
    version: u64,
    #[serde(flatten)]
    header: ModelHeader<Effects>,
    values: Values,
    #[serde(flatten)]
    details: Details,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct OpAmpDetails {
    #[serde(skip_serializing_if = "Option::is_none")]
    common_mode_headroom: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dynamics: Option<[f64; 3]>,
}

#[derive(serde::Serialize)]
struct SemiconductorDetails {
    negative: bool,
}

fn integer(value: u64) -> Value {
    if value > MAX_SAFE_INTEGER {
        Value::from(format!("0x{value:x}"))
    } else {
        Value::from(value)
    }
}

fn point(Point(x, y): Point) -> Value {
    serde_json::json!(WirePoint(x, y))
}

fn rgb([r, g, b]: [u8; 3]) -> Value {
    Value::from(format!("#{r:02x}{g:02x}{b:02x}"))
}

fn rgba(color: [u8; 4]) -> Value {
    Value::from(format!("#{:08x}", u32::from_be_bytes(color)))
}

/// Embedded definitions gathered while a document is written.
pub(super) struct Writer<'a> {
    pub(super) destination: paths::Destination<'a>,
    /// Writes every property, including those at their default.
    pub(super) explicit: bool,
    pub(super) definitions: Vec<(String, Arc<Module>)>,
    pub(super) subcircuit_settings: bool,
    /// A multiplexer, demultiplexer or decoder was written. Its select pin
    /// is where only the current version places it.
    pub(super) selectors: bool,
}

impl Writer<'_> {
    fn definition(&mut self, module: &Arc<Module>, hint: &str) -> String {
        if let Some((name, _)) = self
            .definitions
            .iter()
            .find(|(_, known)| Arc::ptr_eq(known, module) || **known == **module)
        {
            return name.clone();
        }
        let stem = |text: &str| {
            Path::new(text)
                .file_stem()
                .map(|stem| stem.to_string_lossy().trim().to_owned())
                .filter(|stem| !stem.is_empty())
        };
        let base = stem(hint)
            .or_else(|| stem(&module.path.to_string_lossy()))
            .unwrap_or_else(|| "Subcircuit".into());
        let mut name = base.clone();
        let mut copy = 2;
        while self.definitions.iter().any(|(used, _)| *used == name) {
            name = format!("{base} {copy}");
            copy += 1;
        }
        self.definitions.push((name.clone(), Arc::clone(module)));
        name
    }

    pub(super) fn node(&mut self, node: &Node) -> Object {
        let default = Node::new(node.kind, node.pos, "");
        // Naming every field makes a new one a compile error until it is stored.
        let Node {
            analog,
            semiconductor: _,
            kind,
            original_id,
            label,
            pos,
            rotation,
            caption,
            caption_value,
            bits,
            inputs,
            bus_spacing,
            selector_bits,
            splitter,
            display,
            matrix,
            terminal,
            number_format,
            module,
            module_setting: _,
            module_error: _,
            module_layout,
            chip_view,
            chip_pin_spacing,
            pin_number,
            async_invert,
            with_enable,
            flip_selector,
            select_active_low,
            signed,
            remainder_positive,
            count_max,
            address_bits,
            output_bits,
            shift_right,
            shift_mode,
            rom,
            program_memory,
            ram_image,
            sd_card,
            pin_layout,
            invert_output,
            initial,
            remember_dip,
            high_z,
            three_state,
            bidirectional,
            avoid_active_low,
            frequency,
            duty,
            delay_cycles,
            volume,
            speaker_buffer_ms,
            realtime,
            wide,
            mirrored,
            dimensions,
            rectangle,
            button,
            keypad_mode,
            unsupported_options,
            test_data,
        } = node;
        let explicit = self.explicit;
        let mut object: Object = vec![("kind", kind_id(*kind).into()), ("at", point(*pos))];
        macro_rules! put {
            ($key:literal, $value:expr, $default:expr) => {
                if explicit || $value != $default {
                    object.push(($key, Value::from($value)));
                }
            };
            ($key:literal, $value:expr, $default:expr, $encode:expr) => {
                if explicit || $value != $default {
                    object.push(($key, ($encode)($value)));
                }
            };
        }
        if *kind == Kind::Subcircuit {
            match module {
                Some(module) if module.built_in => {
                    let chip = module
                        .path
                        .file_stem()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    object.push(("builtin", chip.into()));
                }
                Some(module) if module.embedded => {
                    object.push(("definition", self.definition(module, original_id).into()));
                }
                Some(module) => {
                    let reference = self.destination.module_reference(original_id, &module.path);
                    object.push(("file", reference.into()));
                }
                None => object.push(("file", original_id.clone().into())),
            }
        } else {
            if *kind == Kind::Other && !original_id.is_empty() {
                object.push(("element", original_id.as_str().into()));
            }
        }
        put!("label", label.as_str(), "");
        put!("rotation", *rotation, default.rotation);
        put!("mirrored", *mirrored, default.mirrored);
        if let Kind::Analog(part) = *kind {
            put!("caption", *caption, default.caption, choice);
            put!("captionValue", *caption_value, default.caption_value);
            let fresh = default.analog;
            // Bit patterns are compared so that a negative zero is stored.
            let differs = |a: f64, b: f64| explicit || a.to_bits() != b.to_bits();
            if part.parameter().is_some() && differs(analog.value(), fresh.value()) {
                object.push(("value", analog.value().into()));
            }
            if part.periodic() && differs(analog.frequency(), fresh.frequency()) {
                object.push(("frequency", analog.frequency().into()));
            }
            if part.has_series_resistance()
                && differs(analog.series_resistance(), fresh.series_resistance())
            {
                object.push(("seriesResistance", analog.series_resistance().into()));
            }
            let extras = part.extras().len();
            if (0..extras).any(|index| differs(analog.extra(index), fresh.extra(index))) {
                let values: Vec<f64> = (0..extras).map(|index| analog.extra(index)).collect();
                object.push(("extra", values.into()));
            }
            if part == AnalogPart::ConfigurableOpAmp
                && (explicit || analog.op_amp() != fresh.op_amp())
            {
                let encoding = analog.op_amp().encoding();
                let model = serde_json::json!(ModelPayload {
                    version: MODEL_VERSION,
                    header: ModelHeader {
                        source: encoding.source,
                        revision: encoding.revision,
                        effects: encoding.effects,
                        custom: encoding.custom,
                    },
                    values: encoding.values,
                    details: OpAmpDetails {
                        common_mode_headroom: encoding.common_mode_headroom,
                        dynamics: encoding.dynamics,
                    },
                });
                object.push(("opAmp", model));
            }
            if let Some(settings) = node.semiconductor_settings()
                && (explicit || node.semiconductor.is_some())
            {
                let encoding = settings.encoding();
                let model = serde_json::json!(ModelPayload {
                    version: MODEL_VERSION,
                    header: ModelHeader {
                        source: encoding.source,
                        revision: encoding.revision,
                        effects: encoding.effects,
                        custom: encoding.custom,
                    },
                    values: encoding.values,
                    details: SemiconductorDetails {
                        negative: encoding.negative,
                    },
                });
                object.push(("semiconductor", model));
            }
            if !part.structure().is_empty() {
                for (index, field) in part.structure().iter().enumerate() {
                    let value = analog.structure(part, index);
                    if value == fresh.structure(part, index) {
                        continue;
                    }
                    object.push((
                        field.key,
                        match field.choice {
                            Choice::Count { .. } => value.into(),
                            Choice::Flag => (value != 0).into(),
                            Choice::Named(_, keys) => keys[usize::from(value)].into(),
                        },
                    ));
                }
            } else if part.is_flip_flop() {
                if analog.control_pins(part) != 0 {
                    object.push(("controls", analog.control_pins(part).into()));
                }
            } else if part.is_gate() {
                if analog.gate_inputs() != fresh.gate_inputs() {
                    object.push(("inputs", analog.gate_inputs().into()));
                }
            } else if explicit && part == AnalogPart::Spdt
                || analog.throw_count() != fresh.throw_count()
            {
                object.push(("throws", analog.throw_count().into()));
            }
            if let Some(pins) = analog.geometry() {
                let pins: Vec<Value> = pins[..analog.pins(part).len()]
                    .iter()
                    .copied()
                    .map(point)
                    .collect();
                object.push(("geometry", pins.into()));
            }
        } else {
            put!("frequency", *frequency, default.frequency);
        }
        put!("bits", *bits, default.bits);
        put!("outputBits", *output_bits, default.output_bits);
        put!("inputs", *inputs, default.inputs);
        put!("selectorBits", *selector_bits, default.selector_bits);
        put!("flipSelector", *flip_selector, default.flip_selector);
        put!(
            "selectActiveLow",
            *select_active_low,
            default.select_active_low
        );
        put!("addressBits", *address_bits, default.address_bits);
        put!("busSpacing", *bus_spacing, default.bus_spacing);
        if let Some(splitter) = splitter
            && (explicit || Some(splitter) != default.splitter.as_ref())
        {
            let mut value = Map::new();
            value.insert("inputs".into(), splitter.inputs.clone().into());
            value.insert("outputs".into(), splitter.outputs.clone().into());
            value.insert("spacing".into(), splitter.spacing.into());
            object.push(("splitter", value.into()));
        }
        put!("initial", *initial, default.initial, integer);
        put!("rememberSwitches", *remember_dip, default.remember_dip);
        put!("highZ", *high_z, default.high_z);
        put!("threeState", *three_state, default.three_state);
        if let Some(bidirectional) = bidirectional {
            object.push(("bidirectional", (*bidirectional).into()));
        }
        put!(
            "avoidActiveLow",
            *avoid_active_low,
            default.avoid_active_low
        );
        put!("invertedPins", *async_invert, default.async_invert, integer);
        put!("invertOutput", *invert_output, default.invert_output);
        put!("enable", *with_enable, default.with_enable);
        put!("signed", *signed, default.signed);
        put!(
            "remainderPositive",
            *remainder_positive,
            default.remainder_positive
        );
        put!("countMax", *count_max, default.count_max);
        put!("shiftRight", *shift_right, default.shift_right);
        put!("shiftMode", *shift_mode, default.shift_mode, choice);
        put!("duty", *duty, default.duty);
        put!("realtime", *realtime, default.realtime);
        put!("delayCycles", *delay_cycles, default.delay_cycles);
        put!("wide", *wide, default.wide);
        put!(
            "numberFormat",
            *number_format,
            default.number_format,
            choice
        );
        put!("pinLayout", *pin_layout, default.pin_layout, choice);
        if let Some(number) = pin_number {
            object.push(("pinNumber", (*number).into()));
        }
        if let Some(layout) = module_layout {
            object.push(("symbol", layout.id().into()));
        }
        put!("chipView", *chip_view, default.chip_view);
        if let Some(spacing) = chip_pin_spacing {
            object.push(("pinSpacing", (*spacing).into()));
        }
        put!("size", display.size, default.display.size);
        put!("commonPin", display.common, default.display.common);
        put!("commonAnode", display.anode, default.display.anode);
        if let Some(side) = display.bus_side {
            object.push(("segmentBus", choice(side)));
        }
        put!(
            "decimalPoint",
            display.decimal_point,
            default.display.decimal_point
        );
        put!(
            "segmentsActiveLow",
            display.active_low,
            default.display.active_low
        );
        if let Some(color) = display.color {
            object.push(("color", rgb(color)));
        }
        if explicit && *kind == Kind::MatrixDisplay || *matrix != default.matrix {
            let fresh = default.matrix;
            let mut value = Map::new();
            if explicit || matrix.width != fresh.width {
                value.insert("width".into(), matrix.width.into());
            }
            if explicit || matrix.height != fresh.height {
                value.insert("height".into(), matrix.height.into());
            }
            if explicit || matrix.depth != fresh.depth {
                value.insert("depth".into(), matrix.depth.into());
            }
            if explicit || matrix.protocol != fresh.protocol {
                value.insert("protocol".into(), choice(matrix.protocol));
            }
            object.push(("matrix", value.into()));
        }
        if explicit
            && matches!(
                kind,
                Kind::Terminal | Kind::Keyboard | Kind::ParallelTerminal
            )
            || *terminal != default.terminal
        {
            let fresh = default.terminal;
            let mut value = Map::new();
            macro_rules! member {
                ($key:literal, $field:ident) => {
                    if explicit || terminal.$field != fresh.$field {
                        value.insert($key.into(), terminal.$field.into());
                    }
                };
            }
            member!("baud", baud);
            member!("columns", columns);
            member!("rows", rows);
            member!("depth", depth);
            member!("rx", rx);
            member!("tx", tx);
            member!("localEcho", local_echo);
            member!("telnet", telnet);
            member!("port", port);
            if explicit || terminal.keyboard_mode != fresh.keyboard_mode {
                value.insert("keyboardMode".into(), choice(terminal.keyboard_mode));
            }
            object.push(("terminal", value.into()));
        }
        put!("keypadMode", *keypad_mode, default.keypad_mode, choice);
        put!("buttonMode", button.mode, default.button.mode, choice);
        put!("activeLow", button.active_low, default.button.active_low);
        put!("buttonCycles", button.cycles, default.button.cycles);
        put!("volume", *volume, default.volume);
        put!(
            "speakerBufferMs",
            *speaker_buffer_ms,
            default.speaker_buffer_ms
        );
        if let Some(image) = rom {
            object.push(("rom", image.to_text().into()));
        }
        if *program_memory && kind.read_only_memory() {
            object.push(("programMemory", true.into()));
        }
        if let Some(image) = ram_image {
            object.push(("ram", image.to_text().into()));
        }
        if !sd_card.image.is_empty() {
            let image = self.destination.image_reference(&sd_card.image);
            object.push(("sdImage", image.into()));
        }
        put!("sdSizeMiB", sd_card.size_mib, default.sd_card.size_mib);
        put!("dimensions", *dimensions, default.dimensions, point);
        if let Some(stroke) = rectangle.stroke {
            object.push(("stroke", rgba(stroke)));
        }
        put!(
            "strokeWidth",
            rectangle.stroke_width,
            default.rectangle.stroke_width
        );
        put!("fill", rectangle.fill, default.rectangle.fill, rgba);
        put!(
            "unsupportedOptions",
            *unsupported_options,
            default.unsupported_options
        );
        if let Some(data) = test_data {
            object.push(("testData", data.to_string().into()));
        }
        if let Some(id) = node.port_id() {
            object.push(("portId", integer(id)));
        }
        if let Some(id) = node.parameter_id() {
            object.push(("parameterId", integer(id)));
        }
        if let Some(overrides) = node.parameter_overrides() {
            let values: Map<String, Value> = overrides
                .iter()
                .map(|(&id, &value)| (id.to_string(), integer(value)))
                .collect();
            object.push(("parameters", values.into()));
        }
        self.subcircuit_settings |= node.module_setting.is_some();
        self.selectors |= node.kind.has_selector();
        object
    }

    /// Write one circuit body, leaving its trailing comma or newline to the caller.
    fn circuit(&mut self, out: &mut String, circuit: &Circuit, indent: &str, top: bool) {
        if top || circuit.analog.is_some() {
            let domain = if circuit.analog.is_some() {
                "analog"
            } else {
                "digital"
            };
            let _ = writeln!(out, "{indent}\"domain\": \"{domain}\",");
        }
        if let Some(settings) = circuit.analog {
            let _ = write!(out, "{indent}\"simulation\": ");
            inline_object(
                out,
                &[
                    ("stepNs", settings.step_ns.into()),
                    ("integration", choice(settings.integration)),
                ],
            );
            out.push_str(",\n");
        }
        let fresh = Symbol::default();
        let symbol = &circuit.symbol;
        self.subcircuit_settings |= symbol.explicit_ports || !circuit.subcircuits.is_empty();
        if *symbol != fresh {
            let mut value: Object = Vec::new();
            if symbol.generic {
                value.push(("generic", true.into()));
            }
            if symbol.explicit_ports {
                value.push(("explicitPorts", true.into()));
            }
            if symbol.layout != fresh.layout {
                value.push(("layout", symbol.layout.id().into()));
            }
            if symbol.width != fresh.width {
                value.push(("width", symbol.width.into()));
            }
            if symbol.pin_count != fresh.pin_count {
                value.push(("pinCount", symbol.pin_count.into()));
            }
            if symbol.pin_spacing != fresh.pin_spacing {
                value.push(("pinSpacing", symbol.pin_spacing.into()));
            }
            if !symbol.custom_pins.is_empty() {
                let pins: Map<String, Value> = symbol
                    .custom_pins
                    .iter()
                    .map(|(name, position)| (name.clone(), point(*position)))
                    .collect();
                value.push(("pins", pins.into()));
            }
            let _ = write!(out, "{indent}\"symbol\": ");
            inline_object(out, &value);
            out.push_str(",\n");
        }

        if !circuit.subcircuits.is_empty() {
            let names: Vec<_> = circuit
                .subcircuits
                .iter()
                .map(|module| self.definition(module, &module.path.to_string_lossy()))
                .collect();
            let names = serde_json::to_string(&names).expect("strings are serializable");
            let _ = writeln!(out, "{indent}\"subcircuits\": {names},");
        }
        let _ = write!(out, "{indent}\"components\": [");
        for (index, node) in circuit.nodes.iter().enumerate() {
            out.push_str(if index == 0 { "\n" } else { ",\n" });
            let _ = write!(out, "{indent}  ");
            inline_object(out, &self.node(node));
        }
        if circuit.nodes.is_empty() {
            out.push_str("],\n");
        } else {
            let _ = writeln!(out, "\n{indent}],");
        }
        let _ = write!(out, "{indent}\"wires\": [");
        for (index, &Wire(Point(ax, ay), Point(bx, by))) in circuit.wires.iter().enumerate() {
            out.push_str(if index == 0 { "\n" } else { ",\n" });
            let _ = write!(out, "{indent}  [{ax}, {ay}, {bx}, {by}]");
        }
        if circuit.wires.is_empty() {
            out.push(']');
        } else {
            let _ = write!(out, "\n{indent}]");
        }
    }
}

pub(super) fn inline_object(out: &mut String, object: &[(&str, Value)]) {
    out.push('{');
    for (index, (key, value)) in object.iter().enumerate() {
        out.push_str(if index == 0 { " " } else { ", " });
        let _ = write!(out, "\"{key}\": ");
        inline(out, value);
    }
    out.push_str(if object.is_empty() { "}" } else { " }" });
}

fn inline(out: &mut String, value: &Value) {
    match value {
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index != 0 {
                    out.push_str(", ");
                }
                inline(out, item);
            }
            out.push(']');
        }
        Value::Object(members) => {
            out.push('{');
            for (index, (key, item)) in members.iter().enumerate() {
                out.push_str(if index == 0 { " " } else { ", " });
                inline(out, &Value::from(key.as_str()));
                out.push_str(": ");
                inline(out, item);
            }
            out.push_str(if members.is_empty() { "}" } else { " }" });
        }
        scalar => {
            let _ = write!(out, "{scalar}");
        }
    }
}

pub(super) fn write_document(circuit: &Circuit, destination: paths::Destination<'_>) -> String {
    let mut writer = Writer {
        destination,
        explicit: false,
        definitions: Vec::new(),
        subcircuit_settings: false,
        selectors: false,
    };
    let mut out = String::new();
    let _ = write!(out, "{{\n  \"format\": \"{FORMAT}\",\n  \"version\": ");
    let version_at = out.len();
    out.push_str("3,\n");
    writer.circuit(&mut out, circuit, "  ", true);
    if writer.definitions.is_empty() {
        out.push('\n');
    } else {
        out.push_str(",\n  \"definitions\": {\n");
        // Writing a definition can register the definitions it uses in turn.
        let mut next = 0;
        while let Some((name, module)) = writer.definitions.get(next).cloned() {
            out.push_str("    ");
            inline(&mut out, &Value::from(name));
            out.push_str(": {\n");
            writer.circuit(&mut out, &module.circuit, "      ", false);
            next += 1;
            out.push_str(if next == writer.definitions.len() {
                "\n    }\n"
            } else {
                "\n    },\n"
            });
        }
        out.push_str("  }\n");
    }
    out.push_str("}\n");
    if writer.selectors {
        out.replace_range(version_at..version_at + 1, &VERSION.to_string());
    } else if writer.subcircuit_settings {
        out.replace_range(version_at..version_at + 1, &LAST_INNER_SELECTORS.to_string());
    }
    out
}
