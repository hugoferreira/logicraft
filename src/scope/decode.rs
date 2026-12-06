use super::{Capture, DigitalAxis, waveform_rect};
use crate::{
    analog::format_quantity,
    render::paint,
    runtime::SimulationFrame,
    widgets::{Property, segments},
};
use eframe::egui::{self, Align2, Rect, Sense, Stroke, Ui, pos2, vec2};
use logicraft_trace::decode::{self as protocols, Event, Spi};
use std::sync::{Arc, Weak};

const DEFAULT_UART_BAUD: u32 = 9_600;
const UART_BAUD_RANGE: std::ops::RangeInclusive<u32> = 1..=10_000_000;

macro_rules! scope_protocols {
    ($( $(#[$attribute:meta])* $name:ident => $label:literal ),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq)]
        pub(super) enum Protocol {
            $( $(#[$attribute])* $name, )+
        }

        impl Protocol {
            const OPTIONS: &[(Self, &str, &str)] = &[$((Self::$name, $label, "")),+];

            fn label(self) -> &'static str {
                match self {
                    $( Self::$name => $label, )+
                }
            }
        }
    };
}

scope_protocols! {
    #[default]
    Off => "Off",
    Uart => "UART",
    I2c => "I²C",
    Spi => "SPI",
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Decoder {
    pub(super) protocol: Protocol,
    pub(super) data: usize,
    pub(super) clock: usize,
    pub(super) select: Option<usize>,
    pub(super) baud: u32,
    pub(super) falling: bool,
    pub(super) lsb_first: bool,
}

impl Default for Decoder {
    fn default() -> Self {
        Self {
            protocol: Protocol::Off,
            data: 0,
            clock: 1,
            select: None,
            baud: DEFAULT_UART_BAUD,
            falling: false,
            lsb_first: false,
        }
    }
}

impl Decoder {
    pub(super) fn enabled(self) -> bool {
        self.protocol != Protocol::Off
    }

    /// Follows a channel removal: selections on later channels shift down;
    /// a protocol that decoded the removed channel turns off, and a removed
    /// chip-select clears. The protocol's other settings are kept, so
    /// turning it back on restores the shifted selections.
    pub(super) fn remove_channel(&mut self, column: usize) {
        let shift = |channel: usize| {
            if channel > column {
                channel - 1
            } else {
                channel
            }
        };
        match self.protocol {
            Protocol::Off => {}
            Protocol::Uart => {
                if self.data == column {
                    self.protocol = Protocol::Off;
                } else {
                    self.data = shift(self.data);
                }
            }
            Protocol::I2c | Protocol::Spi => {
                if self.data == column || self.clock == column {
                    self.protocol = Protocol::Off;
                } else {
                    self.data = shift(self.data);
                    self.clock = shift(self.clock);
                    self.select = match self.select {
                        Some(select) if select == column => None,
                        Some(select) => Some(shift(select)),
                        None => None,
                    };
                }
            }
        }
    }

    fn valid(self, frame: &SimulationFrame) -> bool {
        let eligible = |column| frame.trigger_unit(column).is_some();
        eligible(self.data)
            && match self.protocol {
                Protocol::Off => false,
                Protocol::Uart => true,
                Protocol::I2c | Protocol::Spi => {
                    self.data != self.clock
                        && eligible(self.clock)
                        && (self.protocol != Protocol::Spi
                            || self.select.is_none_or(|column| {
                                column != self.data && column != self.clock && eligible(column)
                            }))
                }
            }
    }
}

pub(super) fn protocol_picker(ui: &mut Ui, config: &mut Decoder) {
    segments(ui, &mut config.protocol, Protocol::OPTIONS);
}

pub(super) fn settings<'a>(
    ui: &mut Ui,
    config: &mut Decoder,
    channels: impl Iterator<Item = (usize, &'a str)>,
) {
    let channels: Vec<_> = channels.collect();
    let placeholder = "Choose a signal";
    if config.protocol != Protocol::Off {
        let label = match config.protocol {
            Protocol::I2c => "SDA",
            Protocol::Uart => "RX",
            _ => "Data",
        };
        Property::settings(label).placeholder(placeholder).choice(
            ui,
            &mut config.data,
            channels.iter().copied(),
        );
    }
    if matches!(config.protocol, Protocol::I2c | Protocol::Spi) {
        let label = if config.protocol == Protocol::I2c {
            "SCL"
        } else {
            "Clock"
        };
        Property::settings(label).placeholder(placeholder).choice(
            ui,
            &mut config.clock,
            channels.iter().copied(),
        );
    }
    match config.protocol {
        Protocol::Off => {}
        Protocol::Uart => {
            Property::settings("Baud rate").count(ui, &mut config.baud, UART_BAUD_RANGE, " baud");
            ui.label("8 data bits, no parity, one stop bit");
        }
        Protocol::I2c => {
            ui.label("7-bit address, read/write and ACK/NACK");
        }
        Protocol::Spi => {
            Property::settings("Select (active low)")
                .placeholder(placeholder)
                .choice(
                    ui,
                    &mut config.select,
                    std::iter::once((None, "None")).chain(
                        channels
                            .iter()
                            .map(|&(column, label)| (Some(column), label)),
                    ),
                );
            Property::settings("Sample on falling edge").toggle(ui, &mut config.falling);
            Property::settings("Least significant bit first").toggle(ui, &mut config.lsb_first);
        }
    }
}

#[derive(Default)]
pub(super) struct Cache {
    frame: Weak<SimulationFrame>,
    config: Decoder,
    events: Vec<Event>,
}

impl Cache {
    fn events(&mut self, frame: &Arc<SimulationFrame>, config: Decoder) -> &[Event] {
        if self.frame.as_ptr() != Arc::as_ptr(frame) || self.config != config {
            self.events = match config.protocol {
                Protocol::Off => Vec::new(),
                Protocol::Uart => {
                    protocols::uart(&frame.trace, &frame.trace_times, config.data, config.baud)
                }
                Protocol::I2c => protocols::i2c(&frame.trace, config.data, config.clock),
                Protocol::Spi => protocols::spi(
                    &frame.trace,
                    Spi {
                        data: config.data,
                        clock: config.clock,
                        select: config.select,
                        falling: config.falling,
                        lsb_first: config.lsb_first,
                    },
                ),
            };
            self.frame = Arc::downgrade(frame);
            self.config = config;
        }
        &self.events
    }
}

pub(super) fn events_panel(
    ui: &mut Ui,
    frame: &Arc<SimulationFrame>,
    range: &std::ops::Range<usize>,
    origin: f64,
    config: Decoder,
    cache: &mut Cache,
) -> Option<usize> {
    if !config.valid(frame) {
        if config.enabled() {
            ui.label("Choose distinct one-bit signals.");
        } else {
            ui.label("Choose UART, I²C, or SPI to decode the visible window.");
        }
        return None;
    }
    let events = cache.events(frame, config);
    let start = events.partition_point(|event| event.last < range.start);
    let end = events
        .partition_point(|event| event.first < range.end)
        .max(start);
    let events = &events[start..end];
    if events.is_empty() {
        ui.label("No complete events in this window.");
        return None;
    }
    let mut selected = None;
    egui::ScrollArea::vertical()
        .id_salt("protocol events")
        .show_rows(ui, 21.0, events.len(), |ui, rows| {
            for row in rows {
                let event = &events[row];
                let at = format_quantity(frame.event_time(event.first) - origin, "s");
                let text = egui::RichText::new(format!("{at}   {}", event.label)).monospace();
                let text = if event.error {
                    text.color(paint::ORANGE)
                } else {
                    text
                };
                if ui
                    .add(egui::Button::new(text).frame(false).truncate())
                    .on_hover_text("Place cursor A at this event")
                    .clicked()
                {
                    selected = Some(event.first.max(range.start));
                }
            }
        });
    selected
}

pub(super) fn show(
    ui: &mut Ui,
    frame: &Arc<SimulationFrame>,
    axis: &DigitalAxis<'_>,
    trigger_time: Option<f64>,
    config: Decoder,
    cache: &mut Cache,
) {
    let range = axis.range;
    if config.protocol == Protocol::Off {
        return;
    }
    if !config.valid(frame) {
        ui.label("Choose distinct single-bit signals under Decode.");
        return;
    }
    let events = cache.events(frame, config);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.0), Sense::hover());
    let plot = waveform_rect(row);
    let visible = events
        .iter()
        .filter(|event| event.first < range.end && event.last >= range.start);
    let list = ui
        .place(
            Rect::from_min_max(row.min, pos2(plot.left() - 8.0, row.bottom())),
            egui::Button::new(if events.is_empty() {
                "Waiting for data…"
            } else {
                config.protocol.label()
            })
            .small(),
        )
        .on_hover_text("Show decoded events in the displayed window");
    crate::widgets::menus::Menu::with_width(220.0).anchored(&list, |ui| {
        let events: Vec<_> = visible.clone().collect();
        if events.is_empty() {
            ui.label("No complete decoded events in this window.");
        }
        egui::ScrollArea::vertical().max_height(240.0).show_rows(
            ui,
            20.0,
            events.len(),
            |ui, rows| {
                egui::Grid::new("decoded events")
                    .striped(true)
                    .show(ui, |ui| {
                        for index in rows {
                            let event = events[index];
                            let at = frame.event_time(event.first) - trigger_time.unwrap_or(0.0);
                            ui.monospace(format_quantity(at, "s"));
                            ui.monospace(&event.label);
                            ui.end_row();
                        }
                    });
            },
        );
    });
    let painter = ui.painter().with_clip_rect(plot);
    for event in visible {
        let start = event.first.max(range.start);
        let end = (event.last + 1).min(range.end);
        let left = axis.x(plot, start);
        let right = axis.x(plot, end).max(left + 2.0).min(plot.right());
        let rect = Rect::from_min_max(
            pos2(left, plot.top() + 2.0),
            pos2(right, plot.bottom() - 2.0),
        )
        .intersect(plot);
        if !rect.is_positive() {
            continue;
        }
        let color = if event.error {
            paint::ORANGE
        } else {
            paint::BLUE
        };
        painter.rect(
            rect,
            3.0,
            color.gamma_multiply(0.17),
            Stroke::new(1.0, color),
            egui::StrokeKind::Inside,
        );
        if rect.width() > event.label.len() as f32 * 6.5 + 6.0 {
            paint::mono(
                &painter,
                rect.center(),
                Align2::CENTER_CENTER,
                &event.label,
                10.5,
                color,
            );
        }
        ui.interact(
            rect,
            ui.scope_id().with(("decoded", event.first)),
            Sense::hover(),
        )
        .on_hover_text(format!(
            "{} · {}",
            event.label,
            format_quantity(
                frame.event_time(event.first) - trigger_time.unwrap_or(0.0),
                "s"
            )
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::Signal;

    fn push(frame: &mut SimulationFrame, time: f64, bits: &[bool]) {
        frame.trace_times.push(time);
        let row: Vec<_> = bits
            .iter()
            .map(|&high| Signal::Bits(u64::from(high), 1))
            .collect();
        frame.trace.push(&row);
    }

    #[test]
    fn selecting_a_decoder_event_places_the_scope_cursor() {
        use crate::circuit::{Kind, Node, Point};
        use crate::runtime::TraceChannel;
        use crate::scope::{ScopeTool, TimingView};

        let mut frame = SimulationFrame::default();
        for (index, data) in [true, false, true].into_iter().enumerate() {
            push(&mut frame, index as f64 * 0.001, &[data, true]);
        }
        frame.trace_channels = Arc::new(
            ["SDA", "SCL"]
                .into_iter()
                .enumerate()
                .map(|(index, name)| {
                    TraceChannel::root(index, &Node::new(Kind::Input, Point(0, 0), name))
                })
                .collect(),
        );
        let frame = Arc::new(frame);
        let mut view = TimingView {
            tool: ScopeTool::Decode,
            decoder: Decoder {
                protocol: Protocol::I2c,
                ..Decoder::default()
            },
            ..TimingView::default()
        };
        let ctx = egui::Context::default();
        let mut render = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 420.0))),
                    events,
                    ..Default::default()
                },
                |ui| view.tools_panel(ui, &frame),
            );
            output.textures_delta.clear();
            output
        };
        render(vec![]);
        let output = render(vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text().ends_with("START") => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("decoded START appears in the scope panel");
        for pressed in [true, false] {
            render(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        assert_eq!(view.markers(), [Some(1), None]);
        assert!(Arc::ptr_eq(view.frozen.as_ref().unwrap(), &frame));
    }

    #[test]
    fn spi_resets_incomplete_words_when_select_deasserts() {
        let mut frame = SimulationFrame::default();
        let mut emit = |data, clock, select| {
            let time = frame.trace.len() as f64 / 400_000.0;
            push(&mut frame, time, &[data, clock, select]);
        };
        emit(false, true, false);
        emit(true, false, false);
        emit(false, true, true);
        emit(false, true, false);
        for bit in 0..8 {
            let high = 0x93 & (1 << bit) != 0;
            emit(high, true, false);
            emit(high, false, false);
        }
        let frame = Arc::new(frame);
        let mut config = Decoder {
            protocol: Protocol::Spi,
            select: Some(2),
            falling: true,
            lsb_first: true,
            ..Decoder::default()
        };
        let mut cache = Cache::default();
        let events = cache.events(&frame, config);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].label, "0x93");
        let event_address = events.as_ptr();
        assert_eq!(cache.events(&frame, config).as_ptr(), event_address);
        assert_eq!(Arc::strong_count(&frame), 1);

        config.lsb_first = false;
        assert_eq!(cache.events(&frame, config)[0].label, "0xC9");
        assert!(cache.events(&Arc::default(), config).is_empty());
    }

    #[test]
    fn removing_a_channel_turns_off_a_decoder_that_needed_it_and_shifts_the_rest() {
        let mut uart = Decoder {
            protocol: Protocol::Uart,
            data: 2,
            ..Decoder::default()
        };
        uart.remove_channel(2);
        assert_eq!(uart.protocol, Protocol::Off);
        let mut uart = Decoder {
            protocol: Protocol::Uart,
            data: 3,
            ..Decoder::default()
        };
        uart.remove_channel(2);
        assert_eq!(uart.protocol, Protocol::Uart);
        assert_eq!(uart.data, 2);

        let mut i2c = Decoder {
            protocol: Protocol::I2c,
            data: 2,
            clock: 3,
            ..Decoder::default()
        };
        i2c.remove_channel(1);
        assert_eq!(i2c.protocol, Protocol::I2c);
        assert_eq!((i2c.data, i2c.clock), (1, 2));

        let mut spi = Decoder {
            protocol: Protocol::Spi,
            data: 1,
            clock: 2,
            select: Some(3),
            ..Decoder::default()
        };
        spi.remove_channel(3);
        assert_eq!(spi.protocol, Protocol::Spi);
        assert_eq!(spi.select, None);
        let mut spi = Decoder {
            protocol: Protocol::Spi,
            data: 1,
            clock: 2,
            select: Some(3),
            ..Decoder::default()
        };
        spi.remove_channel(0);
        assert_eq!(spi.protocol, Protocol::Spi);
        assert_eq!((spi.data, spi.clock, spi.select), (0, 1, Some(2)));
    }
}
