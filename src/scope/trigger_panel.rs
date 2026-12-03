use crate::widgets::QuantityProperty as _;
use super::{
    Capture,
    acquisition::{Edge, Mode, Trigger},
};
use crate::{
    render::paint::{MINT, MINT_BG, MUTED},
    runtime::MAX_HISTORY_LENGTH,
    widgets::{
        CONTROL_NUMBER, CONTROL_PADDING, Property, SettingsWindow, segments, settings_group,
        settings_window,
    },
};
use eframe::egui::{self, Align, Context, Id, Layout, Rect, RichText, Stroke, Ui, pos2};

const WIDTH: f32 = 310.0;

pub(super) fn show<T: Capture>(
    ctx: &Context,
    id: Id,
    anchor: Rect,
    open: &mut bool,
    trigger: &mut Trigger,
    live: &T,
    armed: bool,
) -> bool {
    let bounds = ctx.content_rect();
    let x = (anchor.right() - WIDTH).clamp(
        bounds.left(),
        (bounds.right() - WIDTH - 20.0).max(bounds.left()),
    );
    let y = (anchor.top() - 400.0).max(bounds.top() + 40.0);
    settings_window(
        ctx,
        SettingsWindow {
            id,
            title: "Trigger settings",
            default_pos: pos2(x, y),
            width: WIDTH,
        },
        open,
        |_| (),
        |ui| form(ui, trigger, live, armed),
    )
    .is_some_and(|(_, rearm)| rearm)
}

fn form<T: Capture>(ui: &mut Ui, trigger: &mut Trigger, live: &T, armed: bool) -> bool {
    settings_group(ui, "Acquisition", |ui| {
        let modes = [
            (Mode::Live, Mode::Live.label(), "Scroll continuously"),
            (
                Mode::Auto,
                Mode::Auto.label(),
                "Use triggers when available and scroll while waiting",
            ),
            (
                Mode::Normal,
                Mode::Normal.label(),
                "Hold the last triggered sweep",
            ),
            (
                Mode::Single,
                Mode::Single.label(),
                "Capture one new sweep after arming",
            ),
        ];
        segments(ui, &mut trigger.mode, &modes);
    });

    let sources: Vec<_> = live
        .channels()
        .filter(|(channel, _)| live.trigger_unit(*channel).is_some())
        .collect();
    if !sources
        .iter()
        .any(|(channel, _)| *channel == trigger.channel)
        && let Some((channel, _)) = sources.first()
    {
        trigger.set_channel(*channel);
    }

    let active = trigger.mode != Mode::Live;
    ui.add_enabled_ui(active, |ui| {
        settings_group(ui, "Edge trigger", |ui| {
            let mut channel = trigger.channel;
            Property::settings("Source")
                .placeholder("Add a signal")
                .choice(ui, &mut channel, sources.iter().copied());
            trigger.set_channel(channel);
            Property::settings("Slope").segments(
                ui,
                &mut trigger.edge,
                &[
                    (Edge::Rising, "Rising", "Trigger on a rising edge"),
                    (Edge::Falling, "Falling", "Trigger on a falling edge"),
                    (Edge::Either, "Either", "Trigger on either edge"),
                ],
            );
            if let Some(unit) = live
                .trigger_unit(trigger.channel)
                .filter(|unit| !unit.is_empty())
            {
                Property::settings("Level").hover("Trigger level").quantity(
                    ui,
                    &mut trigger.level,
                    unit,
                    f64::NEG_INFINITY..=f64::INFINITY,
                    0.01,
                );
                Property::settings("Hysteresis")
                    .hover("Trigger hysteresis")
                    .quantity(ui, &mut trigger.hysteresis, unit, 0.0..=1e6, 0.01);
            }
        });

        settings_group(ui, "Time window", |ui| {
            let choices: &[usize] = if T::SUPPORTS_VCD {
                &[
                    4,
                    8,
                    16,
                    32,
                    64,
                    96,
                    128,
                    256,
                    512,
                    1024,
                    MAX_HISTORY_LENGTH,
                ]
            } else {
                &[64, 128, 256, 512, 1024, 1536]
            };
            let mut samples = if trigger.samples == 0 {
                T::DEFAULT_SWEEP
            } else {
                trigger.samples
            };
            let placeholder = format!("{samples} samples");
            if Property::settings("Record length")
                .placeholder(&placeholder)
                .choice(
                    ui,
                    &mut samples,
                    choices
                        .iter()
                        .filter(|&&samples| samples <= live.capacity())
                        .map(|&samples| (samples, format!("{samples} samples"))),
                )
            {
                trigger.samples = samples;
            }
            Property::settings("Pre-trigger").show(ui, |ui| {
                const READOUT: f32 = 36.0;
                let spacing = ui.spacing().item_spacing.x;
                ui.spacing_mut().slider_width =
                    (ui.available_width() - READOUT - spacing).max(44.0);
                ui.add(egui::Slider::new(&mut trigger.pretrigger, 0..=90).show_value(false))
                    .on_hover_text("Share of the record before the trigger");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(CONTROL_PADDING);
                    ui.label(
                        RichText::new(format!("{}%", trigger.pretrigger))
                            .monospace()
                            .size(CONTROL_NUMBER),
                    );
                });
            });
            Property::settings("Holdoff")
                .hover("Trigger holdoff")
                .quantity(ui, &mut trigger.holdoff_ms, "ms", 0.0..=60_000.0, 0.1);
        });
    });

    if trigger.mode == Mode::Single {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(if armed {
                    "Waiting for an edge"
                } else {
                    "Sweep captured"
                })
                .size(11.5)
                .color(MUTED),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled(
                    !sources.is_empty(),
                    egui::Button::new(RichText::new("Arm trigger").color(MINT))
                        .fill(MINT_BG)
                        .stroke(Stroke::new(1.0, MINT.gamma_multiply(0.4))),
                )
                .clicked()
            })
            .inner
        })
        .inner
    } else {
        false
    }
}
