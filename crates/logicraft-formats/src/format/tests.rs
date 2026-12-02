use super::write::{Writer, inline_object};
use super::*;
use crate::subcircuit;
use proptest::prelude::*;
use rstest::rstest;
use std::collections::HashSet;

fn domain_of(kind: Kind) -> Circuit {
    if matches!(kind, Kind::Analog(_)) {
        Circuit::analog_circuit()
    } else {
        Circuit::default()
    }
}

fn reread(circuit: &Circuit) -> Circuit {
    let text = circuit.to_json();
    let reread = Circuit::from_json(&text).unwrap_or_else(|error| panic!("{error}\n{text}"));
    assert_eq!(reread.to_json(), text, "writing is not stable");
    reread
}

proptest! {
    #[test]
    fn native_input_preserves_bus_bits_geometry_and_escaped_text(
        width in 1..=logicraft_circuit::MAX_BUS_WIDTH,
        raw_value in any::<u64>(),
        x in -10_000..=10_000,
        y in -10_000..=10_000,
        label in prop::collection::vec(any::<char>(), 0..32),
        rotation in 0_u8..4,
        mirrored in any::<bool>(),
    ) {
        let mut input = Node::new(Kind::Input, Point(x, y), label.into_iter().collect::<String>());
        input.bits = width;
        input.initial = raw_value & (u64::MAX >> (u64::BITS - u32::from(width)));
        input.rotation = rotation;
        input.mirrored = mirrored;
        let circuit = Circuit { nodes: vec![input], ..Circuit::default() };
        let encoded = encode(&circuit);
        let decoded = decode(&encoded).map_err(TestCaseError::fail)?;
        prop_assert_eq!(&decoded, &circuit);
        prop_assert_eq!(encode(&decoded), encoded);
    }
}

#[rstest]
#[case::largest_javascript_integer((1 << 53) - 1, serde_json::json!((1_u64 << 53) - 1))]
#[case::first_unsafe_integer(1 << 53, serde_json::json!("0x20000000000000"))]
#[case::highest_bit(1 << 63, serde_json::json!("0x8000000000000000"))]
#[case::all_bits(u64::MAX, serde_json::json!("0xffffffffffffffff"))]
fn native_bus_initial_uses_a_lossless_json_representation(
    #[case] value: u64,
    #[case] expected: Value,
) {
    let mut input = Node::new(Kind::Input, Point(0, 0), "");
    input.bits = logicraft_circuit::MAX_BUS_WIDTH;
    input.initial = value;
    let circuit = Circuit {
        nodes: vec![input],
        ..Circuit::default()
    };
    let encoded = encode(&circuit);
    let json: Value = serde_json::from_str(&encoded).unwrap();
    assert_eq!(json["components"][0]["initial"], expected);
    assert_eq!(decode(&encoded).unwrap().nodes[0].initial, value);
}

#[test]
fn kind_identifiers_are_unique_and_pinned() {
    let ids: Vec<&str> = all_kinds().map(kind_id).collect();
    let unique: HashSet<_> = ids.iter().copied().collect();
    assert_eq!(unique.len(), ids.len());
    for kind in all_kinds() {
        assert_eq!(kind_from_id(kind_id(kind)), Some(kind));
    }
    // These spellings are part of the version 1 schema.
    for (kind, id) in [
        (Kind::Input, "input"),
        (Kind::And, "and"),
        (Kind::JkFlipFlop, "jkFlipFlop"),
        (Kind::SevenSegment, "sevenSegment"),
        (Kind::Mos6502, "mos6502"),
        (Kind::SdCard, "sdCard"),
        (Kind::Subcircuit, "subcircuit"),
        (Kind::Other, "other"),
        (Kind::Analog(AnalogPart::Resistor), "analog.resistor"),
        (Kind::Analog(AnalogPart::DcVoltage), "analog.dcVoltage"),
    ] {
        assert_eq!(kind_id(kind), id);
    }
}

/// Every property of every kind at its default, one kind per line.
fn explicit_defaults() -> Vec<String> {
    let mut writer = Writer {
        destination: paths::Destination::Memory,
        explicit: true,
        definitions: Vec::new(),
        subcircuit_settings: false,
        selectors: false,
    };
    all_kinds()
        .filter(|&kind| kind != Kind::Subcircuit)
        .map(|kind| {
            let mut line = String::new();
            inline_object(&mut line, &writer.node(&Node::new(kind, Point(0, 0), "")));
            line
        })
        .collect()
}

