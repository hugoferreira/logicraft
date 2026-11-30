//! Importer for CircuitJS1 text exports (**File → Export As Text**).
//!
//! Each element line is `type x1 y1 x2 y2 flags parameters…`. Coordinates use
//! a 16-unit grid and are scaled to the 20-unit grid. Terminal offsets and
//! parameter conventions follow CircuitJS1 revision 602b43a.
use super::Report;
use crate::analog::{MAX_GATE_INPUTS, MAX_SWITCH_THROWS, Part, Settings, logic::Family};
use crate::circuit::{Circuit, GRID, Kind, Node, Point, Wire};

const MAX_COORDINATE: i64 = 1_000_000;
const MAX_ELEMENTS: usize = 100_000;
/// Thermal voltage and emission coefficient of CircuitJS1's default diode.
const THERMAL_VOLTAGE: f64 = 0.025865;
const DEFAULT_FORWARD_DROP: f64 = 0.805904783;
/// Forward drop at 1 A of the LED model in older CircuitJS1 files.
const LEGACY_LED_DROP: f64 = 2.1024259;

pub fn parse(text: &str) -> Result<(Circuit, Report), String> {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim_start().starts_with('<') {
        return Err(
            "CircuitJS1 XML exports are not supported. Use File → Export As Text in CircuitJS1."
                .into(),
        );
    }
    let mut reader = Reader {
        circuit: Circuit::analog_circuit(),
        report: Report::default(),
        outputs: 0,
        facing: 0,
        coils: Vec::new(),
        contacts: Vec::new(),
    };
    let mut header = false;
    let mut tokens = Vec::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let Some(kind) = words.next() else {
            continue;
        };
        if kind == "$" {
            header = true;
            if let Some(step) = words.nth(1).and_then(|token| token.parse::<f64>().ok())
                && step.is_finite()
                && step > 0.0
            {
                let range = Settings::STEP_RANGE;
                let step_ns = (step * 1e9)
                    .round()
                    .clamp(f64::from(*range.start()), f64::from(*range.end()));
                reader.circuit.analog = Some(Settings {
                    step_ns: step_ns as u32,
                    ..Settings::default()
                });
            }
            continue;
        }
        // Scopes, hints, slider definitions, boxes and lines carry no
        // circuit content. Diode and transistor model definitions are
        // reported where an element uses them.
        if matches!(
            kind,
            "o" | "h" | "38" | "&" | "%" | "?" | "B" | "b" | "!" | "403" | "423" | "32" | "34"
        ) {
            continue;
        }
        // Rails and voltage sources are also written with numeric types.
        let kind = match kind {
            "82" => "R",
            "118" => "v",
            other => other,
        };
        if reader.circuit.nodes.len() + reader.circuit.wires.len() >= MAX_ELEMENTS {
            return Err("The circuit has too many elements.".into());
        }
        tokens.clear();
        tokens.extend(words);
        reader.element(kind, &tokens)?;
    }
    if !header {
        return Err("This file is not a CircuitJS1 text export.".into());
    }
    reader.join_relays();
    crate::analog::geometry::separate_legacy_leads(&mut reader.circuit);
    // CircuitJS1 files can rest a part or a wire end on the middle of a wire.
    reader.circuit.join_contacts();
    Ok((reader.circuit, reader.report))
}

struct Reader {
    circuit: Circuit,
    report: Report,
    outputs: usize,
    /// Rotation of a one-terminal symbol drawn from the current element's
    /// first point towards its second: 0 down, 1 right, 2 up, 3 left.
    facing: u8,
    /// Relay coils and contacts drawn apart, joined by label after parsing.
    coils: Vec<Coil>,
    contacts: Vec<Contact>,
}

struct Coil {
    label: String,
    ends: [Point; 2],
    inductance: f64,
    /// Coil resistance, pull-in and drop-out currents and switching time.
    extras: [f64; 4],
    mode: u8,
}

struct Contact {
    label: String,
    ends: [Point; 2],
    normally_closed: bool,
    resistance: f64,
}

/// A chip body of `columns` by `rows` cells placed by its first west pin.
/// Pins sit one pitch outside the body.
struct Chip {
    origin: Point,
    pitch: i32,
    columns: i32,
    rows: i32,
}

impl Chip {
    fn new(origin: Point, flags: i64, columns: i32, rows: i32) -> Self {
        Self {
            origin,
            // Flag 1 draws the small chip.
            pitch: if flags & 1 != 0 { GRID } else { 2 * GRID },
            columns,
            rows,
        }
    }

    fn west(&self, row: i32) -> Point {
        Point(self.origin.0, self.origin.1 + self.pitch * row)
    }

    fn east(&self, row: i32) -> Point {
        Point(
            self.origin.0 + self.pitch * (self.columns + 1),
            self.origin.1 + self.pitch * row,
        )
    }

    fn north(&self, column: i32) -> Point {
        Point(
            self.origin.0 + self.pitch * (column + 1),
            self.origin.1 - self.pitch,
        )
    }

    fn south(&self, column: i32) -> Point {
        Point(
            self.origin.0 + self.pitch * (column + 1),
            self.origin.1 + self.pitch * self.rows,
        )
    }
}

/// The numeric parameters that follow the coordinates and flags.
struct Parameters<'a>(&'a [&'a str]);

impl Parameters<'_> {
    fn number(&self, index: usize) -> Option<f64> {
        self.0
            .get(index)?
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
    }

    fn or(&self, index: usize, default: f64) -> f64 {
        // Adding zero turns a negative zero into a positive one.
        self.number(index).unwrap_or(default) + 0.0
    }
}

fn scale(value: i64) -> i32 {
    // 16-unit grid to 20-unit grid, rounding halves away from zero.
    let scaled = value * 5;
    ((scaled + scaled.signum() * 2) / 4) as i32
}

/// The unit vector from `a` to `b`, and its left-hand perpendicular in screen
/// coordinates. CircuitJS1 places side terminals along that perpendicular.
fn frame(a: Point, b: Point) -> (f64, f64) {
    let (dx, dy) = (f64::from(b.0 - a.0), f64::from(b.1 - a.1));
    let length = dx.hypot(dy);
    if length == 0.0 {
        (1.0, 0.0)
    } else {
        (dx / length, dy / length)
    }
}

fn beside(a: Point, b: Point, base: Point, offset: i32) -> Point {
    let (ux, uy) = frame(a, b);
    Point(
        base.0 + (uy * f64::from(offset)).round() as i32,
        base.1 - (ux * f64::from(offset)).round() as i32,
    )
}

/// Saturation current of a diode with the default emission coefficient and
/// the given forward drop at 1 A. `exp_m1` (not `exp() - 1.0`): the two
/// differ by 1 ULP on some libms, which broke the exact-float import test
/// on Linux/Windows while macOS passed.
fn leakage(forward_drop: f64) -> f64 {
    1.0 / (forward_drop / (2.0 * THERMAL_VOLTAGE)).exp_m1()
}

/// The second terminal and the gate of an SCR or triac, in CircuitJS1
/// units. The element is forced onto one axis. The gate sits 32 units
/// beside it, a whole number of grid steps back from the second terminal.
fn thyristor_posts(raw: [i64; 4], exact_length: bool, snap: bool) -> Option<[[i64; 2]; 2]> {
    let [x1, y1, x2, y2] = raw;
    let (dx, dy) = (x2 - x1, y2 - y1);
    let horizontal = dx.abs() > dy.abs();
    let side = if horizontal {
        -dx.signum() * dy.signum()
    } else {
        dy.signum() * dx.signum()
    };
    let side = if side == 0 { 1.0 } else { side as f64 };
    let (end, unit) = if horizontal {
        ([x2, y1], [dx.signum() as f64, 0.0])
    } else {
        ([x1, y2], [0.0, dy.signum() as f64])
    };
    let axis = dx.abs().max(dy.abs()) as f64;
    let length = if exact_length {
        axis
    } else {
        (dx as f64).hypot(dy as f64)
    };
    let lead = (length - 16.0) / 2.0;
    let reach = 16.0 + lead % 16.0;
    if axis == 0.0 || lead < reach {
        return None;
    }
    let back = axis * (lead - reach) / length;
    let gate = [
        end[0] as f64 - unit[0] * back + 32.0 * side * unit[1],
        end[1] as f64 - unit[1] * back - 32.0 * side * unit[0],
    ]
    .map(|value| {
        let value = (value + 0.48).floor() as i64;
        if snap { (value + 7) & !15 } else { value }
    });
    Some([end, gate])
}

