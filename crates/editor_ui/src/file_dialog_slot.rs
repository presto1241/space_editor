use std::path::{Component, Path, PathBuf};

use bevy_egui::egui;
use space_shared::ext::egui_file::FileDialog;

/// Whether a dialog picks an existing file or a place to save one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FileDialogMode {
    Open,
    Save,
}

/// What a file dialog looks like and which files it lists.
#[derive(Clone, Copy, Debug)]
pub struct FileDialogSpec {
    pub mode: FileDialogMode,
    pub title: &'static str,
    pub initial_path: &'static str,
    pub default_filename: Option<&'static str>,
    /// Only files ending with one of these are listed. Empty lists everything.
    pub extensions: &'static [&'static str],
}

impl FileDialogSpec {
    /// An open dialog that lists files with the given endings.
    pub const fn open(
        title: &'static str,
        initial_path: &'static str,
        extensions: &'static [&'static str],
    ) -> Self {
        Self {
            mode: FileDialogMode::Open,
            title,
            initial_path,
            default_filename: None,
            extensions,
        }
    }

    /// A save dialog that suggests a file name.
    pub const fn save(
        title: &'static str,
        initial_path: &'static str,
        default_filename: &'static str,
    ) -> Self {
        Self {
            mode: FileDialogMode::Save,
            title,
            initial_path,
            default_filename: Some(default_filename),
            extensions: &[],
        }
    }

    /// True if a file with this path should be listed.
    pub fn accepts(&self, path: &Path) -> bool {
        if self.extensions.is_empty() {
            return true;
        }
        let Some(path) = path.to_str() else {
            return false;
        };
        self.extensions.iter().any(|ext| path.ends_with(ext))
    }

    /// Builds a dialog that is not open yet.
    fn build(&self) -> FileDialog {
        let mut dialog = match self.mode {
            FileDialogMode::Open => FileDialog::open_file(),
            FileDialogMode::Save => FileDialog::save_file(),
        };
        dialog = dialog.initial_path(self.initial_path).title(self.title);

        if let Some(name) = self.default_filename {
            dialog = dialog.default_filename(name);
        }
        if !self.extensions.is_empty() {
            let spec = *self;
            dialog = dialog.show_files_filter(Box::new(move |path| spec.accepts(path)));
        }
        dialog
    }
}

/// Holds the file dialog for one menu action. It is built on demand, reports the picked path
/// once, and keeps the user browsing inside `assets/`.
pub struct FileDialogSlot {
    spec: FileDialogSpec,
    dialog: Option<FileDialog>,
}

impl FileDialogSlot {
    pub fn new(spec: FileDialogSpec) -> Self {
        Self { spec, dialog: None }
    }

    /// True while the dialog window is on screen.
    pub fn is_open(&self) -> bool {
        self.dialog.is_some()
    }

    /// Opens a fresh dialog, replacing any that is already open.
    pub fn open(&mut self) {
        let mut dialog = self.spec.build();
        dialog.open();
        self.dialog = Some(dialog);
    }

    /// Draws the dialog if it is open. Returns the picked path on the frame it was confirmed.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<PathBuf> {
        let dialog = self.dialog.as_mut()?;
        let selected = dialog.show(ctx).selected();

        if selected {
            let picked = dialog.path().map(Path::to_path_buf);
            self.dialog = None;
            return picked;
        }

        // Cancelled or closed with the window button
        if !dialog.visible() {
            self.dialog = None;
            return None;
        }

        // Navigating above assets/ is never useful here
        if !Self::is_inside_assets(dialog.directory()) {
            dialog.set_path("assets/");
        }
        None
    }

    /// True if the folder is assets/ or lives under it.
    fn is_inside_assets(directory: &Path) -> bool {
        directory.components().any(|part| part.as_os_str() == "assets")
    }
}

/// Path below the assets folder with forward slashes, or None if it points somewhere else.
pub fn assets_relative(path: &Path) -> Option<String> {
    let mut parts = path
        .components()
        .filter(|part| !matches!(part, Component::CurDir));

    if parts.next()?.as_os_str() != "assets" {
        return None;
    }

    let mut relative = Vec::new();
    for part in parts {
        relative.push(part.as_os_str().to_str()?);
    }
    if relative.is_empty() {
        return None;
    }
    Some(relative.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assets_relative_strips_the_assets_folder() {
        assert_eq!(
            assets_relative(Path::new("assets/scenes/level.scn.ron")),
            Some("scenes/level.scn.ron".to_string())
        );
    }

    #[test]
    fn assets_relative_ignores_a_leading_dot() {
        assert_eq!(
            assets_relative(Path::new("./assets/models/ship.glb")),
            Some("models/ship.glb".to_string())
        );
    }

    #[test]
    fn assets_relative_uses_forward_slashes() {
        let path: PathBuf = ["assets", "models", "ship.glb"].iter().collect();
        assert_eq!(assets_relative(&path), Some("models/ship.glb".to_string()));
    }

    #[test]
    fn assets_relative_only_strips_the_leading_folder() {
        assert_eq!(
            assets_relative(Path::new("assets/models/assets/ship.glb")),
            Some("models/assets/ship.glb".to_string())
        );
    }

    #[test]
    fn assets_relative_rejects_paths_outside_assets() {
        assert_eq!(assets_relative(Path::new("scenes/level.scn.ron")), None);
        assert_eq!(assets_relative(Path::new("/home/user/assets/a.glb")), None);
        assert_eq!(assets_relative(Path::new("my_assets/a.glb")), None);
    }

    #[test]
    fn assets_relative_rejects_the_bare_folder() {
        assert_eq!(assets_relative(Path::new("assets")), None);
        assert_eq!(assets_relative(Path::new("assets/")), None);
    }

    #[test]
    fn spec_with_extensions_only_lists_matching_files() {
        let spec = FileDialogSpec::open("Models", "assets", &[".gltf", ".glb"]);

        assert!(spec.accepts(Path::new("assets/ship.glb")));
        assert!(spec.accepts(Path::new("assets/ship.gltf")));
        assert!(!spec.accepts(Path::new("assets/ship.png")));
    }

    #[test]
    fn spec_matches_double_extensions() {
        let spec = FileDialogSpec::open("Scenes", "assets", &[".scn.ron"]);

        assert!(spec.accepts(Path::new("assets/level.scn.ron")));
        assert!(!spec.accepts(Path::new("assets/level.ron")));
    }

    #[test]
    fn spec_without_extensions_lists_everything() {
        let spec = FileDialogSpec::save("Save", "assets", "Scene0.scn.ron");

        assert!(spec.accepts(Path::new("anything.at.all")));
    }

    #[test]
    fn browsing_stays_inside_assets() {
        assert!(FileDialogSlot::is_inside_assets(Path::new("assets")));
        assert!(FileDialogSlot::is_inside_assets(Path::new("./assets/scenes")));
        assert!(!FileDialogSlot::is_inside_assets(Path::new("/home/user")));
        assert!(!FileDialogSlot::is_inside_assets(Path::new("my_assets_backup")));
    }

    #[test]
    fn slot_starts_closed() {
        let slot = FileDialogSlot::new(FileDialogSpec::open("Any", "assets", &[]));

        assert!(!slot.is_open());
    }
}
