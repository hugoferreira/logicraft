use super::document::write_export;
use super::{BG, BLUE, BORDER, DIM, MINT, MINT_BG, MUTED, ORANGE, SURFACE, TEXT, mono, text};
use crate::atomic_file::Operation;
use crate::bounded_file;
use crate::circuit::{Kind, Node, Signal, mask};
use crate::rom::{RomImage, export_words};
use crate::sim::RegisterWords;
use crate::widgets::multiline;
use eframe::egui::{
    self, Align2, Context, Key, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use std::path::Path;

const ROW_HEIGHT: f32 = 22.0;
const WINDOW_WORDS: usize = 1 << 16;

pub(super) struct Viewer {
    pub(super) tab: usize,
    pub(super) index: usize,
    pub(super) revision: u64,
    selected: usize,
    address_entry: String,
    reveal: bool,
    invalid_address: bool,
    edit_words: String,
    startup: bool,
    export_count: usize,
    error: Option<String>,
    pub(super) patch: Option<(u32, crate::rom::RomImage, bool)>,
}

pub(super) struct Memory<'a> {
    node: &'a Node,
    ram: Option<&'a RegisterWords>,
}

impl<'a> Memory<'a> {
    pub(super) fn new(node: &'a Node, ram: Option<&'a RegisterWords>) -> Self {
        Self { node, ram }
    }

    pub(super) fn len(&self) -> usize {
        self.ram
            .map_or(1 << self.node.address_bits, RegisterWords::len)
    }

    fn digits(&self) -> usize {
        usize::from(self.node.address_bits.div_ceil(4)).max(2)
    }

    pub(super) fn read(&self, address: usize) -> Signal {
        if self.node.kind.read_only_memory() {
            let word = self
                .node
                .rom
                .as_ref()
                .map_or(0, |image| image.word(address as u32));
            Signal::Bits(word & mask(self.node.bits), self.node.bits)
        } else {
            self.ram.map_or(Signal::Unknown, |words| words.get(address))
        }
    }

    pub(super) fn last_write(&self) -> Option<usize> {
        self.ram.and_then(|words| words.last_write)
    }

    // Stream W words with constant scratch. ROM costs O(W + log(R + 1))
    // for R stored runs. RAM costs O(W * (1 + log(P + 1) + log(R + 1)))
    // with P sparse pages and R runs in its startup image.
    pub(super) fn export(
        &self,
        output: impl std::io::Write,
        range: std::ops::Range<usize>,
    ) -> std::io::Result<()> {
        let width = self.node.bits;
        if self.node.kind.read_only_memory() {
            let empty = RomImage::default();
            let image = self.node.rom.as_deref().unwrap_or(&empty);
            let mut words = image.words_in(range.start as u32..range.end as u32);
            let mask = mask(width);
            export_words(output, width, range, |_| {
                words.next().map(|word| word & mask)
            })
        } else {
            export_words(output, width, range, |address| match self.read(address) {
                Signal::Bits(word, _) => Some(word),
                _ => None,
            })
        }
    }
}

/// Reads at most `remaining + 1` bytes. For B bytes read, decoding takes O(B)
/// time and O(B) space, including the image.
pub(super) fn import_binary(path: &Path, remaining: usize) -> Result<RomImage, String> {
    let bytes = bounded_file::read(path, remaining).map_err(|error| match error {
        bounded_file::Error::Open(error) | bounded_file::Error::Read(error) => error.to_string(),
        bounded_file::Error::TooLarge => "The data exceeds memory at this address.".into(),
    })?;
    RomImage::from_bytes(&bytes).map_err(str::to_owned)
}

fn address(text: &str, len: usize) -> Option<usize> {
    let text = text.trim();
    let digits = crate::numeric::hex_digits(text)
        .or_else(|| text.strip_prefix('$'))
        .unwrap_or(text);
    usize::from_str_radix(digits, 16)
        .ok()
        .filter(|&address| address < len)
}

fn word_text(word: Signal, digits: usize) -> String {
    match word {
        Signal::Bits(value, _) => format!("{value:0digits$X}"),
        Signal::Z => "Z".repeat(digits),
        Signal::Unknown | Signal::PartialBus { .. } => "?".repeat(digits),
        Signal::Conflict => "!".repeat(digits),
    }
}

impl Viewer {
    pub(super) fn new(tab: usize, index: usize, revision: u64, address_bits: u8) -> Self {
        let digits = usize::from(address_bits.div_ceil(4)).max(2);
        Self {
            tab,
            index,
            revision,
            selected: 0,
            address_entry: format!("{:0digits$X}", 0),
            reveal: true,
            invalid_address: false,
            edit_words: String::new(),
            startup: false,
            export_count: 1,
            error: None,
            patch: None,
        }
    }