fn element_name(kind: &str) -> String {
    let name = match kind {
        "I" => "inverter",
        "L" => "logic input",
        "M" => "logic output",
        "T" => "transformer",
        "A" => "antenna",
        "j" => "JFET",
        "m" => "memristor",
        "n" => "noise source",
        "b" | "B" => "box",
        "150" => "AND gate",
        "151" => "NAND gate",
        "152" => "OR gate",
        "153" => "NOR gate",
        "154" => "XOR gate",
        "155" => "D flip-flop",
        "156" => "JK flip-flop",
        "159" => "analog switch",
        "160" => "analog SPDT switch",
        "165" => "555 timer",
        "171" => "transmission line",
        "164" => "counter",
        "419" => "numeric display",
        "157" => "seven-segment display",
        "405" => "LED array",
        "425" => "relay coil",
        "426" => "relay contact",
        "212" => "voltage-controlled voltage source",
        "213" => "voltage-controlled current source",
        "163" => "ring counter",
        "168" => "register",
        "193" => "T flip-flop",
        "184" => "multiplexer",
        "185" => "demultiplexer",
        "167" => "analog-to-digital converter",
        "166" => "digital-to-analog converter",
        "177" => "SCR",
        "206" => "triac",
        "417" => "unijunction transistor",
        "158" => "voltage-controlled oscillator",
        "161" => "phase comparator",
        "208" => "custom logic chip",
        "427" => "three-phase motor",
        "428" => "motor protection switch",
        "178" => "relay",
        "211" => "audio output",
        "179" => "current conveyor",
        "402" => "transconductance amplifier",
        "181" => "lamp",
        "187" => "spark gap",
        "207" => "labeled node",
        "209" => "polarized capacitor",
        other => return format!("CircuitJS1 element type {other}"),
    };
    format!("CircuitJS1 {name}")
}

impl Reader {
    /// The label a switch stores after its position and momentary tokens
    /// when flag 4 is set.
    fn switch_label(flags: i64, rest: &[&str]) -> String {
        if flags & 4 == 0 {
            return String::new();
        }
        rest.get(2)
            .map(|label| label.replace("\\s", " "))
            .unwrap_or_default()
    }

    /// CircuitJS1 gates switch between ground and the high voltage with no
    /// output resistance or delay beyond one time step.
    fn ideal_gate(node: &mut Node, part: Part, high: f64, start_high: bool) {
        node.analog.set_extra(part, 0, Family::Ideal.field());
        node.analog.set_extra(part, 1, high);
        node.analog.set_extra(part, 2, f64::from(start_high));
    }

    /// Adds a part whose pin count depends on options set by `configure`.
    fn configured(
        &mut self,
        part: Part,
        pins: &[Point],
        configure: impl FnOnce(&mut Node),
    ) -> &mut Node {
        let mut node = Node::new(Kind::Analog(part), pins[0], "");
        configure(&mut node);
        let relative: Vec<Point> = pins.iter().map(|pin| *pin - pins[0]).collect();
        node.analog.set_geometry(part, &relative);
        self.circuit.nodes.push(node);
        self.circuit.nodes.last_mut().unwrap()
    }

    /// Builds one relay from each coil and the contacts that share its label.
    fn join_relays(&mut self) {
        let mut contacts = std::mem::take(&mut self.contacts);
        for coil in std::mem::take(&mut self.coils) {
            let (mine, rest): (Vec<_>, Vec<_>) = contacts
                .into_iter()
                .partition(|contact| contact.label == coil.label);
            contacts = rest;
            let poles = mine.len().clamp(1, 4);
            if mine.len() > poles {
                self.report.unsupported(&format!(
                    "CircuitJS1 relay {} contacts beyond the fourth",
                    coil.label
                ));
            }
            let [a, b] = coil.ends;
            let mut pins = vec![a, b];
            if mine.is_empty() {
                // An unused contact set sits beside the coil.
                let middle = Point((a.0 + b.0) / 2, (a.1 + b.1) / 2);
                pins.extend([3, 4, 5].map(|offset| beside(a, b, middle, offset * GRID)));
            }
            for contact in mine.iter().take(poles) {
                // A contact joins its two points when closed. The unused
                // throw sits beside the second point.
                let [common, throw] = contact.ends;
                let spare = beside(common, throw, throw, GRID);
                pins.push(common);
                pins.extend(if contact.normally_closed {
                    [throw, spare]
                } else {
                    [spare, throw]
                });
            }
            let resistance = mine.first().map_or(0.05, |contact| contact.resistance);
            let node = self.configured(Part::Relay, &pins, |node| {
                node.analog.set_relay(poles as u8, coil.mode);
            });
            node.analog.set_value(Part::Relay, coil.inductance);
            for (index, value) in coil.extras.into_iter().chain([resistance]).enumerate() {
                node.analog.set_extra(Part::Relay, index, value);
            }
            node.label = coil.label;
        }
        for contact in contacts {
            self.report.unsupported(&format!(
                "CircuitJS1 relay contact {} without a coil",
                contact.label
            ));
        }
    }

    fn part(&mut self, part: Part, pins: &[Point]) -> &mut Node {
        let mut node = Node::new(Kind::Analog(part), pins[0], "");
        if pins.len() > 1 {
            let relative: Vec<Point> = pins.iter().map(|pin| *pin - pins[0]).collect();
            node.analog.set_geometry(part, &relative);
        } else {
            node.rotation = self.facing;
        }
        self.circuit.nodes.push(node);
        self.circuit.nodes.last_mut().unwrap()
    }

