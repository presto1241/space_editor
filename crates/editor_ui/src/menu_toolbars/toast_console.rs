use bevy::prelude::MessageWriter;
use bevy_egui::egui::{self, RichText};
use space_editor_core::toast::{ClearToastMessage, ToastStorage};

use crate::colors::*;

/// The warning and error counters in the top bar, and the window listing them.
#[derive(Default)]
pub struct ToastConsole {
    open: bool,
}

impl ToastConsole {
    /// Draws the list window when open, then the two counter buttons that toggle it.
    /// `window_x` is where a freshly opened window is placed horizontally.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        toasts: &ToastStorage,
        clear: &mut MessageWriter<ClearToastMessage>,
        window_x: f32,
    ) {
        if toasts.has_toasts() {
            self.window(ctx, toasts, clear, window_x);
        }

        let warnings = format!("⚠ {}", toasts.toasts_per_kind.warning.len());
        let warn_color = if toasts.has_toasts() { WARN_COLOR } else { STROKE_COLOR };
        if ui.button(RichText::new(warnings).color(warn_color)).clicked() {
            self.open = !self.open;
        }

        let errors = format!("🚫 {}", toasts.toasts_per_kind.error.len());
        let error_color = if toasts.has_toasts() { ERROR_COLOR } else { STROKE_COLOR };
        if ui.button(RichText::new(errors).color(error_color)).clicked() {
            self.open = !self.open;
        }
    }

    fn window(
        &mut self,
        ctx: &egui::Context,
        toasts: &ToastStorage,
        clear: &mut MessageWriter<ClearToastMessage>,
        window_x: f32,
    ) {
        egui::Window::new("Errors")
            .default_size(egui::Vec2::new(80., 32.))
            .default_pos(egui::pos2(window_x, 32.))
            .movable(true)
            .resizable(true)
            .open(&mut self.open)
            .show(ctx, |ui| {
                ui.vertical_centered_justified(|ui| {
                    if ui.add(egui::Button::new("Clear all 🗑")).clicked() {
                        clear.write(ClearToastMessage::all());
                    };
                });
                egui::Grid::new("error_console_log").show(ui, |ui| {
                    for (index, error) in toasts.toasts_per_kind.error.iter().enumerate() {
                        ui.label(RichText::new("ERROR").color(ERROR_COLOR));
                        ui.label(error);
                        if ui.button("🗙").clicked() {
                            clear.write(ClearToastMessage::error(index));
                        }
                        ui.end_row();
                    }
                    for (index, warning) in toasts.toasts_per_kind.warning.iter().enumerate() {
                        ui.label(RichText::new("WARN ").color(WARN_COLOR));
                        ui.label(warning);
                        if ui.button("🗙").clicked() {
                            clear.write(ClearToastMessage::warn(index));
                        }
                        ui.end_row();
                    }
                })
            });
    }
}
