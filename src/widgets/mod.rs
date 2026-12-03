//! Workbench adapters for the shared controls.
pub(crate) mod tabs;

mod quantity;
mod signals;
pub(crate) mod tables;

pub(crate) use logicraft_ui::{
    CONTROL_NUMBER, CONTROL_PADDING, CONTROL_RADIUS, Form, Property, SettingsWindow,
    analysis_toolbar, bar_button, bar_button_sized, buttons, card_frame, configure,
    control_frame_shape, divider, hint, icon_button, inspector_card, menu_field, menus, multiline,
    panel_frame, panel_rows, section, segments, settings_card, settings_group,
    settings_group_title, settings_window, text, vertical_segments, visible_rows, warning,
};

pub(crate) use quantity::QuantityProperty;
#[cfg(test)]
pub(crate) use signals::SignalColumns;
pub(crate) use signals::{
    SIGNAL_ROW_HEIGHT, SIGNAL_SECTION_GAP, SignalMarker, SignalRow, SignalValue, reading_row,
    reading_title, signal_list,
};
