use logicraft_formats::example_catalog::{Catalog, Library, category_name};
use crate::{
    render::paint::{self, BG, BORDER, Icon, MINT, MINT_BG, MUTED, PANEL, SURFACE, TEXT, icon},
    widgets::{section, text},
};
use eframe::egui::{
    self, Align2, Color32, Context, FontId, Frame, Margin, Pos2, Sense, Stroke, StrokeKind, Ui,
    vec2,
};
use std::collections::BTreeMap;
use std::path::Path;

pub(super) struct Browser {
    library: Library,
    catalog: Option<Catalog>,
    revision: u64,
    categories: Vec<Category>,
    matches: Option<Vec<usize>>,
    open: bool,
    query: String,
    category: Option<String>,
    error: Option<String>,
}

struct Category {
    name: String,
    label: String,
    count: usize,
}

impl Browser {
    pub(super) fn new(library: Library) -> Self {
        Self {
            library,
            catalog: None,
            revision: 0,
            categories: Vec::new(),
            matches: None,
            open: false,
            query: String::new(),
            category: None,
            error: None,
        }
    }

    pub(super) fn catalog(&self) -> Option<&Catalog> {
        self.catalog.as_ref()
    }

    pub(super) fn revision(&self) -> u64 {
        self.revision
    }

    // With E examples, C category names and at most L bytes per name,
    // grouping costs O(E * (1 + L) * (1 + log(C + 1))) time and O(C * (1 + L)) space.
    pub(super) fn set_catalog(&mut self, catalog: Catalog) {
        let mut counts = BTreeMap::new();
        for entry in &catalog.entries {
            *counts.entry(entry.section()).or_insert(0) += 1;
        }
        self.categories = counts
            .into_iter()
            .map(|(name, count)| Category {
                name: name.to_owned(),
                label: category_name(name),
                count,
            })
            .collect();
        self.matches = None;
        if self.catalog.is_some() {
            self.revision += 1;
        }
        self.catalog = Some(catalog);
    }

    pub(super) fn discover(&mut self) -> Option<(u64, &Catalog)> {
        if self.catalog.is_none()
            && let Some(catalog) = Catalog::discover(self.library)
        {
            self.set_catalog(catalog);
        }
        self.catalog().map(|catalog| (self.revision, catalog))
    }

    pub(super) fn choose_folder(&mut self, folder: &Path) -> Result<usize, String> {
        match Catalog::choose(self.library, folder) {
            Ok(catalog) => {
                let total = catalog.entries.len();
                self.set_catalog(catalog);
                self.query.clear();
                self.category = None;
                self.error = None;
                Ok(total)
            }
            Err(error) => {
                self.error = Some(error.clone());
                Err(error)
            }
        }
    }

    pub(super) fn open(&mut self) {
        self.discover();
        self.open = true;
    }

    pub(super) fn show(&mut self, ctx: &Context) -> Option<usize> {
        if !self.open {
            return None;
        }
        let width = (ctx.content_rect().width() - 48.0).min(748.0);
        let height = (ctx.content_rect().height() - 170.0).clamp(230.0, 430.0);
        let modal = egui::Modal::new(egui::Id::new(("example browser", self.library.title())))
            .backdrop_color(Color32::from_black_alpha(155))
            .frame(
                Frame::NONE
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(12)
                    .inner_margin(Margin::same(20))
                    .shadow(ctx.global_style().visuals.window_shadow),
            )
            .show(ctx, |ui| {
                ui.set_width(width);
                self.header(ui, width);
                ui.add_space(10.0);
                ui.separator();
                ui.add_space(10.0);
                if let Some(error) = &self.error {
                    text(ui, error.as_str(), 12.0, super::ORANGE);
                    ui.add_space(5.0);
                }
                self.catalog.as_ref()?;
                self.list(ui, height)
            });
        if modal.should_close() || modal.inner.is_some() {
            self.open = false;
        }
        modal.inner
    }