    fn element(&mut self, kind: &str, tokens: &[&str]) -> Result<(), String> {
        const SUPPORTED: &[&str] = &[
            "w", "g", "r", "c", "l", "v", "R", "172", "170", "s", "S", "d", "z", "162", "t", "f",
            "i", "a", "174", "O", "p", "x", "L", "M", "I", "150", "151", "152", "153", "154", "n",
            "m", "187", "181", "175", "j", "159", "155", "156", "165", "T", "171", "178", "179",
            "402", "211", "160", "182", "183", "176", "A", "370", "164", "400", "173", "169",
            "430", "203", "418", "207", "425", "426", "163", "168", "193", "184", "185", "167",
            "166", "419", "157", "405", "177", "206", "158", "417",
        ];
        if !SUPPORTED.contains(&kind) {
            self.report.unsupported(&element_name(kind));
            return Ok(());
        }
        let mut coordinates = [0i32; 4];
        for (slot, token) in coordinates.iter_mut().zip(tokens) {
            let value = token
                .parse::<i64>()
                .ok()
                .filter(|value| (-MAX_COORDINATE..=MAX_COORDINATE).contains(value))
                .ok_or_else(|| format!("Invalid coordinates on a “{kind}” element."))?;
            *slot = scale(value);
        }
        if tokens.len() < 5 {
            return Err(format!("A “{kind}” element is incomplete."));
        }
        let flags = tokens[4]
            .parse::<i64>()
            .map_err(|_| format!("Invalid flags on a “{kind}” element."))?;
        let a = Point(coordinates[0], coordinates[1]);
        let b = Point(coordinates[2], coordinates[3]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        self.facing = match (dx.abs() > dy.abs(), dx > 0, dy >= 0) {
            (true, true, _) => 1,
            (true, false, _) => 3,
            (false, _, true) => 0,
            (false, _, false) => 2,
        };
        let rest = &tokens[5..];
        let p = Parameters(rest);
        let side = GRID;
        // CircuitJS1 mirrors side terminals for leftward and upward elements.
        let direction = if dy == 0 { dx.signum() } else { dy.signum() };
        match kind {
            "w" => {
                if a != b {
                    self.circuit.wires.push(Wire(a, b));
                }
            }
            "g" => {
                self.part(Part::Ground, &[a]);
            }
            "r" => {
                let node = self.part(Part::Resistor, &[a, b]);
                node.analog.set_value(Part::Resistor, p.or(0, 1000.0));
            }
            "c" => {
                let node = self.part(Part::Capacitor, &[a, b]);
                node.analog.set_value(Part::Capacitor, p.or(0, 1e-5) * 1e6);
                node.analog.set_extra(Part::Capacitor, 0, p.or(1, 0.0));
                // Flag 4 adds a series resistance after the initial voltage.
                if flags & 4 != 0 {
                    node.analog.set_series_resistance(p.or(3, 0.0));
                }
            }
            "l" => {
                let node = self.part(Part::Inductor, &[a, b]);
                node.analog.set_value(Part::Inductor, p.or(0, 1.0));
                // CircuitJS1 inductors are ideal.
                node.analog.set_series_resistance(0.0);
                node.analog.set_extra(Part::Inductor, 0, p.or(1, 0.0));
                if p.or(3, 0.0) != 0.0 {
                    self.report
                        .note("An inductor's saturation current was omitted.");
                }
            }
            "v" | "R" | "n" => {
                let rail = kind != "v";
                // The legacy noise element is a rail with a fixed waveform.
                let waveform = if kind == "n" { 6 } else { p.or(0, 0.0) as i64 };
                let part = match (waveform, rail) {
                    (0, false) => Part::DcVoltage,
                    (1, false) => Part::AcVoltage,
                    (2, false) => Part::SquareVoltage,
                    (3, false) => Part::TriangleVoltage,
                    (4, false) => Part::SawVoltage,
                    (5, false) => Part::PulseVoltage,
                    (0, true) => Part::DcRail,
                    (1, true) => Part::AcRail,
                    (2, true) => Part::SquareRail,
                    (3, true) if a != b => Part::TriangleVoltage,
                    (4, true) if a != b => Part::SawVoltage,
                    (6, true) => Part::Noise,
                    (waveform, _) => {
                        self.report.unsupported(&format!(
                            "CircuitJS1 {} with waveform {waveform}",
                            if rail { "rail" } else { "voltage source" }
                        ));
                        return Ok(());
                    }
                };
                // Triangle and sawtooth rails become a source between the
                // rail's terminal and a ground at its far end. A two-terminal
                // source lists its negative terminal first.
                let node = if rail && part.terminals() == 2 {
                    self.part(Part::Ground, &[b]);
                    self.part(part, &[a, b])
                } else if rail {
                    self.part(part, &[a])
                } else {
                    self.part(part, &[b, a])
                };
                let (amplitude, bias) = (p.or(2, 5.0), p.or(3, 0.0));
                if matches!(part, Part::DcVoltage | Part::DcRail) {
                    node.analog.set_value(part, amplitude + bias);
                } else {
                    node.analog.set_value(part, amplitude);
                    node.analog.set_frequency(p.or(1, 40.0));
                    node.analog.set_extra(part, 0, bias);
                    // Flag 2 is the legacy cosine phase.
                    let phase = if flags & 2 != 0 {
                        90.0
                    } else {
                        p.or(4, 0.0).to_degrees() % 360.0
                    };
                    node.analog.set_extra(part, 1, phase);
                    // A pulse keeps its legacy duty unless flag 4 stores one.
                    if matches!(part, Part::SquareVoltage | Part::SquareRail)
                        || part == Part::PulseVoltage && flags & 4 != 0
                    {
                        node.analog.set_extra(part, 2, p.or(5, 0.5) * 100.0);
                    }
                }
            }
            "172" => {
                // The slider stores whole percent steps between the limits.
                let (value, high, low) = (p.or(1, 5.0), p.or(2, 5.0), p.or(3, 0.0));
                let span = high - low;
                let value = if span > 0.0 {
                    low + ((value - low) * 100.0 / span).trunc() * span / 100.0
                } else {
                    value
                };
                let node = self.part(Part::VariableRail, &[a]);
                node.analog.set_value(Part::VariableRail, value);
            }
            "170" => {
                let node = self.part(Part::Sweep, &[a]);
                node.analog.set_value(Part::Sweep, p.or(2, 5.0));
                for (index, value) in [
                    p.or(0, 20.0),
                    p.or(1, 4000.0),
                    p.or(3, 0.1),
                    f64::from(flags & 1 != 0),
                    f64::from(flags & 2 != 0),
                ]
                .into_iter()
                .enumerate()
                {
                    node.analog.set_extra(Part::Sweep, index, value);
                }
            }
            "s" => {
                // Position 1 is open. Older exports write it as `true`.
                let open = match rest.first() {
                    Some(&"true") => true,
                    Some(&"false") => false,
                    Some(token) => token.parse::<i64>().is_ok_and(|position| position != 0),
                    None => false,
                };
                let label = Self::switch_label(flags, rest);
                let node = if rest.get(1) == Some(&"true") {
                    self.part(Part::PushSwitch, &[a, b])
                } else {
                    let node = self.part(Part::Switch, &[a, b]);
                    node.initial = u64::from(!open);
                    node
                };
                node.label = label;
            }
            "S" => {
                // A label, present with flag 4, precedes the link and the
                // throw count. A missing or unreadable count means two.
                let throws = rest
                    .get(3 + usize::from(flags & 4 != 0))
                    .and_then(|token| token.parse::<usize>().ok())
                    .unwrap_or(2);
                if !(2..=usize::from(MAX_SWITCH_THROWS)).contains(&throws) {
                    self.report
                        .unsupported(&format!("CircuitJS1 switch with {throws} throws"));
                    return Ok(());
                }
                let position = match rest.first() {
                    Some(&"true") => 1,
                    Some(token) => token.parse::<u64>().unwrap_or(0),
                    None => 0,
                };
                // Throws fan out beside the second point, one grid interval
                // apart. A two-throw switch has no centre contact.
                let middle = (throws as i32 - 1) / 2;
                let mut pins = vec![a];
                for throw in 0..throws as i32 {
                    let offset = if throws == 2 && throw == 0 {
                        side
                    } else {
                        -side * (throw - middle)
                    };
                    pins.push(beside(a, b, b, offset));
                }
                let mut node = Node::new(Kind::Analog(Part::Spdt), a, "");
                node.analog.set_throw_count(throws as u8);
                let relative: Vec<Point> = pins.iter().map(|pin| *pin - a).collect();
                node.analog.set_geometry(Part::Spdt, &relative);
                // Flag 1 gives a two-throw switch a disconnected third position.
                let positions = if flags & 1 != 0 && throws == 2 {
                    3
                } else {
                    throws
                };
                node.initial = position.min(positions as u64 - 1);
                node.label = Self::switch_label(flags, rest);
                self.circuit.nodes.push(node);
            }
            "i" => {
                // Current flows from the first point to the second.
                let node = self.part(Part::Current, &[a, b]);
                node.analog.set_value(Part::Current, p.or(0, 0.01) * 1e3);
            }
            "d" | "z" => {
                let part = if kind == "z" {
                    Part::Zener
                } else {
                    Part::Diode
                };
                let node = self.part(part, &[a, b]);
                // Flag 2 selects a named model, which has no counterpart here.
                // Flag 1 stores a forward drop before the Zener voltage.
                let named = flags & 2 != 0;
                let custom_drop = flags & 1 != 0;
                if !named {
                    if custom_drop {
                        node.analog
                            .set_extra(part, 0, leakage(p.or(0, DEFAULT_FORWARD_DROP)));
                    }
                    if part == Part::Zener {
                        node.analog
                            .set_value(part, p.or(usize::from(custom_drop), 5.6));
                    }
                } else if rest
                    .first()
                    .is_some_and(|model| !model.starts_with("default"))
                {
                    let model = rest[0].to_owned();
                    self.report.note(format!(
                        "Diode model {model} was replaced by the default diode."
                    ));
                }
            }
            "162" => {
                // The current default LED model is Logicraft's own default.
                // Older files use an ideality of 2 with no series resistance,
                // at a 2.1024259 V drop or the one stored with flag 1.
                let legacy = match (flags & 2 != 0, rest.first()) {
                    (true, Some(&"default-led")) => None,
                    (true, Some(&"old-default-led")) | (true, None) => Some(LEGACY_LED_DROP),
                    (true, Some(model)) => {
                        let model = (*model).to_owned();
                        self.report.note(format!(
                            "LED model {model} was replaced by the default LED."
                        ));
                        None
                    }
                    (false, _) if flags & 1 != 0 => Some(p.or(0, LEGACY_LED_DROP)),
                    (false, _) => Some(LEGACY_LED_DROP),
                };
                let node = self.part(Part::Led, &[a, b]);
                if let Some(drop) = legacy {
                    node.analog.set_extra(Part::Led, 0, leakage(drop));
                    node.analog.set_extra(Part::Led, 1, 2.0);
                    node.analog.set_series_resistance(0.0);
                }
            }
            "t" => {
                let pnp = p.or(0, 1.0) < 0.0;
                let part = if pnp { Part::Pnp } else { Part::Npn };
                let flip = (flags & 1 != 0) != pnp;
                let offset = if flip { -side } else { side } * direction;
                let pins = [a, beside(a, b, b, offset), beside(a, b, b, -offset)];
                if let Some(model) = rest.get(4).filter(|model| **model != "default") {
                    let model = (*model).to_owned();
                    self.report.note(format!(
                        "Transistor model {model} was replaced by the default transistor."
                    ));
                }
                let node = self.part(part, &pins);
                node.analog.set_value(part, p.or(3, 100.0));
            }
            "f" => {
                let p_channel = flags & 1 != 0;
                let part = if p_channel { Part::Pmos } else { Part::Nmos };
                let flip = (flags & 8 != 0) != p_channel;
                let offset = if flip { -side } else { side } * direction;
                let mut pins = vec![a, beside(a, b, b, offset), beside(a, b, b, -offset)];
                // Flag 64 adds a body terminal at the second point.
                let body = flags & 64 != 0;
                if body {
                    pins.push(b);
                }
                let node = self.configured(part, &pins, |node| {
                    node.analog.set_structure(part, 0, u8::from(body));
                });
                node.analog.set_value(part, p.or(1, 0.02));
                node.analog.set_extra(part, 0, p.or(0, 1.5));
                node.analog.set_extra(part, 2, f64::from(flags & 32 != 0));
            }
            "a" => {
                // Flag 2 draws the small symbol with inputs 8 units apart.
                let offset = if flags & 2 != 0 { side / 2 } else { side };
                let offset = if flags & 1 != 0 { -offset } else { offset } * direction;
                let pins = [beside(a, b, a, offset), beside(a, b, a, -offset), b];
                let node = self.part(Part::OpAmp, &pins);
                let gain = if flags & 4 != 0 { 1000.0 } else { 100_000.0 };
                node.analog.set_value(Part::OpAmp, p.or(5, gain));
                node.analog.set_extra(Part::OpAmp, 0, p.or(0, 15.0));
                node.analog.set_extra(Part::OpAmp, 1, p.or(1, -15.0));
            }
            "174" => {
                // The body is forced onto one axis. The wiper sits beside its
                // centre, on the side the second point was dragged to.
                // Flag 2 swaps the axis, and flag 4 moves a centred wiper
                // to the other side.
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let horizontal = (dx.abs() > dy.abs()) != (flags & 2 != 0);
                let (end, offset) = if horizontal && dx != 0 {
                    (Point(b.0, a.1), if dx < 0 { dy } else { -dy })
                } else if !horizontal && dy != 0 {
                    (Point(a.0, b.1), if dy > 0 { dx } else { -dx })
                } else {
                    (b, 0)
                };
                let offset = match offset {
                    0 if flags & 4 != 0 => -GRID / 2,
                    0 => GRID / 2,
                    offset => offset,
                };
                let centre = Point((a.0 + end.0) / 2, (a.1 + end.1) / 2);
                let pins = [a, end, beside(a, end, centre, offset)];
                let node = self.part(Part::Potentiometer, &pins);
                node.analog.set_value(Part::Potentiometer, p.or(0, 1000.0));
                node.analog
                    .set_extra(Part::Potentiometer, 0, (p.or(1, 0.5) * 100.0).round());
            }
            "O" => {
                self.outputs += 1;
                let label = format!("V{}", self.outputs);
                self.part(Part::Probe, &[a]).label = label;
            }
            "p" => {
                // The meter type and scale are display settings.
                let node = self.part(Part::DifferentialProbe, &[a, b]);
                node.analog.set_value(Part::DifferentialProbe, p.or(2, 0.0));
            }
            "370" => {
                self.part(Part::Ammeter, &[a, b]);
            }
            "A" => {
                self.part(Part::Antenna, &[a]);
            }
            "182" | "183" => {
                let part = if kind == "182" {
                    Part::Schmitt
                } else {
                    Part::InvertingSchmitt
                };
                let node = self.part(part, &[a, b]);
                node.analog.set_value(part, p.or(0, 0.5));
                for (index, value) in [p.or(1, 1.66), p.or(2, 3.33), p.or(3, 5.0), p.or(4, 0.0)]
                    .into_iter()
                    .enumerate()
                {
                    node.analog.set_extra(part, index, value);
                }
            }
            "176" => {
                // A diode's model name or forward drop precedes the stored
                // capacitor voltage and the zero-bias capacitance.
                let named = flags & 2 != 0;
                let custom_drop = flags & 1 != 0 && !named;
                let skip = usize::from(named || custom_drop);
                if named
                    && let Some(model) = rest.first().filter(|model| !model.starts_with("default"))
                {
                    let model = (*model).to_owned();
                    self.report.note(format!(
                        "Diode model {model} was replaced by the default diode."
                    ));
                }
                let node = self.part(Part::Varactor, &[a, b]);
                node.analog
                    .set_value(Part::Varactor, p.or(skip + 1, 4e-12) * 1e12);
                if custom_drop {
                    node.analog.set_extra(
                        Part::Varactor,
                        0,
                        leakage(p.or(0, DEFAULT_FORWARD_DROP)),
                    );
                }
            }
            "160" => {
                // The throws sit beside the second point and the control
                // beside the midpoint, on the first throw's side. An odd
                // number of the flip flags 4, 8 and 16 mirrors them.
                let flipped = (flags & 28).count_ones() % 2 == 1;
                let offset = if flipped { -side } else { side };
                let middle = Point((a.0 + b.0) / 2, (a.1 + b.1) / 2);
                let pins = [
                    a,
                    beside(a, b, b, offset),
                    beside(a, b, b, -offset),
                    beside(a, b, middle, offset),
                ];
                let part = Part::AnalogSwitchSpdt;
                let node = self.part(part, &pins);
                node.analog.set_value(part, p.or(0, 20.0));
                for (index, value) in [
                    p.or(1, 1e10),
                    p.or(2, 2.5),
                    f64::from(flags & 1 != 0),
                    f64::from(flags & 2 != 0),
                ]
                .into_iter()
                .enumerate()
                {
                    node.analog.set_extra(part, index, value);
                }
            }
            "m" => {
                if p.or(2, 0.0) != 0.0 {
                    self.report
                        .note("A memristor's starting doped width was reset to zero.");
                }
                let node = self.part(Part::Memristor, &[a, b]);
                node.analog.set_value(Part::Memristor, p.or(0, 100.0));
                for (index, value) in [p.or(1, 16000.0), p.or(3, 1e-8) * 1e9, p.or(4, 1e-10) * 1e12]
                    .into_iter()
                    .enumerate()
                {
                    node.analog.set_extra(Part::Memristor, index, value);
                }
            }
            "187" => {
                let node = self.part(Part::SparkGap, &[a, b]);
                node.analog.set_value(Part::SparkGap, p.or(2, 1000.0));
                for (index, value) in [p.or(0, 1000.0), p.or(1, 1e9), p.or(3, 0.001)]
                    .into_iter()
                    .enumerate()
                {
                    node.analog.set_extra(Part::SparkGap, index, value);
                }
            }
            "181" => {
                // The filament temperature comes first and restarts cold.
                let node = self.part(Part::Lamp, &[a, b]);
                node.analog.set_value(Part::Lamp, p.or(1, 100.0));
                for (index, value) in [p.or(2, 120.0), p.or(3, 0.4), p.or(4, 0.4)]
                    .into_iter()
                    .enumerate()
                {
                    node.analog.set_extra(Part::Lamp, index, value);
                }
            }
            "175" => {
                self.part(Part::TunnelDiode, &[a, b]);
            }
            "j" => {
                // The source sits on the left of gate → channel travel for a
                // rightward or downward element. Flag 8 swaps the two.
                let part = if flags & 1 != 0 {
                    Part::Pjfet
                } else {
                    Part::Njfet
                };
                let swap = if flags & 8 != 0 { -1 } else { 1 };
                let offset = side * direction * swap;
                let pins = [a, beside(a, b, b, offset), beside(a, b, b, -offset)];
                let node = self.part(part, &pins);
                node.analog.set_value(part, p.or(1, 0.00125));
                node.analog.set_extra(part, 0, p.or(0, -4.0));
            }
            "159" => {
                // The control terminal sits beside the midpoint. An odd
                // number of the flip flags 4, 8 and 16 moves it across.
                let flipped = (flags & 28).count_ones() % 2 == 1;
                let offset = if flipped { side } else { -side };
                let middle = Point((a.0 + b.0) / 2, (a.1 + b.1) / 2);
                let pins = [a, b, beside(a, b, middle, offset)];
                let node = self.part(Part::AnalogSwitch, &pins);
                node.analog.set_value(Part::AnalogSwitch, p.or(0, 20.0));
                for (index, value) in [
                    p.or(1, 1e10),
                    p.or(2, 2.5),
                    f64::from(flags & 1 != 0),
                    f64::from(flags & 2 != 0),
                ]
                .into_iter()
                .enumerate()
                {
                    node.analog.set_extra(Part::AnalogSwitch, index, value);
                }
            }
            "211" => {
                // The recording length and sample rate have no counterpart:
                // a speaker plays the node voltage while the circuit runs.
                self.part(Part::Speaker, &[a]);
            }
            "L" => {
                // Flag 1 adds a third level halfway between low and high.
                let three = flags & 1 != 0;
                let position = rest.first().and_then(|token| token.parse::<u64>().ok());
                let node = self.part(Part::LogicInput, &[a]);
                node.analog.set_value(Part::LogicInput, p.or(2, 5.0));
                node.analog.set_extra(Part::LogicInput, 0, p.or(3, 0.0));
                node.analog.set_extra(Part::LogicInput, 1, f64::from(three));
                node.initial = position.unwrap_or(0).min(if three { 2 } else { 1 });
            }
            "M" => {
                // A logic output reads its node without loading it. Flag 4
                // adds a 1 MΩ pull-down.
                if flags & 4 != 0 {
                    self.report
                        .note("A logic output's 1 MΩ pull-down was omitted.".to_owned());
                }
                self.outputs += 1;
                let label = format!("V{}", self.outputs);
                self.part(Part::Probe, &[a]).label = label;
            }
            "I" => {
                let high = p.or(1, 5.0);
                let node = self.part(Part::NotGate, &[a, b]);
                Self::ideal_gate(node, Part::NotGate, high, false);
            }
            "150" | "151" | "152" | "153" | "154" => {
                let inputs = p.or(0, 2.0) as i64;
                // Flag 4 inverts every input, which De Morgan's laws turn
                // into another gate. Flag 8 only changes the drawn shape.
                let part = match (kind, flags & 4 != 0) {
                    ("150", false) | ("153", true) => Part::AndGate,
                    ("151", false) | ("152", true) => Part::NandGate,
                    ("152", false) | ("151", true) => Part::OrGate,
                    ("153", false) | ("150", true) => Part::NorGate,
                    (_, inverted) if !inverted || inputs % 2 == 0 => Part::XorGate,
                    _ => {
                        self.report.unsupported(
                            "CircuitJS1 XOR gate with an odd number of inverted inputs",
                        );
                        return Ok(());
                    }
                };
                if !(2..=i64::from(MAX_GATE_INPUTS)).contains(&inputs) {
                    self.report
                        .unsupported(&format!("{} with {inputs} inputs", element_name(kind)));
                    return Ok(());
                }
                // Inputs sit beside the first point, 16 units apart, or 8
                // with flag 1. An even count skips the centre row.
                let pitch = if flags & 1 != 0 { side / 2 } else { side };
                let mut pins = Vec::with_capacity(inputs as usize + 1);
                for index in 0..inputs {
                    let mut row = index - inputs / 2;
                    if inputs % 2 == 0 && row >= 0 {
                        row += 1;
                    }
                    pins.push(beside(a, b, a, row as i32 * pitch));
                }
                pins.push(b);
                let high = p.or(2, 5.0);
                let start_high = p.or(1, 0.0) > high * 0.5;
                let mut node = Node::new(Kind::Analog(part), pins[0], "");
                node.analog.set_gate_inputs(inputs as u8);
                let relative: Vec<Point> = pins.iter().map(|pin| *pin - pins[0]).collect();
                node.analog.set_geometry(part, &relative);
                Self::ideal_gate(&mut node, part, high, start_high);
                // Flag 2 gives every input a Schmitt threshold pair.
                node.analog.set_extra(part, 3, f64::from(flags & 2 != 0));
                self.circuit.nodes.push(node);
            }
            "T" => {
                // The windings run along the element, a width apart. Flag 8
                // turns the element vertical, flag 16 moves the second
                // side across, and flag 4 reverses the second winding.
                let vertical = flags & 8 != 0;
                let flip = if flags & 16 != 0 { -1 } else { 1 };
                let (far, across) = if vertical {
                    (Point(a.0, b.1), Point(dx.abs().max(2 * GRID) * flip, 0))
                } else {
                    let turn = if dy == 0 {
                        1
                    } else {
                        dy.signum() * dx.signum()
                    };
                    (
                        Point(b.0, a.1),
                        Point(0, dy.abs().max(2 * GRID) * turn * flip),
                    )
                };
                if far == a {
                    self.report
                        .unsupported("CircuitJS1 transformer with no length");
                    return Ok(());
                }
                // The first winding joins the first point to the point across
                // from it. The second winding does the same at the far end.
                let mut secondary = [far, far + across];
                if flags & 4 != 0 {
                    secondary.reverse();
                }
                let pins = [a, a + across, secondary[0], secondary[1]];
                let node = self.part(Part::Transformer, &pins);
                node.analog.set_value(Part::Transformer, p.or(0, 4.0));
                for (index, value) in [(0, p.or(1, 1.0)), (1, p.or(4, 0.999)), (3, p.or(5, 0.0))] {
                    node.analog.set_extra(Part::Transformer, index, value);
                }
            }
            "171" => {
                // The return conductor runs a width below a horizontal line
                // and to the right of a vertical one.
                let width = scale(p.or(2, 32.0) as i64);
                let across = if dy == 0 {
                    Point(0, width)
                } else {
                    Point(width, 0)
                };
                if a == b || width == 0 || dx != 0 && dy != 0 {
                    self.report
                        .unsupported("CircuitJS1 transmission line with no length or width");
                    return Ok(());
                }
                let node = self.part(Part::TransmissionLine, &[a, a + across, b, b + across]);
                node.analog.set_value(Part::TransmissionLine, p.or(1, 75.0));
                node.analog
                    .set_extra(Part::TransmissionLine, 0, p.or(0, 5e-3) * 1e6);
            }
            "178" => {
                let poles = p.or(0, 1.0) as i64;
                if !(1..=4).contains(&poles) {
                    self.report
                        .unsupported(&format!("CircuitJS1 relay with {poles} poles"));
                    return Ok(());
                }
                // The throws sit beside the second point and the coil on the
                // other side of the contacts. Flag 8 mirrors the part.
                let mirror = if flags & 8 != 0 { -1 } else { 1 };
                let step = -side * direction * mirror;
                // Flag 1 puts both coil terminals at the second point, flag 4
                // one at each end, and neither both at the first point.
                let coil = if flags & 1 != 0 {
                    [beside(a, b, b, 2 * step), beside(a, b, b, 3 * step)]
                } else if flags & 4 != 0 {
                    [beside(a, b, a, 2 * step), beside(a, b, b, 2 * step)]
                } else {
                    [beside(a, b, a, 2 * step), beside(a, b, a, 3 * step)]
                };
                // Each further pole sits three steps beside the previous one.
                let mut pins = coil.to_vec();
                for pole in 0..poles as i32 {
                    let shift = -3 * step * pole;
                    pins.extend([
                        beside(a, b, a, shift),
                        beside(a, b, b, shift - step),
                        beside(a, b, b, shift + step),
                    ]);
                }
                let pull_in = p.or(5, 0.02);
                let node = self.configured(Part::Relay, &pins, |node| {
                    node.analog.set_relay(poles as u8, 0);
                });
                node.analog.set_value(Part::Relay, p.or(1, 0.2));
                for (index, value) in [
                    p.or(6, 20.0),
                    pull_in,
                    p.or(7, pull_in),
                    p.or(8, 0.0) * 1e3,
                    p.or(3, 0.05),
                ]
                .into_iter()
                .enumerate()
                {
                    node.analog.set_extra(Part::Relay, index, value);
                }
            }
            "179" => {
                if flags & (7 << 10) != 0 {
                    self.report
                        .unsupported(&format!("flipped {}", element_name(kind)));
                    return Ok(());
                }
                // A custom high voltage precedes the gain.
                let gain = p.or(usize::from(flags & (1 << 13) != 0), 1.0);
                let part = if gain == 1.0 {
                    Part::CciiPlus
                } else if gain == -1.0 {
                    Part::CciiMinus
                } else {
                    self.report
                        .unsupported(&format!("CircuitJS1 current conveyor with gain {gain}"));
                    return Ok(());
                };
                // X and Y on the left of a two-column chip, Z on the right.
                let pitch = if flags & 1 != 0 { GRID } else { 2 * GRID };
                let pins = [
                    a,
                    Point(a.0, a.1 + 2 * pitch),
                    Point(a.0 + 3 * pitch, a.1 + pitch),
                ];
                self.part(part, &pins);
            }
            "402" => {
                // The body needs 94 units. A shorter element moves the output.
                let length = dx.abs().max(dy.abs());
                if dx != 0 && dy != 0 || length <= 118 {
                    self.report
                        .unsupported("CircuitJS1 transconductance amplifier shorter than its body");
                    return Ok(());
                }
                // The first two tokens are the supply rails of the internal
                // network, each written as flags_waveform_frequency_voltage.
                let supply = |index: usize, default: f64| {
                    rest.get(index)
                        .and_then(|rail| rail.split('_').nth(3))
                        .and_then(|voltage| voltage.parse::<f64>().ok())
                        .filter(|voltage| voltage.is_finite())
                        .unwrap_or(default)
                };
                let spread = 2 * side * direction;
                let before_end = Point(b.0 - dx.signum() * side, b.1 - dy.signum() * side);
                let pins = [
                    beside(a, b, a, spread),
                    beside(a, b, a, -spread),
                    a,
                    beside(a, b, before_end, 2 * side),
                    b,
                ];
                let (negative, positive) = (supply(0, -9.0), supply(1, 9.0));
                let node = self.part(Part::Ota, &pins);
                node.analog.set_extra(Part::Ota, 0, negative);
                node.analog.set_extra(Part::Ota, 1, positive);
            }
            "400" => {
                // Two transistor states, each written as
                // flags_type_Vbe_Vbc_gain, precede the polarity.
                let pnp = p.or(2, 1.0) < 0.0;
                let part = if pnp {
                    Part::Pdarlington
                } else {
                    Part::Ndarlington
                };
                let gain = rest
                    .first()
                    .and_then(|state| state.split('_').nth(4))
                    .and_then(|gain| gain.parse::<f64>().ok())
                    .filter(|gain| gain.is_finite())
                    .unwrap_or(100.0);
                let offset = if pnp { -side } else { side } * direction;
                let pins = [a, beside(a, b, b, offset), beside(a, b, b, -offset)];
                let node = self.part(part, &pins);
                node.analog.set_value(part, gain);
            }
            "173" => {
                // The plate sits 32 units beside the second point. The
                // cathode sits across from it and 16 units back. Flag 1
                // mirrors them, and flag 2 also mirrors a leftward or
                // upward element.
                let sign = if flags & 2 != 0 { direction } else { 1 };
                let flip = if flags & 1 != 0 { -sign } else { sign };
                let (ux, uy) = frame(a, b);
                let back = Point(
                    (ux * f64::from(side)).round() as i32,
                    (uy * f64::from(side)).round() as i32,
                );
                let pins = [
                    a,
                    beside(a, b, b, 2 * side * flip),
                    beside(a, b, b, -2 * side * flip) - back,
                ];
                let node = self.part(Part::Triode, &pins);
                node.analog.set_value(Part::Triode, p.or(0, 93.0));
                node.analog.set_extra(Part::Triode, 0, p.or(1, 680.0));
            }
            "169" => {
                // The primary joins the first point to a point 64 units
                // beside it. The secondary ends and its tap sit beside the
                // second point. Flag 1 mirrors the part.
                let step = if flags & 1 != 0 { 2 * side } else { -2 * side };
                let pins = [
                    a,
                    beside(a, b, a, 2 * step),
                    b,
                    beside(a, b, b, step),
                    beside(a, b, b, 2 * step),
                ];
                // Winding currents follow the ratio. The third current and
                // the coupling coefficient are newer additions.
                let coupling = if rest.len() >= 6 { p.or(5, 0.99) } else { 0.99 };
                let part = Part::TappedTransformer;
                let node = self.part(part, &pins);
                node.analog.set_value(part, p.or(0, 4.0));
                node.analog.set_extra(part, 0, p.or(1, 1.0));
                node.analog.set_extra(part, 1, coupling);
            }
            "430" => {
                // The second pole sits 48 units beside the first. The
                // outputs sit 48 units past the second point.
                let (ux, uy) = frame(a, b);
                let past = Point(
                    b.0 + (ux * f64::from(3 * side)).round() as i32,
                    b.1 + (uy * f64::from(3 * side)).round() as i32,
                );
                let pins = [
                    a,
                    beside(a, b, past, side),
                    beside(a, b, a, -3 * side),
                    beside(a, b, past, -4 * side),
                ];
                let crossed = match rest.first() {
                    Some(&"true") => true,
                    Some(token) => token.parse::<i64>().is_ok_and(|position| position != 0),
                    None => false,
                };
                let label = Self::switch_label(flags, rest);
                let node = self.part(Part::CrossSwitch, &pins);
                node.initial = u64::from(crossed);
                node.label = label;
            }
            "203" => {
                // A diac conducts above its breakdown voltage until the
                // current falls below the holding current, like a spark gap.
                // CircuitJS1 adds a diode drop in each direction.
                self.report
                    .note("A diac became a spark gap without its 0.6 V junction drop.");
                let node = self.part(Part::SparkGap, &[a, b]);
                node.analog.set_value(Part::SparkGap, p.or(2, 30.0));
                for (index, value) in [p.or(0, 500.0), p.or(1, 1e8), p.or(3, 0.01)]
                    .into_iter()
                    .enumerate()
                {
                    node.analog.set_extra(Part::SparkGap, index, value);
                }
                node.label = "Diac".into();
            }
            "207" => {
                // Nodes with the same label are connected. Newer exports
                // escape spaces in the label.
                let name = if flags & 4 != 0 {
                    rest.first().map(|name| name.replace("\\s", " "))
                } else {
                    Some(rest.join(" "))
                };
                let mut node = Node::new(Kind::Tunnel, a, name.unwrap_or_default());
                // A tunnel's body extends right of its pin before rotation.
                node.rotation = [3, 0, 1, 2][usize::from(self.facing)];
                self.circuit.nodes.push(node);
            }
            "418" => {
                // A script sets this voltage in CircuitJS1. It starts at
                // zero and is adjusted by hand here.
                let name = rest
                    .get(6)
                    .map(|name| name.replace("\\s", " "))
                    .unwrap_or_default();
                let node = self.part(Part::VariableRail, &[a]);
                node.analog.set_value(Part::VariableRail, 0.0);
                node.label = name;
            }
            "425" => {
                // Tokens: label, inductance, stored current, pull-in
                // current, coil resistance, drop-out current, switching
                // time, type and two stored states.
                let label = rest
                    .first()
                    .map(|label| label.replace("\\s", " "))
                    .unwrap_or_default();
                let q = Parameters(rest.get(1..).unwrap_or_default());
                let mode = q.or(6, 0.0) as i64;
                if !(0..=3).contains(&mode) {
                    self.report
                        .unsupported("CircuitJS1 latching relay with separate set and reset coils");
                    return Ok(());
                }
                let pull_in = q.or(2, 0.02);
                self.coils.push(Coil {
                    label,
                    ends: [a, b],
                    inductance: q.or(0, 0.2),
                    extras: [
                        q.or(3, 20.0),
                        pull_in,
                        q.or(4, pull_in),
                        q.or(5, 5e-3) * 1e3,
                    ],
                    mode: mode as u8,
                });
            }
            "426" => {
                // Tokens: label, closed and open resistance and the stored
                // position. Flag 2 marks a normally closed contact.
                let label = rest
                    .first()
                    .map(|label| label.replace("\\s", " "))
                    .unwrap_or_default();
                self.contacts.push(Contact {
                    label,
                    ends: [a, b],
                    normally_closed: flags & 2 != 0,
                    resistance: Parameters(rest.get(1..).unwrap_or_default()).or(0, 0.05),
                });
            }
            "163" => {
                // A ring counter raises one output per count. Tokens: the
                // output count, an optional high voltage and one stored
                // voltage per output.
                if flags & (7 << 10) != 0 {
                    self.report
                        .unsupported(&format!("flipped {}", element_name(kind)));
                    return Ok(());
                }
                let bits = p.or(0, 10.0) as i64;
                if !(2..=10).contains(&bits) {
                    self.report
                        .unsupported(&format!("CircuitJS1 ring counter with {bits} outputs"));
                    return Ok(());
                }
                let custom = usize::from(flags & (1 << 13) != 0);
                let high = if custom == 1 { p.or(1, 5.0) } else { 5.0 };
                if (1..bits as usize).any(|index| p.or(1 + custom + index, 0.0) > high * 0.5) {
                    self.report
                        .note("A counter's stored count was reset to zero.");
                }
                // The clock enters from the west, the outputs leave north
                // and the reset and inhibit pins sit south. Flag 2 adds the
                // inhibit pin to a counter with three or more outputs.
                let chip = Chip::new(a, flags, (bits as i32).max(2), 2);
                let inhibit = flags & 2 != 0 && bits >= 3;
                let mut pins = vec![chip.west(1), chip.south(chip.columns - 1)];
                pins.extend((0..bits as i32).rev().map(|output| chip.north(output)));
                if inhibit {
                    pins.push(chip.south(1));
                }
                let part = Part::Counter;
                let node = self.configured(part, &pins, |node| {
                    node.analog.set_counter(bits as u8, false);
                    node.analog.set_structure(part, 2, u8::from(inhibit));
                    node.analog.set_structure(part, 3, 1);
                });
                node.analog.set_extra(part, 0, Family::Ideal.field());
                node.analog.set_extra(part, 1, high);
                // The reset pin is active low unless flag 4 is set.
                node.analog.set_extra(part, 3, f64::from(flags & 4 == 0));
            }
            "167" | "166" => {
                if flags & (7 << 10) != 0 {
                    self.report
                        .unsupported(&format!("flipped {}", element_name(kind)));
                    return Ok(());
                }
                // Tokens: the bit count, then an optional high voltage.
                let high = if flags & (1 << 13) != 0 {
                    p.or(1, 5.0)
                } else {
                    5.0
                };
                let bits = p.or(0, 4.0) as i32;
                if !(2..=8).contains(&bits) {
                    self.report
                        .unsupported(&format!("{} with {bits} bits", element_name(kind)));
                    return Ok(());
                }
                // Bit 0 is the bottom row. The analog pin and the reference
                // sit on the other side.
                let chip = Chip::new(a, flags, 2, 0);
                let adc = kind == "167";
                let side =
                    |east: bool, row: i32| if east { chip.east(row) } else { chip.west(row) };
                let mut pins: Vec<Point> = (0..bits).map(|bit| side(adc, bits - 1 - bit)).collect();
                pins.extend([side(!adc, 0), side(!adc, bits.max(2) - 1)]);
                let part = if adc { Part::Adc } else { Part::Dac };
                let node = self.configured(part, &pins, |node| {
                    node.analog.set_structure(part, 0, bits as u8);
                });
                node.analog.set_extra(part, 0, Family::Ideal.field());
                node.analog.set_extra(part, 1, high);
            }
            "158" => {
                if flags & (7 << 10) != 0 {
                    self.report
                        .unsupported(&format!("flipped {}", element_name(kind)));
                    return Ok(());
                }
                // The input and the output on the west side, the capacitor
                // and the two resistor pins on the east side.
                let chip = Chip::new(a, flags, 2, 4);
                let pins = [
                    chip.west(0),
                    chip.west(3),
                    chip.east(0),
                    chip.east(1),
                    chip.east(2),
                    chip.east(3),
                ];
                self.part(Part::Vco, &pins);
            }
            "417" => {
                // The emitter and base 2 are the two points. Base 1 sits
                // 32 units beside base 2. Flag 2 mirrors it.
                let flip = if flags & 2 != 0 { -1 } else { 1 };
                let pins = [a, beside(a, b, b, -2 * side * direction * flip), b];
                self.part(Part::Ujt, &pins);
            }
            "168" => {
                // Tokens: the bit count, then an optional high voltage.
                // Flag 4 makes the register a transparent latch, flags 8
                // and 16 add reset and set pins and flag 128 inverts the
                // reset pin. Flags 32 and 64 add enable pins.
                let bits = p.or(0, 4.0) as i32;
                if !(2..=8).contains(&bits) || flags & (32 | 64 | 7 << 10) != 0 {
                    self.report
                        .unsupported("CircuitJS1 register with enable pins or over 8 bits");
                    return Ok(());
                }
                let high = if flags & (1 << 13) != 0 {
                    p.or(1, 5.0)
                } else {
                    5.0
                };
                let (reset, set) = (flags & 8 != 0, flags & 16 != 0);
                if set && flags & 128 != 0 {
                    self.report
                        .note("A register's set pin became active low like its reset pin.");
                }
                let chip = Chip::new(a, flags, 2, 0);
                let mut pins: Vec<Point> = (0..bits).map(|bit| chip.west(bits - 1 - bit)).collect();
                pins.extend((0..bits).map(|bit| chip.east(bits - 1 - bit)));
                let controls = 1 + i32::from(reset) + i32::from(set);
                pins.extend((0..controls).map(|row| chip.west(bits + row)));
                let part = Part::Register;
                let node = self.configured(part, &pins, |node| {
                    node.analog.set_structure(part, 0, bits as u8);
                    node.analog.set_structure(part, 1, u8::from(reset));
                    node.analog.set_structure(part, 2, u8::from(set));
                });
                node.analog.set_extra(part, 0, Family::Ideal.field());
                node.analog.set_extra(part, 1, high);
                node.analog.set_extra(part, 2, f64::from(flags & 4 != 0));
                node.analog.set_extra(part, 3, f64::from(flags & 128 != 0));
            }
            "184" | "185" => {
                // Tokens: an optional high voltage, then the select line
                // count. Flags 2, 4, 8 and 16 add an inverted output, a
                // strobe and buses.
                let custom = flags & (1 << 13) != 0;
                let high = if custom { p.or(0, 5.0) } else { 5.0 };
                let select = p.or(usize::from(custom), 2.0) as i32;
                if !(1..=3).contains(&select) || flags & (2 | 4 | 8 | 16 | 7 << 10) != 0 {
                    self.report.unsupported(&format!(
                        "{} with over three select lines or optional pins",
                        element_name(kind)
                    ));
                    return Ok(());
                }
                let lines = 1 << select;
                let chip = Chip::new(a, flags, select + 1, lines + 1);
                let demux = kind == "185";
                // The data lines, the select lines, then the single pin.
                let mut pins: Vec<Point> = (0..lines)
                    .map(|row| {
                        if demux {
                            chip.east(row)
                        } else {
                            chip.west(row)
                        }
                    })
                    .collect();
                pins.extend((0..select).map(|bit| chip.south(bit + i32::from(!demux))));
                pins.push(if demux { chip.west(0) } else { chip.east(0) });
                let part = Part::Multiplexer;
                let node = self.configured(part, &pins, |node| {
                    node.analog.set_structure(part, 0, select as u8);
                    node.analog.set_structure(part, 1, u8::from(demux));
                });
                node.analog.set_extra(part, 0, Family::Ideal.field());
                node.analog.set_extra(part, 1, high);
            }
            "419" | "157" => {
                const SEGMENTS: [&str; 8] = ["a", "b", "c", "d", "e", "f", "g", "dp"];
                // A display with logic inputs becomes one probe per pin.
                // A display with LED segments becomes one LED per segment.
                if flags & (7 << 10) != 0 {
                    self.report
                        .unsupported(&format!("flipped {}", element_name(kind)));
                    return Ok(());
                }
                let custom = usize::from(flags & (1 << 13) != 0);
                let (pins, common): (Vec<Point>, i64) = if kind == "419" {
                    let bits = p.or(custom, 4.0) as i32;
                    if !(1..=16).contains(&bits) {
                        self.report
                            .unsupported(&format!("{} with {bits} bits", element_name(kind)));
                        return Ok(());
                    }
                    let chip = Chip::new(a, flags, 3, 0);
                    ((0..bits).map(|bit| chip.west(bits - 1 - bit)).collect(), 0)
                } else {
                    // Tokens: the segment count, an extra segment and the
                    // diode direction: 1 for a common cathode, -1 for a
                    // common anode.
                    let (segments, extra, direction) = (
                        p.or(0, 7.0) as i64,
                        p.or(1, 0.0) as i64,
                        p.or(2, 0.0) as i64,
                    );
                    if segments != 7 || !(0..=1).contains(&extra) {
                        self.report
                            .unsupported("CircuitJS1 display with 14 or 16 segments or a colon");
                        return Ok(());
                    }
                    let chip = Chip::new(a, flags, 4, 4);
                    let mut pins: Vec<Point> = (0..4).map(|row| chip.west(row)).collect();
                    if direction == 0 && extra == 0 {
                        // The plain display has three segments below.
                        pins.extend((1..4).map(|column| chip.south(column)));
                    } else {
                        let count = 3 + extra as i32 + i32::from(direction != 0);
                        let chip = Chip::new(a, flags, if count > 3 { 5 } else { 4 }, 4);
                        pins.extend((0..count).map(|row| chip.east(row)));
                    }
                    (pins, direction)
                };
                if common == 0 {
                    self.report.note(format!(
                        "A {} became one probe per input.",
                        if kind == "419" {
                            "numeric display"
                        } else {
                            "seven-segment display"
                        }
                    ));
                    for (index, pin) in pins.into_iter().enumerate() {
                        // The probe points into the display's outline.
                        self.facing = if pin.0 == a.0 {
                            1
                        } else if pin.1 > a.1 + GRID {
                            2
                        } else {
                            3
                        };
                        self.part(Part::Probe, &[pin]).label = if kind == "419" {
                            format!("D{index}")
                        } else {
                            SEGMENTS[index].to_owned()
                        };
                    }
                } else {
                    let (shared, segments) = pins.split_last().unwrap();
                    for segment in segments {
                        let ends = if common == 1 {
                            [*segment, *shared]
                        } else {
                            [*shared, *segment]
                        };
                        self.part(Part::Led, &ends);
                    }
                }
            }
            "405" => {
                // An LED joins each row pin on the west side to each column
                // pin on the south side.
                let (columns, rows) = (p.or(0, 8.0) as i32, p.or(1, 8.0) as i32);
                if columns < 1 || rows < 1 || columns * rows > 256 || flags & (7 << 10) != 0 {
                    self.report
                        .unsupported(&format!("{} of that size", element_name(kind)));
                    return Ok(());
                }
                let chip = Chip::new(a, flags, columns, rows);
                let half = chip.pitch / 2;
                for row in 0..rows {
                    let start = chip.west(row);
                    let end = Point(chip.south(columns - 1).0 - half, start.1);
                    self.circuit.wires.push(Wire(start, end));
                }
                for column in 0..columns {
                    let start = chip.south(column);
                    // The wire stops short of the first row.
                    self.circuit
                        .wires
                        .push(Wire(start, Point(start.0, a.1 + half)));
                    for row in 0..rows {
                        let y = chip.west(row).1;
                        self.part(
                            Part::Led,
                            &[Point(start.0 - half, y), Point(start.0, y + half)],
                        );
                    }
                }
            }
            "177" | "206" => {
                // An SCR stores two voltages before its trigger current,
                // holding current and gate resistance. A triac stores the
                // three values and its state. Its first point is MT2.
                let part = Part::Scr;
                let (skip, resistance) = if kind == "177" { (2, 50.0) } else { (0, 100.0) };
                let raw: [i64; 4] = std::array::from_fn(|index| tokens[index].parse().unwrap_or(0));
                // An SCR measures its length along the drawn diagonal
                // unless flag 1 is set, and snaps its gate to the grid.
                let scr = kind == "177";
                let Some([end, gate]) = thyristor_posts(raw, !scr || flags & 1 != 0, scr) else {
                    self.report
                        .unsupported(&format!("{} shorter than its symbol", element_name(kind)));
                    return Ok(());
                };
                let point = |[x, y]: [i64; 2]| Point(scale(x), scale(y));
                let node = self.part(part, &[a, point(end), point(gate)]);
                // A triac is a thyristor that conducts both ways.
                node.analog.set_structure(part, 0, u8::from(!scr));
                // Amperes to milliamperes without a binary rounding tail.
                let milli = |index: usize, default: f64| {
                    p.number(index)
                        .map_or(default, |amperes| (amperes * 1e12).round() / 1e9)
                };
                node.analog.set_value(part, milli(skip, 10.0));
                node.analog.set_extra(part, 0, milli(skip + 1, 8.2));
                node.analog.set_extra(part, 1, p.or(skip + 2, resistance));
            }
            "164" => {
                // Tokens: the bit count, an optional high voltage, one stored
                // voltage per output, then the reset polarity and modulus.
                if flags & (7 << 10) != 0 {
                    self.report
                        .unsupported(&format!("flipped {}", element_name(kind)));
                    return Ok(());
                }
                let bits = p.or(0, 4.0) as i64;
                if !(2..=10).contains(&bits) {
                    self.report
                        .unsupported(&format!("CircuitJS1 counter with {bits} bits"));
                    return Ok(());
                }
                let custom = usize::from(flags & (1 << 13) != 0);
                let high = if custom == 1 { p.or(1, 5.0) } else { 5.0 };
                let states = 1 + custom..1 + custom + bits as usize;
                if states.clone().any(|index| p.or(index, 0.0) > high * 0.5) {
                    self.report
                        .note("A counter's stored count was reset to zero.");
                }
                // A file without the polarity token has an active-low reset.
                let active_low = rest.get(states.end).is_none_or(|token| *token == "true");
                let modulus = p.or(states.end + 1, 0.0);
                let direction = flags & 4 != 0;
                let pitch = if flags & 1 != 0 { GRID } else { 2 * GRID };
                let west = |row: i64| Point(a.0, a.1 + pitch * row as i32);
                let mut pins = vec![west(0), west(bits - 1)];
                pins.extend((0..bits).map(|row| Point(a.0 + 3 * pitch, a.1 + pitch * row as i32)));
                if direction {
                    pins.push(west(bits - 2));
                }
                let part = Part::Counter;
                let mut node = Node::new(Kind::Analog(part), pins[0], "");
                node.analog.set_counter(bits as u8, direction);
                let relative: Vec<Point> = pins.iter().map(|pin| *pin - pins[0]).collect();
                node.analog.set_geometry(part, &relative);
                node.analog.set_extra(part, 0, Family::Ideal.field());
                node.analog.set_extra(part, 1, high);
                node.analog.set_extra(part, 2, modulus);
                node.analog.set_extra(part, 3, f64::from(active_low));
                node.analog.set_extra(part, 4, f64::from(flags & 8 != 0));
                self.circuit.nodes.push(node);
            }
            "155" | "156" | "165" | "193" => {
                // A chip is placed by its first point. Pins sit one pitch
                // outside a body of `columns` by `rows` cells.
                if flags & (7 << 10) != 0 {
                    self.report
                        .unsupported(&format!("flipped {}", element_name(kind)));
                    return Ok(());
                }
                let pitch = if flags & 1 != 0 { GRID } else { 2 * GRID };
                let (columns, rows) = if kind == "165" { (3, 5) } else { (2, 3) };
                let west = |row: i32| Point(a.0, a.1 + pitch * row);
                let east = |row: i32| Point(a.0 + pitch * (columns + 1), a.1 + pitch * row);
                let north = |column: i32| Point(a.0 + pitch * (column + 1), a.1 - pitch);
                let south = |column: i32| Point(a.0 + pitch * (column + 1), a.1 + pitch * rows);
                // A custom high voltage precedes the stored output voltage.
                let custom = flags & (1 << 13) != 0;
                let high = if custom { p.or(0, 5.0) } else { 5.0 };
                let start_high = p.or(usize::from(custom), 0.0) > high * 0.5;
                let (part, pins, controls) = match kind {
                    "155" | "193" => {
                        let (reset, set) = (flags & 6 != 0, flags & 4 != 0);
                        let mut pins =
                            vec![west(0), east(0), east(if set { 1 } else { 2 }), west(1)];
                        if set {
                            pins.extend([east(2), west(2)]);
                        } else if reset {
                            pins.push(west(2));
                        }
                        (Part::DFlipFlop, pins, u8::from(reset) + u8::from(set))
                    }
                    "156" => {
                        let reset = flags & 2 != 0;
                        let mut pins = vec![west(0), west(1), west(2), east(0), east(2)];
                        if reset {
                            pins.push(east(1));
                        }
                        (Part::JkFlipFlop, pins, u8::from(reset))
                    }
                    _ => {
                        let ground = flags & 4 != 0;
                        // A timer without a reset pin holds reset at Vcc.
                        let reset = if flags & 6 != 0 { east(1) } else { north(1) };
                        if !ground {
                            self.facing = 0;
                            self.part(Part::Ground, &[south(2)]);
                        }
                        let pins = vec![
                            west(1),
                            west(3),
                            west(4),
                            north(1),
                            south(1),
                            east(2),
                            reset,
                            south(2),
                        ];
                        (Part::Timer555, pins, 0)
                    }
                };
                let mut node = Node::new(Kind::Analog(part), pins[0], "");
                node.analog.set_control_pins(part, controls);
                let relative: Vec<Point> = pins.iter().map(|pin| *pin - pins[0]).collect();
                node.analog.set_geometry(part, &relative);
                if part == Part::Timer555 {
                    node.analog.set_extra(part, 0, f64::from(start_high));
                } else {
                    Self::ideal_gate(&mut node, part, high, start_high);
                    // Flag 8 inverts the asynchronous inputs. A JK flip-flop
                    // clocks on the falling edge unless flag 4 is set.
                    node.analog.set_extra(part, 3, f64::from(flags & 8 != 0));
                    if part == Part::JkFlipFlop {
                        node.analog.set_extra(part, 4, f64::from(flags & 4 == 0));
                    }
                    // A T flip-flop is a D flip-flop that toggles.
                    if kind == "193" {
                        node.analog.set_extra(part, 3, 0.0);
                        node.analog.set_extra(part, 4, 1.0);
                    }
                }
                self.circuit.nodes.push(node);
            }
            "x" => {
                // Text follows the font size. Newer exports escape spaces.
                let text = rest
                    .get(1..)
                    .unwrap_or_default()
                    .join(" ")
                    .replace("\\s", " ")
                    .replace("\\n", "\n")
                    .replace("\\\\", "\\");
                if !text.trim().is_empty() {
                    self.circuit.nodes.push(Node::new(Kind::Note, a, text));
                }
            }
            other => unreachable!("{other} is listed as supported"),
        }
        Ok(())
    }
}
