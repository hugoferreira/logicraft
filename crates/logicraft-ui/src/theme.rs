//! Shared palette and text drawing.
use std::sync::{PoisonError, RwLock};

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

/// The accent of the controls: the tint of selected and accented controls,
/// the fill behind a selection, and the colour of a title on that fill. [`Accent::MINT`] unless an application
/// sets another with [`set_accent`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Accent {
    /// Marks and outlines of selected and accented controls.
    pub tint: Color32,
    /// The fill behind a selection.
    pub fill: Color32,
    /// The title of a selected segment or a primary button, drawn on
    /// `fill`. An application may set it apart from `tint`, such as white
    /// or black by its contrast with `fill`.
    pub text: Color32,
}

impl Accent {
    /// [`MINT`] over [`MINT_BG`], with titles in [`MINT`].
    pub const MINT: Self = Self {
        tint: MINT,
        fill: MINT_BG,
        text: MINT,
    };
}

impl Default for Accent {
    fn default() -> Self {
        Self::MINT
    }
}

static ACCENT: RwLock<Accent> = RwLock::new(Accent::MINT);

/// The accent the controls draw with.
pub fn accent() -> Accent {
    *ACCENT.read().unwrap_or_else(PoisonError::into_inner)
}

/// Makes `accent` the accent of every control from the next frame on.
/// [`crate::configure`] reads it too: call it again for egui's own widgets
/// to follow.
pub fn set_accent(accent: Accent) {
    *ACCENT.write().unwrap_or_else(PoisonError::into_inner) = accent;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_accent_is_mint_until_an_application_sets_another() {
        assert_eq!(Accent::default(), Accent::MINT);
        let violet = Accent {
            tint: Color32::from_rgb(191, 150, 242),
            fill: Color32::from_rgb(52, 39, 66),
            text: Color32::WHITE,
        };
        set_accent(violet);
        assert_eq!(accent(), violet);
        set_accent(Accent::MINT);
        assert_eq!(accent(), Accent::MINT);
    }
}