#[test]
fn defaults_and_kind_identifiers_match_the_pinned_schema() {
    // A component stores only what differs from its kind's defaults, so
    // a changed default, a renamed kind or a renamed property silently
    // changes existing files. Each needs a `VERSION` bump with a
    // migration. New kinds and new properties only extend the fixture:
    // run the tests once with LOGICRAFT_UPDATE_FIXTURES=1.
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/format/defaults-v1.jsonl"
    );
    let current = explicit_defaults();
    let pinned = std::fs::read_to_string(path).unwrap_or_default();
    for line in pinned.lines() {
        let pinned: Map<String, Value> = serde_json::from_str(line).unwrap();
        let kind = pinned["kind"].as_str().unwrap();
        let now = current
            .iter()
            .map(|line| serde_json::from_str::<Map<String, Value>>(line).unwrap())
            .find(|now| now["kind"] == pinned["kind"])
            .unwrap_or_else(|| panic!("the kind {kind} was renamed or removed"));
        for (property, value) in &pinned {
            assert_eq!(
                now.get(property),
                Some(value),
                "the default of {property} on {kind} changed"
            );
        }
    }
    let extended = pinned.lines().count() != current.len()
        || pinned
            .lines()
            .zip(&current)
            .any(|(pinned, now)| pinned != now);
    if extended {
        if std::env::var_os("LOGICRAFT_UPDATE_FIXTURES").is_some() {
            std::fs::write(path, current.join("\n") + "\n").unwrap();
        } else {
            panic!("kinds or properties were added; rerun with LOGICRAFT_UPDATE_FIXTURES=1");
        }
    }
}

#[test]
fn every_default_component_is_written_as_kind_and_position() {
    for kind in all_kinds().filter(|&kind| kind != Kind::Subcircuit) {
        let mut circuit = domain_of(kind);
        circuit.nodes.push(Node::new(kind, Point(-40, 60), ""));
        let text = circuit.to_json();
        let line = text.lines().find(|line| line.contains("\"kind\"")).unwrap();
        assert_eq!(
            line.trim(),
            format!("{{ \"kind\": \"{}\", \"at\": [-40, 60] }}", kind_id(kind))
        );
        assert_eq!(reread(&circuit), circuit);
    }
}

fn exercised(kind: Kind) -> Node {
    let mut node = Node::new(kind, Point(120, -80), "Lábel \"quoted\"\n");
    node.rotation = 3;
    node.mirrored = true;
    if let Kind::Analog(part) = kind {
        node.caption = crate::circuit::CaptionSide::Left;
        node.caption_value = false;
        if let Some((_, value, range)) = part.parameter() {
            node.analog
                .set_value(part, (value * 1.37).clamp(*range.start(), *range.end()));
        }
        if part.periodic() {
            node.analog.set_frequency(123.456);
        }
        if part.has_series_resistance() {
            node.analog.set_series_resistance(0.1 + 0.2);
        }
        for (index, field) in part.extras().iter().enumerate() {
            node.analog
                .set_extra(part, index, (field.min + field.max) / 3.0);
        }
        if part == AnalogPart::Spdt {
            node.analog.set_throw_count(5);
        }
        let pins: Vec<Point> = (0..node.analog.pins(part).len() as i32)
            .map(|index| Point(index * 40, index * -20))
            .collect();
        node.analog.set_geometry(part, &pins);
        node.initial = node.analog.max_switch_position(part).min(1);
        return node;
    }
    node.bits = 13;
    node.output_bits = 31;
    node.inputs = 5;
    node.selector_bits = 3;
    node.flip_selector = true;
    node.address_bits = 9;
    node.bus_spacing = 4;
    if kind == Kind::Splitter {
        node.splitter = Some(Box::new(Splitter::new("1*8".into(), "0-3,4-7".into(), 2)));
    }
    node.initial = u64::MAX - 5;
    node.high_z = true;
    node.three_state = true;
    node.bidirectional = Some(false);
    node.avoid_active_low = true;
    node.async_invert = 0b1011;
    node.invert_output = !node.invert_output;
    node.with_enable = false;
    node.signed = true;
    node.remainder_positive = false;
    node.count_max = 77;
    node.shift_right = true;
    node.shift_mode = ShiftMode::Rotate;
    node.frequency = 44_100;
    node.duty = 25;
    node.realtime = true;
    node.delay_cycles = 7;
    node.wide = true;
    node.number_format = NumberFormat::Hexadecimal;
    node.pin_layout = PinLayout::Split;
    node.pin_number = Some(14);
    node.module_layout = Some(SymbolLayout::Simple);
    node.select_active_low = true;
    node.chip_view = true;
    node.chip_pin_spacing = Some(3);
    node.display.size = 4;
    node.display.common = true;
    node.display.anode = true;
    node.display.color = Some([1, 2, 255]);
    node.matrix.width = 64;
    node.matrix.height = 48;
    node.matrix.depth = MatrixSettings::DEPTHS[1].0;
    node.matrix.protocol = MatrixProtocol::Ili9341;
    node.terminal.baud = 19_200;
    node.terminal.columns = 40;
    node.terminal.rows = 12;
    node.terminal.depth = 8;
    node.terminal.rx = !node.terminal.rx;
    node.terminal.tx = !node.terminal.tx;
    node.terminal.local_echo = !node.terminal.local_echo;
    node.terminal.telnet = !node.terminal.telnet;
    node.terminal.port = 2323;
    node.terminal.keyboard_mode = KeyboardMode::Ps2;
    node.keypad_mode = KeypadMode::Tone;
    node.button.mode = ButtonMode::Clocked;
    node.button.active_low = !node.button.active_low;
    node.button.cycles = 9;
    node.volume = 80;
    node.speaker_buffer_ms = 120;
    node.rom = Some(Arc::new(RomImage::from_text("3*ff,0,1234").unwrap()));
    node.ram_image = Some(Arc::new(RomImage::from_text("1,2,3").unwrap()));
    node.sd_card.image = "/tmp/card.img".into();
    node.sd_card.size_mib = 64;
    node.dimensions = Point(12, 7);
    node.rectangle.stroke = Some([1, 2, 3, 4]);
    node.rectangle.stroke_width = 3;
    node.rectangle.fill = [9, 8, 7, 6];
    node.unsupported_options = true;
    node.test_data = Some("A B Y\n0 0 0\n".into());
    if kind == Kind::Other {
        node.original_id = "ForeignPart".into();
    }
    node
}