    fn select(&mut self, address: usize, digits: usize, reveal: bool) {
        self.selected = address;
        self.address_entry = format!("{address:0digits$X}");
        self.reveal = reveal;
        self.invalid_address = false;
    }

    pub(super) fn show(
        &mut self,
        ctx: &Context,
        node: &Node,
        ram: Option<&RegisterWords>,
        editable: bool,
    ) -> bool {
        if !node.kind.writable_memory() && !node.kind.read_only_memory() {
            return false;
        }
        if ram.is_some_and(RegisterWords::is_empty) {
            return false;
        }
        let memory = Memory::new(node, ram);
        let len = memory.len();
        let digits = memory.digits();
        if self.selected >= len {
            self.select(len - 1, digits, true);
        }
        let screen = ctx.content_rect();
        let width = (screen.width() - 72.0).clamp(260.0, 850.0);
        let height = (screen.height() - 250.0).clamp(132.0, 418.0);
        let mut open = true;
        egui::Window::new(format!("{} · Memory", node.display_label()))
            .id(egui::Id::unique(("memory viewer", self.tab, self.index)))
            .open(&mut open)
            .collapsible(false)
            .resizable([true, false])
            .default_pos(screen.center() - vec2(width / 2.0, height / 2.0 + 55.0))
            .default_width(width)
            .min_width(260.0)
            .max_width((screen.width() - 40.0).max(260.0))
            .frame(
                egui::Frame::default()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .inner_margin(egui::Margin::same(16))
                    .corner_radius(10),
            )
            .show(ctx, |ui| {
                let kind = if node.kind.read_only_memory() {
                    if node.kind == Kind::LookupTable {
                        "Lookup table"
                    } else {
                        "ROM"
                    }
                } else {
                    "Live RAM"
                };
                text(
                    ui,
                    format!("{kind}  ·  {len} words  ·  {} bits per word", node.bits),
                    12.0,
                    MUTED,
                );
                ui.add_space(6.0);
                self.toolbar(ui, &memory);
                ui.add_space(6.0);
                if node.kind.writable_memory() && ram.is_none() {
                    text(ui, "Waiting for live memory…", 13.0, MUTED);
                    return;
                }
                self.grid(ui, &memory, height);
                ui.add_space(8.0);
                self.selection(ui, &memory);
                self.image_tools(ui, &memory, editable);
            });
        open
    }

    fn image_tools(&mut self, ui: &mut Ui, memory: &Memory<'_>, editable: bool) {
        ui.collapsing("Memory image", |ui| {
            let start = self.selected as u32;
            let remaining = memory.len() - self.selected;
            let writable = editable || memory.node.kind.writable_memory();
            let mut candidate = None;
            if writable {
                if memory.node.kind.writable_memory() && editable {
                    ui.checkbox(&mut self.startup, "Save as startup data");
                }
                multiline(
                    ui,
                    egui::TextEdit::multiline(&mut self.edit_words)
                        .font(egui::TextStyle::Monospace)
                        .hint_text("Hex words, starting at the selected address")
                        .desired_width(f32::INFINITY)
                        .desired_rows(2),
                );
                ui.horizontal(|ui| {
                    if ui.button("Apply words").clicked() {
                        candidate =
                            Some(RomImage::from_text(&self.edit_words).map_err(str::to_owned));
                    }
                    if memory.node.bits == 8
                        && ui.button("Import binary…").clicked()
                        && let Some(path) = rfd::FileDialog::new().pick_file()
                    {
                        candidate = Some(import_binary(&path, remaining));
                    }
                });
            }
            if let Some(candidate) = candidate {
                match candidate {
                    Ok(image)
                        if !image.is_empty()
                            && image.fits(start, memory.len() as u32, mask(memory.node.bits)) =>
                    {
                        self.patch = Some((start, image, editable && self.startup));
                        self.error = None;
                    }
                    Ok(_) => {
                        self.error = Some(
                            "The data is empty, too wide, or exceeds memory at this address."
                                .into(),
                        )
                    }
                    Err(error) => self.error = Some(error),
                }
            }
            ui.horizontal(|ui| {
                text(ui, "Export words", 12.0, MUTED);
                self.export_count = self.export_count.clamp(1, remaining);
                ui.add(egui::DragValue::new(&mut self.export_count).range(1..=remaining));
                if ui.button("Export range…").clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name(if memory.node.bits == 8 {
                            "memory.bin"
                        } else {
                            "memory.hex"
                        })
                        .save_file()
                {
                    let result = write_export(&path, |output| {
                        memory.export(output, self.selected..self.selected + self.export_count)
                    });
                    self.error = result.err().map(|error| match error.operation {
                        Operation::Publish => {
                            format!("failed to persist temporary file: {}", error.source)
                        }
                        _ => error.source.to_string(),
                    });
                }
            });
            if let Some(error) = &self.error {
                text(ui, error, 12.0, ORANGE);
            }
        });
    }

