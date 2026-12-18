use bevy_egui::egui;

use crate::ui_registration::{BundleReg, EditorBundleUntyped};

/// Menu of the registered bundles, one submenu per category. Reports the bundle that was clicked.
pub struct BundlePicker<'a> {
    bundles: &'a BundleReg,
    category_gap: f32,
}

impl<'a> BundlePicker<'a> {
    pub fn new(bundles: &'a BundleReg) -> Self {
        Self {
            bundles,
            category_gap: 0.0,
        }
    }

    /// Space left after each category, for menus laid out in a row.
    pub fn category_gap(mut self, gap: f32) -> Self {
        self.category_gap = gap;
        self
    }

    /// Draws the category menus where the ui is. Returns the bundle picked this frame.
    pub fn ui(self, ui: &mut egui::Ui) -> Option<&'a EditorBundleUntyped> {
        let mut picked = None;

        for (category_name, category) in self.bundles.bundles.iter() {
            ui.menu_button(category_name, |ui| {
                for (name, bundle) in category.iter() {
                    if !ui.button(name).clicked() {
                        continue;
                    }
                    picked = Some(bundle);
                    ui.close();
                }
            });
            if self.category_gap > 0.0 {
                ui.add_space(self.category_gap);
            }
        }
        picked
    }

    /// The picker inside an "Add Bundle" submenu.
    pub fn submenu(self, ui: &mut egui::Ui) -> Option<&'a EditorBundleUntyped> {
        let mut picked = None;
        ui.menu_button("Add Bundle", |ui| {
            picked = self.ui(ui);
        });
        picked
    }
}

/// Draws a vertical menu with bundles you can spawn.
pub fn bundle_menus<'a>(
    ui: &mut egui::Ui,
    bundles: &'a BundleReg,
) -> Option<&'a EditorBundleUntyped> {
    BundlePicker::new(bundles).ui(ui)
}