#[test]
fn every_property_of_every_kind_round_trips() {
    for kind in all_kinds().filter(|&kind| kind != Kind::Subcircuit) {
        let mut circuit = domain_of(kind);
        circuit.nodes.push(exercised(kind));
        circuit.wires.push(Wire(Point(0, 0), Point(0, 40)));
        assert_eq!(reread(&circuit), circuit, "{}", kind_id(kind));
    }
}

#[test]
fn negative_zero_and_extreme_analog_values_round_trip() {
    let part = AnalogPart::Capacitor;
    let mut circuit = Circuit::analog_circuit();
    let mut node = Node::new(Kind::Analog(part), Point(0, 0), "");
    node.analog.set_extra(part, 0, -0.0);
    node.analog.set_value(part, 1.000_000_000_000_000_2e-6);
    circuit.nodes.push(node);
    assert_eq!(reread(&circuit), circuit);
    assert!(circuit.to_json().contains("-0.0"));
}

#[test]
fn persisted_choices_are_case_sensitive_and_list_the_native_spellings() {
    let valid = r#"{
        "format": "logicraft", "version": 2, "domain": "digital",
        "components": [{ "kind": "shift", "at": [0, 0], "shiftMode": "arithmetic" }],
        "wires": []
    }"#;
    let circuit = Circuit::from_json(valid).unwrap();
    assert_eq!(circuit.nodes[0].shift_mode, ShiftMode::Arithmetic);
    assert!(circuit.to_json().contains(r#""shiftMode": "arithmetic""#));

    let invalid = valid.replace("arithmetic", "Arithmetic");
    assert_eq!(
        Circuit::from_json(&invalid).unwrap_err(),
        "“shiftMode” on component 1 (shift) must be one of logical, arithmetic, rotate."
    );
}

#[test]
fn symbol_and_simulation_settings_round_trip() {
    let mut circuit = Circuit {
        symbol: Symbol {
            generic: true,
            explicit_ports: true,
            layout: SymbolLayout::Custom,
            width: 7,
            pin_count: 16,
            pin_spacing: 3,
            custom_pins: [
                ("A".to_owned(), Point(0, 20)),
                ("Q".to_owned(), Point(80, 0)),
            ]
            .into(),
        },
        ..Circuit::default()
    };
    assert_eq!(reread(&circuit), circuit);
    circuit.symbol.layout = SymbolLayout::Unsupported("LAYOUT".into());
    assert_eq!(reread(&circuit), circuit);

    let mut analog = Circuit::analog_circuit();
    for integration in [
        Integration::Trapezoidal,
        Integration::BackwardEuler,
        Integration::ExactRcRl,
    ] {
        analog.analog = Some(AnalogSettings {
            step_ns: 400,
            integration,
        });
        assert_eq!(reread(&analog), analog);
    }
}

fn inverter(label: &str) -> Circuit {
    Circuit {
        nodes: vec![
            Node::new(Kind::Input, Point(0, 0), "A"),
            Node::new(Kind::Not, Point(0, 0), ""),
            Node::new(Kind::Output, Point(40, 0), label),
        ],
        ..Circuit::default()
    }
}

fn embedded(name: &str, circuit: Circuit) -> Arc<Module> {
    let mut module = Module::from_circuit(name.into(), circuit).unwrap();
    module.embedded = true;
    Arc::new(module)
}

#[test]
fn embedded_definitions_are_shared_nested_and_renamed_on_collision() {
    let inner = embedded("Inverter", inverter("Y"));
    let mut middle = inverter("Y");
    middle.nodes[1] = subcircuit::component(Arc::clone(&inner), Point(0, 0));
    let middle = embedded("Wrapper", middle);
    let other = embedded("Inverter", inverter("Z"));
    let circuit = Circuit {
        nodes: vec![
            subcircuit::component(Arc::clone(&inner), Point(0, 0)),
            subcircuit::component(Arc::clone(&inner), Point(0, 100)),
            subcircuit::component(middle, Point(0, 200)),
            subcircuit::component(other, Point(0, 300)),
            subcircuit::component(crate::chips::definition(0), Point(0, 400)),
        ],
        ..Circuit::default()
    };
    let text = circuit.to_json();
    assert_eq!(text.matches("\"Inverter\": {").count(), 1);
    assert_eq!(text.matches("\"Inverter 2\": {").count(), 1);
    assert_eq!(text.matches("\"Wrapper\": {").count(), 1);
    assert!(text.contains("\"builtin\": \"7400\""));
    let reread = reread(&circuit);
    assert_eq!(reread.unsupported(), 0);
    let modules: Vec<_> = reread
        .nodes
        .iter()
        .map(|node| node.module.clone().unwrap())
        .collect();
    assert!(Arc::ptr_eq(&modules[0], &modules[1]));
    assert_eq!(modules[0].circuit, inner.circuit);
    assert_eq!(modules[3].circuit.nodes[2].label, "Z");
    assert!(modules[4].built_in);
    let nested = modules[2].circuit.nodes[1].module.as_ref().unwrap();
    assert_eq!(nested.circuit, inner.circuit);
}

fn document(body: &str) -> String {
    format!("{{\"format\":\"logicraft\",\"version\":2,\"domain\":\"digital\",{body}}}")
}

#[test]
fn a_definition_that_contains_itself_is_reported_on_the_component() {
    let text = document(
        r#""components":[{"kind":"subcircuit","at":[0,0],"definition":"Loop"},
                         {"kind":"subcircuit","at":[0,80],"definition":"Absent"}],
           "definitions":{"Loop":{"components":[
               {"kind":"input","at":[0,0],"label":"A"},
               {"kind":"subcircuit","at":[0,40],"definition":"Loop"}]}}"#,
    );
    let circuit = Circuit::from_json(&text).unwrap();
    assert_eq!(circuit.unsupported(), 2);
    let inner = circuit.nodes[0].module.as_ref().unwrap();
    assert!(
        inner.circuit.nodes[1]
            .module_error
            .as_ref()
            .unwrap()
            .contains("contains itself")
    );
    assert!(
        circuit.nodes[1]
            .module_error
            .as_ref()
            .unwrap()
            .contains("missing")
    );
    // The references survive a save, so the file can be repaired.
    assert!(circuit.to_json().contains("\"file\": \"Absent\""));
}

