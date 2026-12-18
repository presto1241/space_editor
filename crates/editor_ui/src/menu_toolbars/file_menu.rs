use bevy_egui::egui;

use super::BarMetrics;
use crate::file_dialog_slot::{assets_relative, FileDialogSlot, FileDialogSpec};

/// What the user asked for in the file menu. The menu only reports it, other code acts on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileMenuAction {
    /// Load a scene. `name` is below assets/ and has no `.scn.ron`.
    LoadScene { name: String },
    /// Save the current scene to this `.scn.ron` path.
    SaveScene { path: String },
    /// Open a glTF or glb below assets/ as a prefab.
    LoadGltf { path: String },
    /// Spawn a scene or glTF below assets/ as a child scene.
    OpenSubscene { path: String },
    /// Show what migrating the project's scenes would change.
    PreviewMigration,
}

/// The file buttons of the top bar and the dialogs they open.
pub struct FileMenu {
    browse_dialog: FileDialogSlot,
    save_dialog: FileDialogSlot,
    load_dialog: FileDialogSlot,
    gltf_dialog: FileDialogSlot,
    subscene_dialog: FileDialogSlot,
}

impl Default for FileMenu {
    fn default() -> Self {
        Self {
            browse_dialog: FileDialogSlot::new(FileDialogSpec::open(
                "File Explorer (Scene/Bundle) (*.scn.ron)",
                "assets/",
                &[".scn.ron"],
            )),
            save_dialog: FileDialogSlot::new(FileDialogSpec::save(
                "Save Scene",
                "./assets/scenes",
                "Scene0.scn.ron",
            )),
            load_dialog: FileDialogSlot::new(FileDialogSpec::open(
                "Load Scene (*.scn.ron)",
                "assets/scenes",
                &[".scn.ron"],
            )),
            gltf_dialog: FileDialogSlot::new(FileDialogSpec::open(
                "Opens GLTF as Prefab",
                "assets/models",
                &[".gltf", ".glb"],
            )),
            subscene_dialog: FileDialogSlot::new(FileDialogSpec::open(
                "Open Subscene (.scn.ron, .gltf, .glb)",
                "assets",
                &[".scn.ron", ".gltf", ".glb"],
            )),
        }
    }
}

impl FileMenu {
    /// Draws the buttons and any open dialog. Returns what the user picked this frame.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        metrics: &BarMetrics,
    ) -> Vec<FileMenuAction> {
        let mut actions = Vec::new();

        if metrics.button(ui, "File", None) {
            self.browse_dialog.open();
        }
        if let Some(path) = self.browse_dialog.show(ctx) {
            actions.extend(Self::scene_to_load(&path));
        }

        if metrics.button(ui, "Save", Some("Save current scene")) {
            self.save_dialog.open();
        }
        if let Some(path) = self.save_dialog.show(ctx) {
            actions.extend(Self::scene_to_save(&path));
        }

        if metrics.button(ui, "Load Scene", Some("Load scene file")) {
            self.load_dialog.open();
        }
        if let Some(path) = self.load_dialog.show(ctx) {
            actions.extend(Self::scene_to_load(&path));
        }

        let migrate_hint = "Upgrade old scenes in assets/ to this Bevy version. Originals are kept as .bak";
        if metrics.button(ui, "Migrate Scenes", Some(migrate_hint)) {
            actions.push(FileMenuAction::PreviewMigration);
        }

        if metrics.button(ui, "Open GLTF/GLB", Some("Open GLTF/GLB as prefab")) {
            self.gltf_dialog.open();
        }
        if let Some(path) = self.gltf_dialog.show(ctx) {
            if let Some(path) = assets_relative(&path) {
                actions.push(FileMenuAction::LoadGltf { path });
            }
        }

        if metrics.button(ui, "Open Subscene", Some("Open subscene")) {
            self.subscene_dialog.open();
        }
        if let Some(path) = self.subscene_dialog.show(ctx) {
            if let Some(path) = assets_relative(&path) {
                actions.push(FileMenuAction::OpenSubscene { path });
            }
        }

        actions
    }

    /// Turns a picked scene file into a load request, if it is below assets/.
    fn scene_to_load(picked: &std::path::Path) -> Option<FileMenuAction> {
        let relative = assets_relative(picked)?;
        let name = relative
            .strip_suffix(".scn.ron")
            .unwrap_or(&relative)
            .to_string();
        Some(FileMenuAction::LoadScene { name })
    }

    /// Turns a picked save location into a save request. Only `.scn.ron` files are saved.
    fn scene_to_save(picked: &std::path::Path) -> Option<FileMenuAction> {
        let path = picked.to_string_lossy().to_string();
        if !path.ends_with(".scn.ron") {
            return None;
        }
        Some(FileMenuAction::SaveScene { path })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn picked_scene_loads_without_its_extension() {
        assert_eq!(
            FileMenu::scene_to_load(Path::new("assets/scenes/level.scn.ron")),
            Some(FileMenuAction::LoadScene {
                name: "scenes/level".to_string()
            })
        );
    }

    #[test]
    fn scene_outside_assets_is_not_loaded() {
        assert_eq!(FileMenu::scene_to_load(Path::new("level.scn.ron")), None);
    }

    #[test]
    fn save_keeps_the_picked_path() {
        assert_eq!(
            FileMenu::scene_to_save(Path::new("./assets/scenes/Scene0.scn.ron")),
            Some(FileMenuAction::SaveScene {
                path: "./assets/scenes/Scene0.scn.ron".to_string()
            })
        );
    }

    #[test]
    fn save_ignores_other_extensions() {
        assert_eq!(FileMenu::scene_to_save(Path::new("assets/scenes/notes.txt")), None);
    }
}
