//! Compact component symbols for the library.
use super::digital::pull_symbol;
use super::{BLUE, MINT, SURFACE, mono};
use crate::analog::Part as AnalogPart;
use crate::circuit::Kind;
use eframe::egui::{Align2, Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, vec2};

use logicraft_ui::icons::{Icon, icon};

mod library_icons;

pub(crate) fn component_icon(p: &Painter, center: Pos2, kind: Kind, color: Color32) {
    let s = Stroke::new(1.2, color);
    let at = |x, y| center + vec2(x, y);
    let frame = |size: Vec2, rounding: f32, kind: StrokeKind| {
        p.rect_stroke(Rect::from_center_size(center, size), rounding, s, kind);
    };
    let line = |points: &[(f32, f32)]| {
        p.add(Shape::line(
            points.iter().map(|&(x, y)| at(x, y)).collect(),
            s,
        ));
    };
    match kind {
        Kind::Analog(part) => library_icons::analog(p, center, part, color),
        Kind::Clock => icon(p, center, 18.0, color, Icon::Scope),
        Kind::ResetButton => icon(p, center, 18.0, color, Icon::Reset),
        Kind::Button => {
            frame(vec2(17.0, 12.0), 2.0, StrokeKind::Inside);
            p.circle_stroke(center, 3.1, s);
        }
        Kind::Input | Kind::Output => {
            frame(vec2(13.0, 10.0), 2.0, StrokeKind::Middle);
            let direction = if kind == Kind::Input { 1.0 } else { -1.0 };
            line(&[(6.5 * direction, 0.0), (9.0 * direction, 0.0)]);
            p.circle_filled(center, 1.7, color);
        }
        Kind::PullUp | Kind::PullDown => {
            let pin_y = if kind == Kind::PullUp { 9.0 } else { -9.0 };
            pull_symbol(
                p,
                kind,
                |x, y| at(x as f32 * 0.55, pin_y + y as f32 * 0.34),
                s,
            );
        }
        Kind::Buffer => line(&[(-6., -6.), (6., 0.), (-6., 6.), (-6., -6.)]),
        Kind::DelayedBuffer => {
            line(&[(-5., -7.), (7., -2.), (-5., 3.), (-5., -7.)]);
            line(&[(-8., 7.), (-5., 7.), (-5., 4.), (-2., 4.)]);
        }
        Kind::Ground => {
            line(&[(0., -7.), (0., 0.)]);
            for (y, width) in [(0., 6.), (3., 4.), (6., 2.)] {
                line(&[(-width, y), (width, y)]);
            }
        }
        Kind::Power => {
            line(&[(0., 7.), (0., -6.)]);
            line(&[(-5., -1.), (0., -6.), (5., -1.)]);
        }
        Kind::DipSwitch | Kind::LedArray => {
            frame(vec2(18., 13.), 2., StrokeKind::Middle);
            for (i, x) in [-5.2, 0., 5.2].into_iter().enumerate() {
                if kind == Kind::DipSwitch {
                    line(&[(x, -4.), (x, 4.)]);
                    p.rect_filled(
                        Rect::from_center_size(
                            at(x, if i == 1 { -2. } else { 2. }),
                            vec2(3.5, 3.5),
                        ),
                        0.8,
                        color,
                    );
                } else {
                    p.rect_filled(Rect::from_center_size(at(x, 0.), vec2(3., 7.)), 0.9, color);
                }
            }
        }
        Kind::Speaker => icon(p, center, 18.0, color, Icon::Speaker),
        Kind::Terminal | Kind::Keyboard | Kind::DigitKeypad => {
            let size = match kind {
                Kind::Keyboard => vec2(20., 12.),
                Kind::DigitKeypad => vec2(13., 16.),
                _ => vec2(17., 13.),
            };
            frame(size, 2.0, StrokeKind::Inside);
            match kind {
                Kind::Terminal => {
                    line(&[(-5., -3.), (-1., 0.), (-5., 3.)]);
                    line(&[(1., 3.), (5., 3.)]);
                }
                Kind::Keyboard => {
                    for y in [-2.8, 0.] {
                        for x in [-6., -3., 0., 3., 6.] {
                            p.rect_filled(
                                Rect::from_center_size(at(x, y), vec2(1.7, 1.3)),
                                0.3,
                                color,
                            );
                        }
                    }
                    line(&[(-4., 3.), (4., 3.)]);
                }
                _ => {
                    for y in [-4.8, -1.6, 1.6, 4.8] {
                        for x in [-3.4, 0.0, 3.4] {
                            p.circle_filled(at(x, y), 0.8, color);
                        }
                    }
                }
            }
        }
        Kind::MatrixDisplay => {
            frame(vec2(17.0, 14.0), 2.0, StrokeKind::Inside);
            for (x, y) in [(-4.0, -3.0), (0.0, 0.0), (4.0, 3.0), (4.0, -3.0)] {
                p.rect_filled(
                    Rect::from_center_size(at(x, y), Vec2::splat(2.2)),
                    0.0,
                    color,
                );
            }
        }
        Kind::RgbLed => {
            for (x, tint) in [(-5.0, Color32::LIGHT_RED), (0.0, MINT), (5.0, BLUE)] {
                p.circle_filled(at(x, 0.0), 3.0, tint);
            }
        }
        Kind::LightBulb => {
            p.circle_stroke(at(0., 0.), 6.0, s);
            line(&[(-4., -4.), (4., 4.)]);
            line(&[(-4., 4.), (4., -4.)]);
        }
        Kind::DiodeForward | Kind::DiodeBackward => {
            let dir = if kind == Kind::DiodeForward {
                1.0
            } else {
                -1.0
            };
            line(&[(-8.0 * dir, 0.), (-4.0 * dir, 0.)]);
            line(&[
                (-4.0 * dir, -5.),
                (-4.0 * dir, 5.),
                (4.0 * dir, 0.),
                (-4.0 * dir, -5.),
            ]);
            line(&[(4.0 * dir, -5.), (4.0 * dir, 5.)]);
            line(&[(4.0 * dir, 0.), (8.0 * dir, 0.)]);
        }
        Kind::Fuse => {
            line(&[(-9., 0.), (9., 0.)]);
            p.rect_stroke(
                Rect::from_two_pos(at(-5., -3.), at(5., 3.)),
                1.0,
                s,
                StrokeKind::Middle,
            );
        }
        Kind::NoConnect => {
            line(&[(-5., -5.), (5., 5.)]);
            line(&[(-5., 5.), (5., -5.)]);
        }
        Kind::PolarityLed => {
            line(&[
                (-9., 0.),
                (-5., 0.),
                (-5., -4.),
                (3., 0.),
                (-5., 4.),
                (-5., 0.),
            ]);
            line(&[(3., -4.), (3., 4.)]);
            line(&[(3., 0.), (9., 0.)]);
            line(&[(1., -5.), (4., -8.)]);
            line(&[(5., -4.), (8., -7.)]);
        }
        Kind::Led => {
            p.circle_stroke(at(-1., 1.), 5.0, s);
            p.circle_filled(at(-1., 1.), 2.1, color);
            line(&[(4., -3.), (7., -6.)]);
            line(&[(6., 0.), (9., -2.)]);
        }
        Kind::Probe => {
            line(&[
                (-8., 6.),
                (-4., 2.),
                (-1., 2.),
                (6., -5.),
                (3., -8.),
                (-4., -1.),
                (-4., 2.),
            ]);
            p.circle_filled(at(-8., 6.), 1.3, color);
        }
        Kind::SevenSegment | Kind::HexDisplay | Kind::SixteenSegment => {
            let segments: &[&[(f32, f32)]] = &[
                &[(-3., -6.), (3., -6.)],
                &[(5., -5.), (5., -1.)],
                &[(5., 1.), (5., 5.)],
                &[(-3., 6.), (3., 6.)],
                &[(-5., 1.), (-5., 5.)],
                &[(-5., -5.), (-5., -1.)],
                &[(-3., 0.), (3., 0.)],
            ];
            for (index, points) in segments.iter().enumerate() {
                if kind != Kind::HexDisplay || index != 3 {
                    line(points);
                }
            }
            if kind == Kind::SixteenSegment {
                line(&[(-3., -4.), (3., 4.)]);
                line(&[(3., -4.), (-3., 4.)]);
            }
            if kind == Kind::HexDisplay {
                p.circle_filled(at(8., 6.), 1.1, color);
            }
        }
        Kind::Mux | Kind::Demux => {
            let direction = if kind == Kind::Mux { 1.0 } else { -1.0 };
            line(&[
                (-6. * direction, -7.),
                (6. * direction, -3.),
                (6. * direction, 3.),
                (-6. * direction, 7.),
                (-6. * direction, -7.),
            ]);
            line(&[(-9. * direction, -4.), (-6. * direction, -4.)]);
            line(&[(-9. * direction, 4.), (-6. * direction, 4.)]);
            line(&[(6. * direction, 0.), (9. * direction, 0.)]);
        }
        Kind::Not => {
            line(&[(-6., -6.), (5., 0.), (-6., 6.), (-6., -6.)]);
            p.circle_stroke(at(7., 0.), 1.8, s);
        }
        Kind::And | Kind::Nand => {
            line(&[
                (-6., -6.),
                (-1., -6.),
                (3., -5.),
                (6., -2.),
                (6., 2.),
                (3., 5.),
                (-1., 6.),
                (-6., 6.),
                (-6., -6.),
            ]);
            if kind.inverted() {
                p.circle_stroke(at(8., 0.), 1.8, s);
            }
        }
        Kind::Or | Kind::Xor | Kind::Nor | Kind::Xnor => {
            line(&[
                (-6., -6.),
                (-1., -6.),
                (3., -4.),
                (6., 0.),
                (3., 4.),
                (-1., 6.),
                (-6., 6.),
                (-4., 2.),
                (-4., -2.),
                (-6., -6.),
            ]);
            if matches!(kind, Kind::Xor | Kind::Xnor) {
                line(&[(-8., -6.), (-6., -2.), (-6., 2.), (-8., 6.)]);
            }
            if kind.inverted() {
                p.circle_stroke(at(8., 0.), 1.8, s);
            }
        }
        Kind::SdCard => {
            line(&[
                (-5.0, -8.0),
                (2.0, -8.0),
                (6.0, -4.0),
                (6.0, 7.0),
                (-5.0, 7.0),
                (-5.0, -8.0),
            ]);
            for x in [-2.0, 0.0, 2.0] {
                line(&[(x, -5.0), (x, -2.0)]);
            }
        }
        Kind::Splitter => {
            line(&[(-10., 0.), (-4., 0.), (3., -6.), (9., -6.)]);
            line(&[(-4., 0.), (9., 0.)]);
            line(&[(-4., 0.), (3., 6.), (9., 6.)]);
        }
        Kind::Tunnel => {
            line(&[(-10., 0.), (-5., 0.)]);
            line(&[
                (-5., -5.),
                (2., -5.),
                (8., 0.),
                (2., 5.),
                (-5., 5.),
                (-5., -5.),
            ]);
        }
        Kind::Driver => {
            line(&[(-6., -6.), (7., 0.), (-6., 6.), (-6., -6.)]);
            line(&[(-1., 8.), (-1., 4.)]);
        }
        Kind::Subcircuit => {
            frame(vec2(13., 15.), 2., StrokeKind::Inside);
            for y in [-4., 0., 4.] {
                line(&[(-10., y), (-6., y)]);
                line(&[(6., y), (10., y)]);
            }
            line(&[(-2., -6.), (0., -4.), (2., -6.)]);
        }
        Kind::Note => {
            line(&[
                (-6., -7.),
                (1., -7.),
                (6., -2.),
                (6., 7.),
                (-6., 7.),
                (-6., -7.),
            ]);
            line(&[(1., -7.), (1., -2.), (6., -2.)]);
            line(&[(-3., 0.), (3., 0.)]);
            line(&[(-3., 3.), (3., 3.)]);
        }
        Kind::Rectangle => {
            frame(vec2(16., 11.), 0., StrokeKind::Inside);
            for (x, y) in [(-8., -5.5), (8., 5.5)] {
                p.rect_filled(
                    Rect::from_center_size(at(x, y), Vec2::splat(2.7)),
                    0.5,
                    color,
                );
            }
        }
        _ => {
            frame(vec2(15.0, 13.0), 2.0, StrokeKind::Middle);
            let glyph = match kind {
                Kind::Constant => "01",
                Kind::Dff => "D",
                Kind::DffAsync => "DS",
                Kind::Register => "R",
                Kind::ShiftRegister => "R›",
                Kind::RegisterBank => "RF",
                Kind::PriorityEncoder => "PE",
                Kind::PinPriorityEncoder => "Pn",
                Kind::Divide => "÷",
                Kind::DigitalDivide => "q:r",
                Kind::Sram => "RAM",
                Kind::DLatch => "DL",
                Kind::SrLatch => "SR",
                Kind::JkFlipFlop => "JK",
                Kind::TFlipFlop => "T",
                Kind::Eeprom => "EEP",
                Kind::BusTransceiver => "D↔",
                Kind::PowerCheck => "P✓",
                Kind::ParallelTerminal => "TTY",
                Kind::Add => "+",
                Kind::Subtract => "−",
                Kind::Multiply => "×",
                Kind::Compare => "≷",
                Kind::Negate => "±",
                Kind::BitCount => "Σ",
                Kind::BitExtend => "±8",
                Kind::BitSelect => "[i]",
                Kind::Shift => "≫",
                Kind::Counter => "#",
                Kind::CounterPreset => "#↓",
                Kind::Rom => "ROM",
                Kind::RomDual => "2R",
                Kind::LookupTable => "LUT",
                Kind::StartupReset => "RST",
                Kind::PropagationDelay => "Δt",
                Kind::RamBlock => "BR",
                Kind::RamAsync => "AR",
                Kind::RamDualAccess => "2A",
                Kind::RamDual => "RW",
                Kind::RamSingle => "IO",
                Kind::RamSelected => "CS",
                Kind::Prng => "RNG",
                Kind::SrFlipFlop => "SR↑",
                Kind::JkAsync => "JK+",
                Kind::Mos6502 => "65",
                Kind::Decoder => "1:n",
                Kind::Test => "✓",
                _ => "T",
            };
            let size = if glyph.chars().count() > 2 { 7.0 } else { 9.0 };
            mono(p, center, Align2::CENTER_CENTER, glyph, size, color);
        }
    }
}