#[test]
fn external_files_resolve_relative_to_the_referring_file_and_detect_cycles() {
    let folder = tempfile::tempdir().unwrap();
    let directory = folder.path().canonicalize().unwrap();
    let parts = directory.join("parts");
    std::fs::create_dir(&parts).unwrap();
    let leaf = parts.join("Leaf.logicraft");
    inverter("Y").save(&leaf).unwrap();
    let mut top = Circuit::default();
    let mut card = Node::new(Kind::SdCard, Point(0, 120), "Storage");
    card.sd_card.image = directory.join("storage.img").to_string_lossy().into_owned();
    top.nodes.push(card);
    top.nodes.push(subcircuit::component(
        crate::import::module(&leaf).unwrap(),
        Point(0, 0),
    ));
    let top_path = directory.join("Top.logicraft");
    assert!(top.save(&leaf).unwrap_err().contains("reference itself"));
    top.save(&top_path).unwrap();
    let text = std::fs::read_to_string(&top_path).unwrap();
    assert!(text.contains(r#""sdImage": "storage.img""#), "{text}");
    assert!(
        text.contains("\"file\": \"parts/Leaf.logicraft\""),
        "{text}"
    );
    assert!(!text.contains("definitions"));
    let reopened = Circuit::load(&top_path).unwrap();
    assert_eq!(reopened.unsupported(), 0);
    assert_eq!(reopened, top);

    std::fs::write(
        &leaf,
        document(r#""components":[{"kind":"subcircuit","at":[0,0],"file":"../Top.logicraft"}]"#),
    )
    .unwrap();
    let cyclic = Circuit::load(&top_path).unwrap();
    assert_eq!(cyclic.unsupported(), 1);
}

#[test]
fn native_and_digital_sd_images_resolve_from_the_document_directory() {
    let folder = tempfile::tempdir().unwrap();
    let directory = folder.path().canonicalize().unwrap();
    let native = directory.join("Cards.logicraft");
    std::fs::write(
        &native,
        document(
            r#""components":[
                {"kind":"sdCard","at":[0,0],"sdImage":"storage/card.img"},
                {"kind":"sdCard","at":[80,0],"sdImage":""}
            ]"#,
        ),
    )
    .unwrap();
    let digital = directory.join("Cards.dig");
    std::fs::write(
        &digital,
        r#"<circuit><visualElements>
            <visualElement><elementName>LogicraftSdCard</elementName><elementAttributes>
                <entry><string>logicraftSdImage</string><string>storage/card.img</string></entry>
            </elementAttributes><pos x="0" y="0"/></visualElement>
            <visualElement><elementName>LogicraftSdCard</elementName><elementAttributes>
                <entry><string>logicraftSdImage</string><string></string></entry>
            </elementAttributes><pos x="80" y="0"/></visualElement>
        </visualElements></circuit>"#,
    )
    .unwrap();
    for file in [native, digital] {
        let circuit = crate::import::open(&file).unwrap().circuit;
        assert_eq!(
            circuit.nodes[0].sd_card.image,
            directory.join("storage/card.img").to_string_lossy()
        );
        assert!(circuit.nodes[1].sd_card.image.is_empty());

        let saved = directory.join("Saved.logicraft");
        circuit.save(&saved).unwrap();
        let text = std::fs::read_to_string(&saved).unwrap();
        assert!(text.contains(r#""sdImage": "storage/card.img""#), "{text}");
        assert_eq!(Circuit::load(&saved).unwrap(), circuit);
    }
}

#[test]
fn malformed_documents_are_rejected_with_a_reason() {
    for (text, reason) in [
        ("".to_owned(), "not valid JSON"),
        ("[]".to_owned(), "not a Logicraft circuit"),
        (
            "{\"format\":\"other\",\"version\":1}".to_owned(),
            "not a Logicraft circuit",
        ),
        (
            "{\"format\":\"logicraft\"}".to_owned(),
            "no valid format version",
        ),
        (
            "{\"format\":\"logicraft\",\"version\":0}".to_owned(),
            "no valid format version",
        ),
        (
            format!("{{\"format\":\"logicraft\",\"version\":{}}}", VERSION + 1),
            "newer file format",
        ),
        (
            "{\"format\":\"logicraft\",\"version\":1}".to_owned(),
            "needs a “domain”",
        ),
        (document("\"extra\":1"), "Unknown property “extra”"),
        (document("\"components\":{}"), "“components”"),
        (document("\"components\":[1]"), "must be an object"),
        (document("\"components\":[{}]"), "needs a “kind”"),
        (
            document("\"components\":[{\"kind\":\"warp\",\"at\":[0,0]}]"),
            "Unknown component kind",
        ),
        (
            document("\"components\":[{\"kind\":\"and\"}]"),
            "“at” is missing",
        ),
        (
            document("\"components\":[{\"kind\":\"and\",\"at\":[0]}]"),
            "“at”",
        ),
        (
            document("\"components\":[{\"kind\":\"and\",\"at\":[0,1e9]}]"),
            "“at”",
        ),
        (
            document("\"components\":[{\"kind\":\"and\",\"at\":[0,0],\"bitz\":2}]"),
            "Unknown property “bitz” on component 1 (and).",
        ),
        (
            document("\"components\":[{\"kind\":\"and\",\"at\":[0,0],\"bits\":\"x\"}]"),
            "“bits”",
        ),
        (
            document("\"components\":[{\"kind\":\"and\",\"at\":[0,0],\"bits\":-1}]"),
            "“bits”",
        ),
        (
            document("\"components\":[{\"kind\":\"and\",\"at\":[0,0],\"wide\":1}]"),
            "“wide”",
        ),
        (
            document("\"components\":[{\"kind\":\"and\",\"at\":[0,0],\"shiftMode\":\"up\"}]"),
            "“shiftMode”",
        ),
        (
            document("\"components\":[{\"kind\":\"rom\",\"at\":[0,0],\"rom\":\"zz\"}]"),
            "“rom”",
        ),
        (
            document("\"components\":[{\"kind\":\"subcircuit\",\"at\":[0,0]}]"),
            "exactly one of",
        ),
        (
            document("\"components\":[{\"kind\":\"analog.resistor\",\"at\":[0,0]}]"),
            "another execution kernel",
        ),
        (document("\"wires\":[[0,0,1]]"), "“wires”"),
        (document("\"wires\":[[0,0,1,\"2\"]]"), "“wires”"),
        (document("\"simulation\":{}"), "“simulation”"),
        (
            document("\"symbol\":{\"shape\":1}"),
            "Unknown property “shape”",
        ),
    ] {
        let error = Circuit::from_json(&text).expect_err(&text);
        assert!(error.contains(reason), "{text}\n→ {error}");
    }
}

#[test]
fn out_of_range_numbers_are_clamped_and_large_integers_keep_every_bit() {
    let circuit = Circuit::from_json(&document(
        r#""components":[
            {"kind":"and","at":[0,0],"bits":900,"inputs":1,"rotation":7},
            {"kind":"constant","at":[0,80],"bits":64,"initial":"0xfedcba9876543210"},
            {"kind":"constant","at":[0,160],"bits":64,"initial":18446744073709551615}],
           "wires":[[0,0,0,0],[0,0,20,0]]"#,
    ))
    .unwrap();
    assert_eq!(
        (
            circuit.nodes[0].bits,
            circuit.nodes[0].inputs,
            circuit.nodes[0].rotation
        ),
        (64, 2, 3)
    );
    assert_eq!(circuit.nodes[1].initial, 0xfedc_ba98_7654_3210);
    assert_eq!(circuit.nodes[2].initial, u64::MAX);
    assert_eq!(circuit.wires, [Wire(Point(0, 0), Point(20, 0))]);
    assert!(
        circuit
            .to_json()
            .contains("\"initial\": \"0xfedcba9876543210\"")
    );
}

#[test]
fn a_saved_document_has_one_component_per_line() {
    let text = Circuit::half_adder().to_json();
    assert!(text.starts_with(
        "{\n  \"format\": \"logicraft\",\n  \"version\": 3,\n  \"domain\": \"digital\",\n  \"components\": [\n    { \"kind\": \"input\", \"at\": [0, 0], \"label\": \"A\", \"initial\": 1 },\n"
    ), "{text}");
    assert!(
        text.ends_with("    [260, 140, 380, 140]\n  ]\n}\n"),
        "{text}"
    );
    let empty = Circuit::default().to_json();
    assert!(
        empty.ends_with("  \"components\": [],\n  \"wires\": []\n}\n"),
        "{empty}"
    );
    assert!(serde_json::from_str::<Value>(&text).is_ok());
}

#[test]
fn configurable_op_amp_native_round_trip_preserves_effective_settings() {
    use crate::analog::op_amp::{Effect, OpAmpSettings, Parameter, Preset};
    let kind = Kind::Analog(AnalogPart::ConfigurableOpAmp);
    assert_eq!(kind_id(kind), "analog.configurableOpAmp");
    let mut circuit = Circuit::analog_circuit();
    let mut node = Node::new(kind, Point(0, 0), "Amplifier");
    let mut settings = OpAmpSettings::from_preset(Preset::Generic);
    settings.set_value(Parameter::SourceLimit, 0.042).unwrap();
    settings.set_enabled(Effect::CurrentLimit, false);
    settings.set_enabled(Effect::CommonMode, true);
    settings
        .set_value(Parameter::HighCommonModeHeadroom, 3.25)
        .unwrap();
    settings.set_enabled(Effect::CommonMode, false);
    settings
        .set_value(Parameter::UnityGainBandwidth, 200_000.0)
        .unwrap();
    settings
        .set_value(Parameter::NegativeSlewRate, 0.75)
        .unwrap();
    settings.set_enabled(Effect::Bandwidth, true);
    node.analog.set_op_amp(settings);
    circuit.nodes.push(node);

    let loaded = reread(&circuit).nodes[0].analog.op_amp();
    assert_eq!(loaded, settings);
    assert_eq!(loaded.source_preset(), Some(Preset::Generic));
    assert_eq!(loaded.preset(), None);
    assert!(!loaded.enabled(Effect::CurrentLimit));
    assert!(!loaded.enabled(Effect::CommonMode));
    assert_eq!(loaded.value(Parameter::HighCommonModeHeadroom), 3.25);
    assert!(loaded.enabled(Effect::Bandwidth));
    assert!(!loaded.enabled(Effect::SlewRate));
    assert_eq!(loaded.value(Parameter::UnityGainBandwidth), 200_000.0);
    assert_eq!(loaded.value(Parameter::NegativeSlewRate), 0.75);

    // A future or retired preset reference keeps its effective settings.
    let mut document: Value = serde_json::from_str(&circuit.to_json()).unwrap();
    let model = document["components"][0]["opAmp"].as_object_mut().unwrap();
    model.insert("source".into(), 0xf012_3456u32.into());
    model.insert("revision".into(), 8.into());
    let retired = Circuit::from_json(&document.to_string()).unwrap();
    let retired = reread(&retired).nodes[0].analog.op_amp();
    assert_eq!(retired.source_preset(), None);
    assert_eq!(retired.value(Parameter::SourceLimit), 0.042);
    assert_eq!(retired.encoding().revision, 8);
    assert_eq!(retired.encoding().source, 0xf012_3456);

    let mut malformed = document.clone();
    malformed["components"][0]["opAmp"]["dynamics"][2] = 0.into();
    let error = Circuit::from_json(&malformed.to_string()).err().unwrap();
    assert!(error.contains("opAmp"), "{error}");

    document["components"][0]["opAmp"]["values"][3] = (-1).into();
    let error = Circuit::from_json(&document.to_string()).err().unwrap();
    assert!(error.contains("opAmp"), "{error}");
}

#[test]
fn configurable_semiconductors_round_trip_settings_and_reject_incompatible_payloads() {
    use crate::analog::semiconductor::{Effect, Family, Settings};
    let mut circuit = Circuit::analog_circuit();
    for (kind, family) in [
        (AnalogPart::ConfigurableDiode, Family::Diode),
        (AnalogPart::ConfigurableBjt, Family::Bjt),
        (AnalogPart::ConfigurableMosfet, Family::Mosfet),
    ] {
        let mut node = Node::new(Kind::Analog(kind), Point(0, 0), "");
        assert_eq!(node.semiconductor_settings(), Some(Settings::new(family)));
        let mut settings = Settings::new(family);
        settings.set_enabled(Effect::Capacitance, true);
        settings.set_negative(family != Family::Diode);
        settings = settings.with_library_preset(0xf012_3456, 8);
        assert!(node.set_semiconductor_settings(settings).is_ok());
        circuit.nodes.push(node);
    }
    assert!(
        circuit.nodes[0]
            .set_semiconductor_settings(Settings::new(Family::Bjt))
            .is_err()
    );
    assert_eq!(reread(&circuit).nodes, circuit.nodes);
    let mut document: serde_json::Value = serde_json::from_str(&circuit.to_json()).unwrap();
    document["components"][0]["semiconductor"]["version"] = 2.into();
    let error = Circuit::from_json(&document.to_string()).err().unwrap();
    assert!(error.contains("version"), "{error}");
    document["components"][0]["semiconductor"]["version"] = 1.into();
    document["components"][0]["semiconductor"]["values"] = serde_json::json!([1.0]);
    let error = Circuit::from_json(&document.to_string()).err().unwrap();
    assert!(error.contains("semiconductor"), "{error}");
}

#[test]
fn configurable_semiconductors_load_original_diode_and_bjt_payload_lengths() {
    use crate::analog::semiconductor::{Effect, Family, Parameter, Settings};
    let legacy_payloads = [
        (
            AnalogPart::ConfigurableDiode,
            Family::Diode,
            serde_json::json!([
                1.7143528192808883e-7,
                2.0,
                0.0,
                5.6,
                0.005,
                4e-12,
                0.7,
                0.5,
                4e-9,
                80.0
            ]),
            Parameter::TemperatureActivation,
        ),
        (
            AnalogPart::ConfigurableBjt,
            Family::Bjt,
            serde_json::json!([
                1e-13, 100.0, 1.0, 5e-5, 0.08, 8e-12, 4e-12, 4e-9, 1e-7, 80.0
            ]),
            Parameter::GainTempco,
        ),
    ];
    for (part, family, values, added) in legacy_payloads {
        let mut circuit = Circuit::analog_circuit();
        circuit
            .nodes
            .push(Node::new(Kind::Analog(part), Point(0, 0), ""));
        let mut document: Value = serde_json::from_str(&circuit.to_json()).unwrap();
        document["components"][0]["semiconductor"] = serde_json::json!({
            "version": 1, "source": 0, "revision": 1, "effects": 256,
            "custom": true, "negative": false, "values": values,
        });
        let loaded = Circuit::from_json(&document.to_string()).unwrap();
        let model = loaded.nodes[0].semiconductor_settings().unwrap();
        assert!(model.enabled(Effect::Temperature));
        assert_eq!(model.value(Parameter::JunctionTemperature), 80.0);
        assert_eq!(model.value(added), Settings::new(family).value(added));
        assert_eq!(
            reread(&loaded).nodes[0].semiconductor_settings(),
            Some(model)
        );
    }
}

#[test]
fn configurable_mosfet_legacy_payload_preserves_constant_gate_capacitance() {
    use crate::analog::semiconductor::Parameter;
    let mut circuit = Circuit::analog_circuit();
    circuit.nodes.push(Node::new(
        Kind::Analog(AnalogPart::ConfigurableMosfet),
        Point(0, 0),
        "",
    ));
    let mut document: Value = serde_json::from_str(&circuit.to_json()).unwrap();
    document["components"][0]["semiconductor"] = serde_json::json!({
        "version": 1, "source": 0, "revision": 1, "effects": 80,
        "custom": true, "negative": false,
        "values": [0.02, 1.5, 0.0, 0.0, 0.0, 2.5e-9, 1e-9, 4.5e-10, 1.0,
                   1.7143528192808883e-7, 2.0, 4e-9, 25.0, -0.002, 0.007],
    });
    let circuit = Circuit::from_json(&document.to_string()).unwrap();
    let model = circuit.nodes[0].semiconductor_settings().unwrap();
    assert_eq!(model.value(Parameter::GateSourceCapacitance), 2.5e-9);
    assert_eq!(model.value(Parameter::GateSourceOffCapacitance), 2.5e-9);
    assert_eq!(model.value(Parameter::BodyResistance), 0.0);
    assert_eq!(
        reread(&circuit).nodes[0].semiconductor_settings(),
        Some(model)
    );
}

/// An AND gate with input 0 inverted and wired at the version 1 position of
/// that pin, 20 left of the other input.
#[test]
fn an_unconnected_inverted_input_of_a_version_1_document_gets_no_wire() {
    let text = r#"{"format":"logicraft","version":1,"domain":"digital",
        "components":[{"kind":"and","at":[200,0],"invertedPins":3},
                      {"kind":"tunnel","at":[180,40],"label":"n"}]}"#;
    let circuit = Circuit::from_json(text).unwrap();
    // The tunnel sat on the old position of input 1; input 0 had nothing.
    assert_eq!(circuit.wires, [Wire(Point(180, 40), Point(200, 40))]);
}

/// A decoder whose select pin was wired from below at its version 4 position,
/// inside the body on the row of the last output.
#[test]
fn a_select_pin_inside_the_body_moves_to_the_edge_and_is_saved_as_the_current_version() {
    let text = r#"{"format":"logicraft","version":4,"domain":"digital",
        "components":[{"kind":"decoder","at":[0,0],"selectorBits":2},
                      {"kind":"input","at":[20,200],"label":"INDEX","bits":2}],
        "wires":[[20,200,20,60]]}"#;
    let circuit = Circuit::from_json(text).unwrap();
    // The wire is cut back to the pin's new position below the body.
    assert_eq!(circuit.wires, [Wire(Point(20, 200), Point(20, 80))]);
    let saved = circuit.to_json();
    assert!(saved.contains(&format!("\"version\": {VERSION}")), "{saved}");
    assert_eq!(Circuit::from_json(&saved).unwrap(), circuit);

    // A document without such a part keeps the version older builds read.
    let plain = Circuit {
        nodes: vec![Node::new(Kind::Input, Point(0, 0), "A")],
        ..Default::default()
    };
    assert!(plain.to_json().contains("\"version\": 3"));
}

#[test]
fn selector_migration_does_not_connect_a_legacy_wire_interior() {
    use logicraft_circuit::circuit::topology::{Connectivity, ExpandedCircuit, ROOT_SCOPE};

    let text = r#"{"format":"logicraft","version":4,"domain":"digital",
        "components":[{"kind":"decoder","at":[0,0],"selectorBits":2},
                      {"kind":"input","at":[-80,60],"label":"A","bits":2},
                      {"kind":"output","at":[100,60],"label":"Y","bits":2}],
        "wires":[[-80,60,100,60]]}"#;
    let circuit = Circuit::from_json(text).unwrap();
    let nets = Connectivity::new(&ExpandedCircuit::new(&circuit));
    assert_ne!(nets.points[&(ROOT_SCOPE, Point(20, 80))], nets.points[&(ROOT_SCOPE, Point(-80, 60))]);
}

