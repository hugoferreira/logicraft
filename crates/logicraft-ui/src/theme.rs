//! Shared palette and text drawing.
use egui::{Align2, Color32, FontId, Painter, Pos2};

macro_rules! palette {
    ($($token:ident, $name:literal, [$red:literal, $green:literal, $blue:literal];)+) => {
        $(pub const $token: Color32 = Color32::from_rgb($red, $green, $blue);)+

        pub const PALETTE: &[(&str, Color32)] = &[$(($name, $token)),+];
    };
}

palette! {
    BG, "Background", [13, 19, 29];
    PANEL, "Panel", [20, 28, 41];
    TOP, "Toolbar", [18, 25, 37];
    SURFACE, "Surface", [24, 35, 50];
    BORDER, "Border", [43, 57, 76];
    TEXT, "Text", [234, 240, 250];
    MUTED, "Muted", [155, 173, 198];
    DIM, "Dim", [111, 132, 161];
    MINT, "Mint", [93, 229, 190];
    MINT_BG, "Selection fill", [24, 59, 56];
    BLUE, "Blue", [107, 153, 221];
    ORANGE, "Warning", [244, 186, 107];
    RED, "Error", [243, 125, 140];
}

pub fn label(p: &Painter, pos: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
    p.text(pos, align, text, FontId::proportional(size), color);
}

pub fn one_line(
    painter: &Painter,
    value: &str,
    font: FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(value.to_owned(), font, color);
    job.wrap.max_width = width.max(1.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    painter.layout_job(job)
}
