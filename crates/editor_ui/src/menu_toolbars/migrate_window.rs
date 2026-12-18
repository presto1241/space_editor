use bevy::prelude::*;
use bevy_egui::egui::{self, Align2};
use space_prefab::scene_migrate::{
    project::{migrate_project, FileOutcome, ProjectSummary},
    MigrateOptions,
};
use space_shared::toast::{ToastKind, ToastMessage};

/// What the user chose in the migrate window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MigrateWindowAction {
    /// Run the migration for real.
    Confirm,
    /// Dismiss the window without changing anything.
    Close,
}

/// Shows what a project migration would do and lets the user confirm it.
#[derive(Default)]
pub struct MigrateWindow {
    /// Dry run results. The window is open while this is set.
    preview: Option<Vec<FileOutcome>>,
}

impl MigrateWindow {
    /// Shows the window with the results of a dry run.
    pub fn open(&mut self, outcomes: Vec<FileOutcome>) {
        self.preview = Some(outcomes);
    }

    pub fn close(&mut self) {
        self.preview = None;
    }

    pub fn is_open(&self) -> bool {
        self.preview.is_some()
    }

    /// Draws the window if it is open. Returns the button the user pressed, if any.
    pub fn ui(&self, ctx: &egui::Context) -> Option<MigrateWindowAction> {
        let outcomes = self.preview.as_ref()?;
        let summary = ProjectSummary::from_outcomes(outcomes);
        let mut action = None;

        egui::Window::new("Migrate Scenes")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(summary.headline(false));
                ui.add_space(4.0);

                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for (path, changes) in &summary.migrated {
                            ui.label(format!("{}  ({changes} changes)", path.display()));
                        }
                        for (path, reason) in summary.skipped.iter().chain(&summary.failed) {
                            ui.colored_label(
                                egui::Color32::YELLOW,
                                format!("{}: {reason}", path.display()),
                            );
                        }
                        if !summary.unresolved.is_empty() {
                            ui.add_space(4.0);
                            ui.label("Unknown types, left exactly as they are in the files:");
                            for path in &summary.unresolved {
                                ui.monospace(path);
                            }
                        }
                    });

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if !summary.is_up_to_date()
                        && ui
                            .button(format!("Migrate {} scenes", summary.migrated.len()))
                            .on_hover_text("Each original is saved next to it as .bak first")
                            .clicked()
                    {
                        action = Some(MigrateWindowAction::Confirm);
                    }
                    let close_label = if summary.is_up_to_date() { "Close" } else { "Cancel" };
                    if ui.button(close_label).clicked() {
                        action = Some(MigrateWindowAction::Close);
                    }
                });
            });

        action
    }
}

/// Lists what migrating the project's scenes would change, without writing anything.
pub fn preview_migration(registry: &AppTypeRegistry) -> Vec<FileOutcome> {
    migrate_project(
        std::path::Path::new("assets"),
        &registry.read(),
        &MigrateOptions::default(),
        true,
    )
}

/// Migrates the project's scenes for real and reports the result as a toast.
pub fn run_migration(registry: &AppTypeRegistry, toasts: &mut MessageWriter<ToastMessage>) {
    let done = migrate_project(
        std::path::Path::new("assets"),
        &registry.read(),
        &MigrateOptions::default(),
        false,
    );
    let result = ProjectSummary::from_outcomes(&done);
    let kind = if result.failed.is_empty() {
        ToastKind::Success
    } else {
        ToastKind::Error
    };

    info!("{}", result.headline(true));
    for (path, error) in &result.failed {
        error!("Could not migrate {}: {error}", path.display());
    }
    toasts.write(ToastMessage::new(&result.headline(true), kind));
}