#[test]
fn selector_migration_preserves_a_shared_legacy_contact() {
    use logicraft_circuit::circuit::topology::{Connectivity, ExpandedCircuit, ROOT_SCOPE};

    let text = r#"{"format":"logicraft","version":4,"domain":"digital",
        "components":[{"kind":"decoder","at":[0,0],"selectorBits":2},
                      {"kind":"decoder","at":[0,60],"selectorBits":2,"flipSelector":true},
                      {"kind":"input","at":[20,200],"label":"A","bits":2}],
        "wires":[[20,200,20,60]]}"#;
    let circuit = Circuit::from_json(text).unwrap();
    let nets = Connectivity::new(&ExpandedCircuit::new(&circuit));
    let source = nets.points[&(ROOT_SCOPE, Point(20, 200))];
    assert_eq!(nets.points[&(ROOT_SCOPE, Point(20, 80))], source);
    assert_eq!(nets.points[&(ROOT_SCOPE, Point(20, 40))], source);
}

#[test]
fn selector_free_documents_with_explicit_ports_stay_on_version_four() {
    let mut circuit = Circuit::default();
    circuit.symbol.explicit_ports = true;
    let saved = circuit.to_json();
    assert!(saved.contains("\"version\": 4"), "{saved}");
    assert_eq!(Circuit::from_json(&saved).unwrap(), circuit);
}