    fn header(&mut self, ui: &mut Ui, width: f32) {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
        let close =
            egui::Rect::from_min_max(rect.right_top() - vec2(32.0, 0.0), rect.right_bottom());
        let folder = close.translate(vec2(-8.0, 0.0));
        let folder =
            egui::Rect::from_min_max(folder.left_top() - vec2(122.0, 0.0), folder.left_bottom());
        clipped_label(
            ui,
            rect.left_center(),
            self.library.title(),
            20.0,
            TEXT,
            folder.left() - rect.left() - 12.0,
        );
        let choose = header_button(
            ui,
            folder,
            Icon::Open,
            "Choose folder…",
            self.library.folder_hint(),
        );
        if header_button(ui, close, Icon::Close, "", "Close example library") {
            ui.close();
        }
        if choose && let Some(folder) = rfd::FileDialog::new().pick_folder() {
            let _ = self.choose_folder(&folder);
        }
        if self.catalog.is_none() {
            text(ui, self.library.folder_hint(), 12.0, MUTED);
        }
    }

    fn list(&mut self, ui: &mut Ui, height: f32) -> Option<usize> {
        let catalog = self.catalog.as_ref()?;
        let mut chosen = None;
        ui.horizontal_top(|ui| {
            let rail_width = (ui.available_width() * 0.28).min(188.0);
            let mut category_changed = false;
            Frame::NONE
                .fill(BG)
                .stroke(Stroke::new(1.0, BORDER))
                .corner_radius(8)
                .inner_margin(Margin::same(9))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(rail_width);
                        ui.set_min_height(height);
                        section(ui, "Categories");
                        ui.add_space(4.0);
                        egui::ScrollArea::vertical()
                            .max_height(height - 20.0)
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                if category_row(
                                    ui,
                                    "All examples",
                                    catalog.entries.len(),
                                    self.category.is_none(),
                                ) {
                                    category_changed = self.category.take().is_some();
                                }
                                for category in &self.categories {
                                    let active =
                                        self.category.as_deref() == Some(category.name.as_str());
                                    if category_row(ui, &category.label, category.count, active) {
                                        category_changed = !active;
                                        self.category = Some(category.name.clone());
                                    }
                                }
                            });
                    })
                });

            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                let search_changed = Frame::NONE
                    .fill(BG)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(7)
                    .inner_margin(Margin::symmetric(10, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(16.0, 23.0), Sense::hover());
                            icon(ui.painter(), rect.center(), 16.0, MUTED, Icon::Search);
                            ui.add_sized(
                                [ui.available_width(), 23.0],
                                egui::TextEdit::singleline(&mut self.query)
                                    .frame(Frame::NONE)
                                    .hint_text("Search examples or folders"),
                            )
                            .changed()
                        })
                        .inner
                    })
                    .inner;

                if category_changed || search_changed {
                    self.matches = None;
                }
                let matches = self.matches.get_or_insert_with(|| {
                    let query = self.query.to_lowercase();
                    let terms: Vec<_> = query.split_whitespace().collect();
                    catalog
                        .entries
                        .iter()
                        .enumerate()
                        .filter(|(_, entry)| {
                            self.category
                                .as_deref()
                                .is_none_or(|category| entry.section() == category)
                                && entry.matches(&terms)
                        })
                        .map(|(index, _)| index)
                        .collect()
                });
                ui.add_space(4.0);
                let count = matches.len();
                let noun = match (self.query.trim().is_empty(), count == 1) {
                    (true, true) => "example",
                    (true, false) => "examples",
                    (false, true) => "result",
                    (false, false) => "results",
                };
                text(ui, format!("{count} {noun}"), 11.5, MUTED);
                ui.add_space(4.0);

                if matches.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(58.0);
                        text(ui, "No matching examples", 15.0, TEXT);
                        text(ui, "Try another search or category.", 12.0, MUTED);
                    });
                    return;
                }

                let mut scroll = egui::ScrollArea::vertical()
                    .id_salt("example results")
                    .auto_shrink([false, false])
                    .max_height(height - 52.0);
                if category_changed || search_changed {
                    scroll = scroll.vertical_scroll_offset(0.0);
                }
                ui.spacing_mut().item_spacing.y = 3.0;
                scroll.show_rows(ui, 43.0, matches.len(), |ui, rows| {
                    for row in rows {
                        let index = matches[row];
                        let entry = &catalog.entries[index];
                        if ui.push_id(index, |ui| example_row(ui, entry)).inner {
                            chosen = Some(index);
                        }
                    }
                });
            });
        });
        chosen
    }
}

