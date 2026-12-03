//! The editor's keyboard reference, shared with the MCP shortcut list.
use super::{
    BG, BORDER, Context, FontId, Frame, Margin, Rect, RichText, SURFACE, Sense, Stroke, StrokeKind,
    TEXT, Ui, egui, pos2, vec2,
};
use crate::widgets::{CONTROL_RADIUS, SettingsWindow, settings_window};
use std::borrow::Cow;
use std::sync::Arc;

const TITLE: &str = "Keyboard shortcuts";
const KEY_HEIGHT: f32 = 19.0;
const KEY_PADDING: f32 = 5.0;
const KEY_GAP: f32 = 4.0;
const ROW_GAP: f32 = 3.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Canvas,
    Editing,
    Simulation,
    Workspace,
}

use Group::{Canvas, Editing, Simulation, Workspace};

const SHORTCUTS: &[(Group, &str, &str)] = &[
    (Canvas, "Select", "V"),
    (
        Canvas,
        "Select a region / add to selection",
        "Drag / Shift+drag",
    ),
    (Canvas, "Toggle one item in the selection", "Shift+click"),
    (Editing, "Nudge selection", "Arrow keys"),
    (Canvas, "Wire", "W"),
    (Canvas, "Pan", "H"),
    (Canvas, "Rotate / reverse", "R / Shift+R"),
    (Canvas, "Flip wire bend", "F"),
    (Canvas, "Cancel the current tool", "Esc"),
    (Editing, "Delete selection", "Delete / Backspace"),
    (Simulation, "Run or pause", "Space"),
    (Simulation, "Step all clocks", "."),
    (Simulation, "Pulse selected or only clock", "C"),
    (Simulation, "Scope", "F6"),
    (Simulation, "Truth table", "F9"),
    (Workspace, "Fit to circuit", "0"),
    (Workspace, "Zoom in / out", "{cmd}+ / {cmd}−"),
    (Workspace, "Find component", "{cmd}F"),
    (Editing, "Select all", "{cmd}A"),
    (Editing, "Cut / copy / paste", "{cmd}X / {cmd}C / {cmd}V"),
    (Editing, "Duplicate selection", "{cmd}D"),
    (Editing, "Undo / redo", "{cmd}Z / {cmd}Shift+Z"),
    (Workspace, "Duplicate view", "{cmd}T"),
    (Workspace, "Close view", "{cmd}W"),
    (Workspace, "New circuit", "{cmd}N"),
    (Workspace, "Open circuit", "{cmd}O"),
    (Workspace, "Save circuit", "{cmd}S"),
    (Workspace, "Save as", "{cmd}Shift+S"),
];

fn platform_keys(keys: &'static str) -> Cow<'static, str> {
    if keys.contains("{cmd}") {
        let command = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl+"
        };
        Cow::Owned(keys.replace("{cmd}", command))
    } else {
        Cow::Borrowed(keys)
    }
}

pub(super) fn keyboard_shortcuts() -> impl Iterator<Item = (&'static str, Cow<'static, str>)> {
    SHORTCUTS
        .iter()
        .map(|&(_, action, keys)| (action, platform_keys(keys)))
}

pub(super) fn open(ctx: &Context) {
    let id = egui::Id::new(TITLE);
    ctx.data_mut(|data| data.insert_temp(id, true));
    ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, id));
    ctx.request_repaint();
}

pub(super) fn show(ctx: &Context) {
    let id = egui::Id::new(TITLE);
    let mut open = ctx.data(|data| data.get_temp::<bool>(id)).unwrap_or(false);
    if !open {
        return;
    }
    let screen = ctx.content_rect();
    let width = (screen.width() - 42.0).clamp(1.0, 736.0);
    let height = (screen.height() - 110.0).max(1.0);
    let position = pos2(screen.center().x - width / 2.0 - 12.0, screen.top() + 38.0);
    settings_window(
        ctx,
        SettingsWindow {
            id,
            title: TITLE,
            default_pos: position,
            width,
        },
        &mut open,
        |_| {},
        |ui| {
            egui::ScrollArea::vertical()
                .max_height(height)
                // Fit the contents up to the screen limit, even on the window's first layout.
                .min_scrolled_height(height)
                .show(ui, reference);
        },
    );
    if !open {
        ctx.data_mut(|data| data.remove::<bool>(id));
    }
}

