//! Scrollable table rendering shared by analysis panels and the reference.
use super::panel_rows;
use crate::render::paint::{BLUE, MINT, signal_color};
use crate::sim::TruthTable;
use eframe::egui::{self, Align, FontId, Rect, RichText, Sense, Ui, pos2, vec2};
use std::sync::Arc;

struct TruthColumn {
    heading: Arc<egui::Galley>,
    left: f32,
    right: f32,
}

impl TruthColumn {
    fn cell(&self, row: Rect) -> Rect {
        Rect::from_min_max(
            pos2(row.left() + self.left + 4.0, row.top()),
            pos2(row.left() + self.right - 4.0, row.bottom()),
        )
    }
}

// For C columns, R visible rows, V visible columns and L laid-out text
// characters, O(C + R × V + L) time and O(C + L) space for layouts.
pub(crate) fn truth_table(ui: &mut Ui, table: &TruthTable) {
    let heading_font = FontId::proportional(13.0);
    let cell_font = FontId::monospace(13.0);
    let display_chars = table.display_chars();
    let (columns, width, heading_height, row_height) = ui.fonts_mut(|fonts| {
        let glyph = fonts.glyph_width(&cell_font, '0');
        let row_height = fonts.row_height(&cell_font).ceil();
        let mut heading_height = row_height;
        let mut width = 0.0;
        let columns: Vec<_> = table
            .inputs
            .iter()
            .map(|name| (name, BLUE))
            .chain(table.outputs.iter().map(|name| (name, MINT)))
            .zip(display_chars)
            .map(|((name, color), &chars)| {
                let heading = fonts.layout_no_wrap(name.clone(), heading_font.clone(), color);
                heading_height = heading_height.max(heading.size().y.ceil());
                let left = width;
                width += (heading.size().x.max(chars as f32 * glyph).ceil() + 8.0).max(51.0);
                TruthColumn {
                    heading,
                    left,
                    right: width,
                }
            })
            .collect();
        (columns, width, heading_height, row_height)
    });
    egui::ScrollArea::both()
        .id_salt("truth rows")
        .show(ui, |ui| {
            let (heading, _) = ui.allocate_exact_size(vec2(width, heading_height), Sense::hover());
            let clip = ui.clip_rect().translate(-heading.left_top().to_vec2());
            let first = columns.partition_point(|column| column.right <= clip.left());
            let last = columns
                .partition_point(|column| column.left < clip.right())
                .max(first);
            let visible = &columns[first..last];
            if ui.is_rect_visible(heading) {
                ui.skip_ahead_auto_ids(first);
                for column in visible {
                    ui.place(
                        column.cell(heading),
                        egui::Label::new(Arc::clone(&column.heading)),
                    );
                }
            }
            panel_rows(
                ui,
                "truth values",
                table.rows.len(),
                row_height,
                |ui, index| {
                    let (row, _) = ui.allocate_exact_size(vec2(width, row_height), Sense::hover());
                    if index % 2 == 0 {
                        ui.painter()
                            .rect_filled(row, 0.0, ui.visuals().faint_bg_color);
                    }
                    let (inputs, outputs) = &table.rows[index];
                    ui.skip_ahead_auto_ids(first);
                    for (column, &signal) in
                        visible.iter().zip(inputs.iter().chain(outputs).skip(first))
                    {
                        let text = RichText::new(signal.display())
                            .font(cell_font.clone())
                            .color(signal_color(signal));
                        ui.place(
                            column.cell(row),
                            egui::Label::new(text).extend().halign(Align::Min),
                        );
                    }
                },
            );
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::circuit::{Circuit, Kind, Node, Point};
    use eframe::egui::{Context, Pos2};

    #[test]
    fn truth_table_scrolls_in_both_directions_to_the_last_cell() {
        let at = Point(0, 0);
        let mut input = Node::new(Kind::Input, at, "Bus input");
        input.bits = 10;
        let mut circuit = Circuit::default();
        circuit.nodes.push(input);
        for number in 0..16 {
            let mut output = Node::new(Kind::Output, at, format!("Result {number:02}"));
            output.bits = 10;
            circuit.nodes.push(output);
        }
        let table = TruthTable::analyze(&circuit).unwrap();
        assert_eq!(table.rows.len(), 1024);
        let ctx = Context::default();
        let frame = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(250.0, 220.0))),
                    events,
                    ..Default::default()
                },
                |ui| truth_table(ui, &table),
            );
            output.textures_delta.clear();
            output
        };
        // Scrolls the content by `distance` with the pointer over the table,
        // then draws frames until the scroll animation has settled.
        let render = |distance: Option<egui::Vec2>| {
            let Some(distance) = distance else {
                return frame(Vec::new());
            };
            frame(vec![
                egui::Event::PointerMoved(Pos2::new(125.0, 110.0)),
                egui::Event::MouseWheel {
                    source: egui::MouseWheelSource::Unknown,
                    unit: egui::MouseWheelUnit::Point,
                    delta: -distance,
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                },
            ]);
            let mut settled = frame(Vec::new());
            for _ in 0..600 {
                if !ctx.has_requested_repaint() {
                    break;
                }
                settled = frame(Vec::new());
            }
            settled
        };
        let contains = |frame: &egui::FullOutput, value| {
            frame.shapes.iter().any(|entry| {
                matches!(&entry.shape, egui::Shape::Text(text) if text.galley.text() == value)
            })
        };
        let first = render(None);
        assert!(contains(&first, "Bus input"));
        assert!(contains(&first, "0x000"));
        assert!(!contains(&first, "Result 15"));
        assert!(!contains(&first, "0x3FF"));

        render(Some(vec2(2000.0, 0.0)));
        let right = render(None);
        assert!(contains(&right, "Result 15"));
        assert!(!contains(&right, "Bus input"));

        render(Some(vec2(2000.0, 40_000.0)));
        let bottom = render(None);
        assert!(contains(&bottom, "0x3FF"));
        assert!(!contains(&bottom, "0x000"));
    }
}