    fn toolbar(&mut self, ui: &mut Ui, memory: &Memory<'_>) {
        let len = memory.len();
        let digits = memory.digits();
        ui.horizontal_wrapped(|ui| {
            text(ui, "Address", 12.0, MUTED);
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.address_entry)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(82.0)
                    .hint_text("Hex address"),
            );
            if field.changed() {
                self.invalid_address = false;
            }
            if ui.button("Go").clicked()
                || field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
            {
                if let Some(target) = address(&self.address_entry, len) {
                    self.select(target, digits, true);
                } else {
                    self.invalid_address = true;
                }
            }
            if memory.node.kind.writable_memory() {
                let last = memory.last_write();
                let button = ui.add_enabled(last.is_some(), egui::Button::new("Last write"));
                if let Some(last) = last
                    && button
                        .on_hover_text(format!("Jump to 0x{last:0digits$X}"))
                        .clicked()
                {
                    self.select(last, digits, true);
                }
            }
            if len > WINDOW_WORDS {
                let start = self.selected / WINDOW_WORDS * WINDOW_WORDS;
                ui.separator();
                if ui
                    .add_enabled(start > 0, egui::Button::new("Previous block"))
                    .clicked()
                {
                    self.select(start - WINDOW_WORDS, digits, true);
                }
                let next = start + WINDOW_WORDS;
                if ui
                    .add_enabled(next < len, egui::Button::new("Next block"))
                    .clicked()
                {
                    self.select(next, digits, true);
                }
                let end = next.min(len) - 1;
                ui.label(
                    RichText::new(format!("{start:0digits$X}–{end:0digits$X}"))
                        .monospace()
                        .color(MUTED),
                );
            }
        });
        if self.invalid_address {
            let last = len - 1;
            text(
                ui,
                format!("Enter a hex address from 0x00 to 0x{last:0digits$X}."),
                12.0,
                ORANGE,
            );
        }
    }

    fn grid(&mut self, ui: &mut Ui, memory: &Memory<'_>, height: f32) {
        let area_width = ui.available_width() - 16.0;
        let word_digits = usize::from(memory.node.bits.div_ceil(4));
        let cell_width = word_digits as f32 * 7.4 + 16.0;
        let address_width = 28.0 + (memory.digits() + 2) as f32 * 7.4;
        let ascii = memory.node.bits == 8;
        let columns = [16, 8, 4, 2, 1]
            .into_iter()
            .find(|&count| {
                let chars = if ascii {
                    20.0 + count as f32 * 7.4
                } else {
                    0.0
                };
                address_width + count as f32 * cell_width + chars <= area_width
            })
            .unwrap_or(1);
        let ascii_x = address_width + columns as f32 * cell_width + 12.0;
        let start = self.selected / WINDOW_WORDS * WINDOW_WORDS;
        let end = (start + WINDOW_WORDS).min(memory.len());
        let rows = (end - start).div_ceil(columns);
        let last_write = memory.last_write();
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
        ui.painter()
            .rect_filled(header, 4.0, BORDER.gamma_multiply(0.75));
        let head = |x, align, value: &str| {
            mono(
                ui.painter(),
                pos2(header.left() + x, header.center().y),
                align,
                value,
                11.0,
                MUTED,
            )
        };
        head(10.0, Align2::LEFT_CENTER, "ADDRESS");
        for column in 0..columns {
            head(
                address_width + (column as f32 + 0.5) * cell_width,
                Align2::CENTER_CENTER,
                &format!("{column:02X}"),
            );
        }
        if ascii {
            head(ascii_x, Align2::LEFT_CENTER, "ASCII");
        }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt(("memory rows", start, columns))
                .max_height(height)
                .auto_shrink([false, true]);
            if std::mem::take(&mut self.reveal) {
                let row = (self.selected - start) / columns;
                let visible_rows = (height / ROW_HEIGHT) as usize;
                scroll = scroll.vertical_scroll_offset(
                    row.saturating_sub(visible_rows / 2) as f32 * ROW_HEIGHT,
                );
            }
            scroll.show_rows(ui, ROW_HEIGHT, rows, |ui, visible| {
                for row in visible {
                    let first = start + row * columns;
                    let (rect, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), ROW_HEIGHT),
                        Sense::hover(),
                    );
                    let fill = if row % 2 == 0 {
                        BG
                    } else {
                        BG.lerp_to_gamma(SURFACE, 0.45)
                    };
                    ui.painter().rect_filled(rect, 0.0, fill);
                    let digits = memory.digits();
                    mono(
                        ui.painter(),
                        pos2(rect.left() + 10.0, rect.center().y),
                        Align2::LEFT_CENTER,
                        &format!("0x{first:0digits$X}"),
                        12.0,
                        MUTED,
                    );
                    let mut chars = String::with_capacity(columns);
                    for (column, address) in (first..(first + columns).min(end)).enumerate() {
                        let word = memory.read(address);
                        let cell = Rect::from_min_size(
                            pos2(
                                rect.left() + address_width + column as f32 * cell_width,
                                rect.top(),
                            ),
                            vec2(cell_width, ROW_HEIGHT),
                        );
                        let response =
                            ui.interact(cell, ui.scope_id().with(address), Sense::click());
                        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                        if response.clicked() {
                            self.select(address, digits, false);
                        }
                        let written = last_write == Some(address);
                        if self.selected == address || written || response.hovered() {
                            ui.painter().rect(
                                cell.shrink(1.0),
                                3.0,
                                if written { MINT_BG } else { SURFACE },
                                Stroke::new(
                                    1.0,
                                    if self.selected == address {
                                        BLUE
                                    } else if written {
                                        MINT
                                    } else {
                                        BORDER
                                    },
                                ),
                                StrokeKind::Inside,
                            );
                        }
                        let color = match word {
                            _ if written => MINT,
                            Signal::Bits(0, _) => DIM,
                            Signal::Bits(..) => TEXT,
                            Signal::Z => MUTED,
                            Signal::Unknown | Signal::Conflict | Signal::PartialBus { .. } => {
                                ORANGE
                            }
                        };
                        mono(
                            ui.painter(),
                            cell.center(),
                            Align2::CENTER_CENTER,
                            &word_text(word, word_digits),
                            12.0,
                            color,
                        );
                        if ascii {
                            chars.push(match word {
                                Signal::Bits(byte @ 32..=126, 8) => byte as u8 as char,
                                _ => '.',
                            });
                        }
                    }
                    if ascii {
                        mono(
                            ui.painter(),
                            pos2(rect.left() + ascii_x, rect.center().y),
                            Align2::LEFT_CENTER,
                            &chars,
                            12.0,
                            MUTED,
                        );
                    }
                }
            });
        });
    }

    fn selection(&self, ui: &mut Ui, memory: &Memory<'_>) {
        let digits = memory.digits();
        let selected = self.selected;
        let value = memory.read(selected);
        let raw = word_text(value, usize::from(memory.node.bits.div_ceil(4)));
        let value = if matches!(value, Signal::Bits(..)) {
            format!("0x{raw}")
        } else {
            raw
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("0x{selected:0digits$X}"))
                    .monospace()
                    .color(BLUE),
            );
            ui.label(RichText::new(value.as_str()).monospace().color(TEXT));
            if ui.button("Copy value").clicked() {
                ui.ctx().copy_text(value);
            }
            if let Some(last) = memory.last_write() {
                ui.separator();
                text(ui, format!("Last write  0x{last:0digits$X}"), 12.0, MINT);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::Point;
    use crate::rom::RomImage;
    use std::sync::Arc;

    #[test]
    fn viewer_jumps_to_an_address_in_a_large_compressed_rom() {
        let ctx = Context::default();
        let mut node = Node::new(Kind::Rom, Point(0, 0), "Firmware");
        node.address_bits = 24;
        node.bits = 8;
        node.rom = Some(Arc::new(RomImage::from_text("16777215*0,5a").unwrap()));
        let len = 1 << node.address_bits;
        assert_eq!(address("  $FFFFFF ", len), Some(len - 1));
        assert_eq!(address("0x1000000", len), None);
        assert_eq!(address("garbage", len), None);

        let mut viewer = Viewer::new(1, 0, 0, node.address_bits);
        let mut labels = Vec::new();
        for _ in 0..3 {
            viewer.select(len - 1, 6, true);
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 800.0))),
                    ..Default::default()
                },
                |_| assert!(viewer.show(&ctx, &node, None, true)),
            );
            output.textures_delta.clear();
            labels.extend(
                output
                    .shapes
                    .into_iter()
                    .filter_map(|shape| match shape.shape {
                        egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                        _ => None,
                    }),
            );
        }
        assert!(labels.iter().any(|text| text == "0xFFFFF0"), "{labels:?}");
        assert!(labels.iter().any(|text| text == "5A"));
        assert!(labels.iter().any(|text| text == "...............Z"));
        assert!(labels.iter().any(|text| text == "0xFFFFFF"));
        assert!(labels.iter().any(|text| text == "0x5A"));
    }
}
