//! Shared palette and text drawing.
use egui::{Align2, Color32, FontId, Painter, Pos2};

macro_rules! palette {
    ($($token:ident, $name:literal, $color:expr;)+) => {
        $(pub const $token: Color32 = $color;)+

        pub const PALETTE: &[(&str, Color32)] = &[$(($name, $token)),+];
    };
}

const fn rgb([red, green, blue]: [u8; 3]) -> Color32 {
    Color32::from_rgb(red, green, blue)
}

const fn chrome(blue: [u8; 3], neutral: [u8; 3]) -> Color32 {
    rgb(if cfg!(feature = "neutral-palette") {
        neutral
    } else {
        blue
    })
}

palette! {
    BG, "Background", chrome([13, 19, 29], [18, 18, 20]);
    PANEL, "Panel", chrome([20, 28, 41], [24, 24, 27]);
    TOP, "Toolbar", chrome([18, 25, 37], [22, 22, 25]);
    SURFACE, "Surface", chrome([24, 35, 50], [32, 32, 36]);
    BORDER, "Border", chrome([43, 57, 76], [53, 53, 58]);
    TEXT, "Text", chrome([234, 240, 250], [235, 235, 238]);
    MUTED, "Muted", chrome([155, 173, 198], [164, 164, 173]);
    DIM, "Dim", chrome([111, 132, 161], [117, 117, 128]);
    MINT, "Mint", rgb([93, 229, 190]);
    MINT_BG, "Selection fill", chrome([24, 59, 56], [29, 52, 48]);
    BLUE, "Blue", rgb([107, 153, 221]);
    ORANGE, "Warning", rgb([244, 186, 107]);
    RED, "Error", rgb([243, 125, 140]);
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