struct ReferenceRow {
    group: Group,
    action: &'static str,
    keys: Cow<'static, str>,
    chords: Vec<Arc<egui::Galley>>,
    keys_width: f32,
}

fn reference(ui: &mut Ui) {
    let rows: Vec<_> = SHORTCUTS
        .iter()
        .map(|&(group, action, keys)| {
            let keys = platform_keys(keys);
            let chords: Vec<_> = keys
                .split(" / ")
                .map(|chord| {
                    ui.painter()
                        .layout_no_wrap(chord.to_owned(), FontId::monospace(11.5), TEXT)
                })
                .collect();
            let keys_width = chords
                .iter()
                .map(|chord| chord.size().x + 2.0 * KEY_PADDING)
                .sum::<f32>()
                + KEY_GAP * chords.len().saturating_sub(1) as f32;
            ReferenceRow {
                group,
                action,
                keys,
                chords,
                keys_width,
            }
        })
        .collect();
    let key_column = rows.iter().map(|row| row.keys_width).fold(0.0, f32::max);
    ui.spacing_mut().item_spacing = vec2(12.0, 10.0);
    if ui.available_width() >= 570.0 {
        for pair in [[Canvas, Workspace], [Editing, Simulation]] {
            let min_rows = pair
                .into_iter()
                .map(|group| rows.iter().filter(|row| row.group == group).count())
                .max()
                .unwrap_or(0);
            ui.columns_const(|[left, right]| {
                group_card(left, &rows, pair[0], key_column, min_rows);
                group_card(right, &rows, pair[1], key_column, min_rows);
            });
        }
    } else {
        for group in [Canvas, Editing, Simulation, Workspace] {
            group_card(ui, &rows, group, key_column, 0);
        }
    }
}

fn group_card(ui: &mut Ui, rows: &[ReferenceRow], group: Group, key_column: f32, min_rows: usize) {
    let title = match group {
        Canvas => "Canvas",
        Editing => "Editing",
        Simulation => "Simulation & analysis",
        Workspace => "Views & files",
    };
    Frame::NONE
        .fill(BG)
        .corner_radius(CONTROL_RADIUS)
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = ROW_GAP;
            ui.label(RichText::new(title).size(12.5).strong());
            ui.add_space(4.0);
            let mut count = 0;
            for row in rows.iter().filter(|row| row.group == group) {
                shortcut_row(ui, row, key_column);
                count += 1;
            }
            if count < min_rows {
                ui.add_space((min_rows - count) as f32 * (KEY_HEIGHT + ROW_GAP) - ROW_GAP);
            }
        });
}

// O(L) time and space to lay out and paint L characters in the action and key chords.
fn shortcut_row(ui: &mut Ui, entry: &ReferenceRow, key_column: f32) {
    let width = ui.available_width();
    let label_width = width - key_column - 12.0;
    let stacked = label_width < 90.0;
    let label = ui.painter().layout(
        entry.action.into(),
        FontId::proportional(12.5),
        TEXT,
        if stacked { width } else { label_width },
    );
    let height = if stacked {
        label.size().y + KEY_GAP + KEY_HEIGHT
    } else {
        label.size().y.max(KEY_HEIGHT)
    };
    let (row, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(row));
    let label_top = if stacked {
        row.top()
    } else {
        row.center().y - label.size().y / 2.0
    };
    painter.galley(pos2(row.left(), label_top), label, TEXT);
    let mut left = if stacked {
        row.left()
    } else {
        row.right() - key_column
    };
    let top = if stacked {
        row.bottom() - KEY_HEIGHT
    } else {
        row.center().y - KEY_HEIGHT / 2.0
    };
    for chord in &entry.chords {
        let cap = Rect::from_min_size(
            pos2(left, top),
            vec2(chord.size().x + 2.0 * KEY_PADDING, KEY_HEIGHT),
        );
        painter.rect(
            cap,
            CONTROL_RADIUS.saturating_sub(2),
            SURFACE,
            Stroke::new(1.0, BORDER),
            StrokeKind::Inside,
        );
        painter.galley(cap.center() - chord.size() / 2.0, Arc::clone(chord), TEXT);
        left = cap.right() + KEY_GAP;
    }
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Label,
            true,
            format!("{}, {}", entry.action, entry.keys),
        )
    });
}