fn header_button(ui: &Ui, rect: egui::Rect, glyph: Icon, title: &str, tip: &str) -> bool {
    let response = ui.interact(rect, ui.id().with(tip), Sense::click());
    let highlighted = response.hovered() || response.has_focus();
    let painter = ui.painter();
    if highlighted {
        painter.rect_filled(rect, 6, SURFACE);
    }
    let mark = if title.is_empty() {
        rect.center()
    } else {
        rect.left_center() + vec2(13.0, 0.0)
    };
    icon(
        painter,
        mark,
        15.0,
        if highlighted { MINT } else { MUTED },
        glyph,
    );
    if !title.is_empty() {
        clipped_label(
            ui,
            mark + vec2(12.0, 0.0),
            title,
            12.5,
            TEXT,
            rect.width() - 28.0,
        );
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
    response.on_hover_text(tip).clicked()
}

fn clipped_label(ui: &Ui, position: Pos2, caption: &str, size: f32, ink: Color32, width: f32) {
    let painter = ui.painter();
    let galley = paint::one_line(
        painter,
        caption,
        FontId::proportional(size),
        ink,
        width.max(0.0),
    );
    painter.galley(position - vec2(0.0, galley.size().y / 2.0), galley, ink);
}

fn category_row(ui: &mut Ui, name: &str, count: usize, active: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 27.0), Sense::click());
    let ink = if active { MINT } else { TEXT };
    let painter = ui.painter();
    if active || response.hovered() || response.has_focus() {
        painter.rect_filled(rect, 5, if active { MINT_BG } else { SURFACE });
    }
    clipped_label(
        ui,
        rect.left_center() + vec2(8.0, 0.0),
        name,
        12.5,
        ink,
        rect.width() - 44.0,
    );
    painter.text(
        rect.right_center() - vec2(8.0, 0.0),
        Align2::RIGHT_CENTER,
        count,
        FontId::monospace(10.5),
        if active { MINT } else { MUTED },
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, active, name)
    });
    response.clicked()
}

fn example_row(ui: &mut Ui, entry: &logicraft_formats::example_catalog::Entry) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 43.0), Sense::click());
    let painter = ui.painter();
    let highlighted = response.hovered() || response.has_focus();
    painter.rect(
        rect,
        6,
        if highlighted { MINT_BG } else { SURFACE },
        Stroke::new(
            1.0,
            if highlighted {
                MINT.gamma_multiply(0.45)
            } else {
                BORDER
            },
        ),
        StrokeKind::Inside,
    );
    let badge = rect.left_center() + vec2(22.0, 0.0);
    let tint = if entry.state_machine {
        super::BLUE
    } else {
        MINT
    };
    painter.rect_filled(
        egui::Rect::from_center_size(badge, vec2(27.0, 27.0)),
        5,
        tint.gamma_multiply(0.14),
    );
    icon(
        painter,
        badge,
        14.0,
        tint,
        if entry.state_machine {
            Icon::Clock
        } else {
            Icon::Chip
        },
    );

    let title = &entry.display_title;
    let detail = &entry.display_category;
    let left = rect.left_center() + vec2(44.0, 0.0);
    clipped_label(
        ui,
        left - vec2(0.0, 7.0),
        title,
        13.0,
        TEXT,
        rect.width() - 77.0,
    );
    clipped_label(
        ui,
        left + vec2(0.0, 9.0),
        detail,
        10.5,
        MUTED,
        rect.width() - 77.0,
    );
    icon(
        painter,
        rect.right_center() - vec2(16.0, 0.0),
        12.0,
        if highlighted { MINT } else { MUTED },
        Icon::Next,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
    response
        .on_hover_text(format!("{} / {}", entry.category, entry.title))
        .clicked()
}
