use std::sync::Arc;

use bevy::prelude::*;
use bevy_egui::{
    egui::{Align, Align2, Margin, Pos2, Widget},
    *,
};
use bevy_panorbit_camera::PanOrbitCamera;
use space_editor_core::{
    prelude::*,
    toast::{ClearToastMessage, ToastStorage},
};
use space_editor_tabs::prelude::*;
use space_prefab::{component::GltfPrefab, load::PrefabBundle, plugins::PrefabPlugin};
use space_shared::*;
use space_undo::{AddedEntity, NewChange, RemovedEntity};

use crate::{
    ShowEditorUi, hierarchy::{HierarchyQueryIter, HierarchyTabState}, icons::{add_bundle_icon, add_entity_icon, delete_entity_icon, play_icon}, sizing::to_richtext, ui_registration::BundleReg,
};

use crate::{colors::*, sizing::Sizing, ui_components::BundlePicker};

mod file_menu;
mod migrate_window;
mod toast_console;

use file_menu::{FileMenu, FileMenuAction};
use migrate_window::{preview_migration, run_migration, MigrateWindow, MigrateWindowAction};
use toast_console::ToastConsole;

/// Plugin to activate bottom menu in editor UI
pub struct BottomMenuPlugin;

impl Plugin for BottomMenuPlugin {
    #[cfg(not(tarpaulin_include))]
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<PrefabPlugin>() {
            app.add_plugins(PrefabPlugin);
        }

        app.init_resource::<EditorLoader>();
        app.init_resource::<MenuToolbarState>();

        // egui only runs inside its own pass schedule, so the panels live there
        app.add_systems(
            EguiPrimaryContextPass,
            bottom_menu
                .run_if(in_state(EditorState::Editor).and_then(in_state(ShowEditorUi::Show))),
        );
        app.add_systems(
            EguiPrimaryContextPass,
            top_menu.run_if(in_state(EditorState::Editor).and_then(in_state(ShowEditorUi::Show))),
        );
        app.add_systems(
            EguiPrimaryContextPass,
            in_game_menu.run_if(in_state(EditorState::Game)),
        );
        app.add_message::<MenuLoadEvent>();
    }
}

#[derive(Message)]
pub struct MenuLoadEvent {
    pub path: String,
}

pub struct FrameSpeedMultiplier {
    pub ratio: f32,
}

impl Default for FrameSpeedMultiplier {
    fn default() -> Self {
        Self { ratio: 1.0 }
    }
}

fn in_game_menu(
    mut smoothed_dt: Local<f32>,
    mut frame_speed_mult: Local<FrameSpeedMultiplier>,
    mut ctxs: EguiContexts,
    mut state: ResMut<NextState<EditorState>>,
    mut time: ResMut<Time<Virtual>>,
    sizing: Res<Sizing>,
) -> Result {
    let ctx: &egui::Context = ctxs.ctx_mut()?;
    space_editor_tabs::root_ui::with_root_ui(ctx, |root_ui| {
        egui::Panel::top(egui::Id::new("top_gameplay_panel"))
        .min_size(sizing.icon.to_size() + 8.)
        .show(root_ui, |ui| {
            let frame_duration = time.delta();
            if !time.is_paused() {
                *smoothed_dt = (*smoothed_dt).mul_add(0.98, time.delta_secs() * 0.02);
            }
            let layout = egui::Layout::left_to_right(Align::Center).with_main_align(Align::Center);
            ui.with_layout(layout, |ui| {
                ui.label(format!("FPS: {:04.0}", 1.0 / *smoothed_dt));

                let distance = ui.available_width() / 2. - 64.;
                ui.add_space(distance);
                let button = if time.is_paused() {
                    to_richtext("▶", &sizing.icon)
                } else {
                    to_richtext("⏸", &sizing.icon)
                };
                if ui.button(button).clicked() {
                    if time.is_paused() {
                        time.unpause();
                    } else {
                        time.pause();
                    }
                }
                if ui.button(to_richtext("⏹", &sizing.icon)).clicked() {
                    // Don't leave the clock paused for the editor
                    time.unpause();
                    state.set(EditorState::Editor);
                }
                if ui
                    .button(to_richtext("⏭", &sizing.icon))
                    .on_hover_text("Step by delta time")
                    .clicked()
                {
                    time.advance_by(frame_duration);
                }

                ui.add_space(60.);
                if egui::DragValue::new(&mut frame_speed_mult.ratio)
                    .suffix(" x")
                    .range((0.)..=5.)
                    .speed(1. / 60.)
                    .fixed_decimals(2)
                    .ui(ui)
                    .changed()
                {
                    time.set_relative_speed(frame_speed_mult.ratio);
                };

                if ui
                    .button(to_richtext("⟲", &sizing.icon))
                    .on_hover_text("Reset frame speed multiplier to 1.0 ")
                    .clicked()
                {
                    frame_speed_mult.ratio = 1.;
                }
            });
        });
    });
    Ok(())
}

/// Menu bar state: its widgets and the scene that is open.
#[derive(Resource, Default)]
pub struct MenuToolbarState {
    pub file_menu: FileMenu,
    pub migrate_window: MigrateWindow,
    pub toast_console: ToastConsole,
    /// Name of the current scene below assets/, without `.scn.ron`.
    pub path: String,
}

/// Size values the menu bar widgets share.
#[derive(Clone, Copy)]
pub struct BarMetrics {
    pub height: f32,
    pub text: f32,
}

impl BarMetrics {
    /// Draws a text button as tall as the bar. True when it was clicked.
    pub fn button(&self, ui: &mut egui::Ui, label: &str, hover: Option<&str>) -> bool {
        let button = egui::Button::new(to_label(label, self.text))
            .min_size(egui::vec2(0.0, self.height));
        let mut response = ui.add(button);
        if let Some(hover) = hover {
            response = response.on_hover_text(hover);
        }
        response.clicked()
    }
}

pub fn bottom_menu(
    mut commands: Commands,
    query: Query<HierarchyQueryIter, With<PrefabMarker>>,
    mut ctxs: EguiContexts,
    _state: ResMut<NextState<EditorState>>,
    mut changes: MessageWriter<NewChange>,
    mut state: ResMut<HierarchyTabState>,
    ui_reg: Res<BundleReg>,
    menu_state: Res<MenuToolbarState>,
    sizing: Res<Sizing>,
    q_pan_cam: Query<&PanOrbitCamera>,
) -> Result {
    let ctx: &egui::Context = ctxs.ctx_mut()?;
    space_editor_tabs::root_ui::with_root_ui(ctx, |root_ui| {
        egui::Panel::bottom(egui::Id::new("bottom_menu"))
        .min_size(sizing.icon.to_size().max(sizing.text) + 4.)
        .show(root_ui, |ui| {
            ui.style_mut().spacing.menu_margin = Margin::symmetric(16, 8);
            egui::MenuBar::new().ui(ui, |ui| {
                let stl = ui.style_mut();
                stl.spacing.button_padding = egui::Vec2::new(8., 2.);

                if ui
                    .add(
                        delete_entity_icon(sizing.icon.to_size(), "")
                            .stroke(stroke_default_color()),
                    )
                    .on_hover_text("Clear all entities")
                    .clicked()
                {
                    for (entity, _, _, _parent) in query.iter() {
                        commands.entity(entity).despawn();

                        changes.write(NewChange {
                            change: Arc::new(RemovedEntity { entity }),
                        });
                    }
                }
                if ui
                    .add(add_entity_icon(sizing.icon.to_size(), "").stroke(stroke_default_color()))
                    .on_hover_text("Add new entity")
                    .clicked()
                {
                    let id = commands.spawn_empty().insert(PrefabMarker).id();
                    changes.write(NewChange {
                        change: Arc::new(AddedEntity { entity: id }),
                    });
                }
                let spawnable_button =
                    add_bundle_icon(sizing.icon.to_size(), "").stroke(stroke_default_color());

                let spawnables = ui.add(if state.show_spawnable_bundles {
                    spawnable_button.fill(SELECTED_ITEM_COLOR)
                } else {
                    spawnable_button
                });
                let spawnable_pos = Pos2 {
                    x: 16.,
                    y: spawnables.rect.right_top().y - 4.,
                };
                if spawnables
                    .on_hover_text("Spawnable preset bundles")
                    .clicked()
                {
                    state.show_spawnable_bundles = !state.show_spawnable_bundles;
                }

                if state.show_spawnable_bundles {
                    egui::Window::new("Bundles")
                        .frame(
                            egui::Frame::new()
                                .inner_margin(Margin::symmetric(8, 4))
                                .corner_radius(3.)
                                .stroke(stroke_default_color())
                                .fill(SPECIAL_BG_COLOR),
                        )
                        .collapsible(false)
                        .pivot(Align2::LEFT_BOTTOM)
                        .default_pos(spawnable_pos)
                        .default_size(egui::Vec2::new(80., 80.))
                        .title_bar(false)
                        .show(ctx, |ui| {
                            egui::MenuBar::new().ui(ui, |ui| {
                                ui.spacing();
                                let picked = BundlePicker::new(&ui_reg).category_gap(32.).ui(ui);
                                if let Some(bundle) = picked {
                                    let entity = bundle.spawn_tracked(&mut commands, &mut changes);
                                    if let Ok(pan_cam) = q_pan_cam.single() {
                                        commands
                                            .entity(entity)
                                            .insert(Transform::from_translation(pan_cam.focus));
                                    }
                                }
                                if ui.button("🗙").clicked() {
                                    state.show_spawnable_bundles = !state.show_spawnable_bundles;
                                }
                            });
                        });
                }
                ui.spacing();
                ui.style_mut().spacing.icon_width = sizing.text - 4.;
                ui.checkbox(
                    &mut state.show_editor_entities,
                    to_label("Show editor entities", sizing.text),
                );
                let distance = ui.available_width() * 0.66 * 12. / sizing.text;
                ui.add_space(distance);
                ui.label(to_label(
                    &format!("Current Scene: {}", menu_state.path),
                    sizing.text,
                ));
            });
        });
    });
    Ok(())
}

pub fn top_menu(
    mut commands: Commands,
    mut ctxs: EguiContexts,
    _state: ResMut<NextState<EditorState>>,
    mut events: MessageReader<MenuLoadEvent>,
    mut menu_state: ResMut<MenuToolbarState>,
    mut editor_events: MessageWriter<EditorEvent>,
    mut clear_toast: MessageWriter<ClearToastMessage>,
    mut toast_writer: MessageWriter<space_shared::toast::ToastMessage>,
    registry: Res<AppTypeRegistry>,
    background_tasks: Res<BackgroundTaskStorage>,
    toasts: Res<ToastStorage>,
    sizing: Res<Sizing>,
) -> Result {
    let ctx: &egui::Context = ctxs.ctx_mut()?;
    space_editor_tabs::root_ui::with_root_ui(ctx, |root_ui| {
        egui::Panel::top(egui::Id::new("top_menu_bar"))
        /*.min_height(&sizing.icon.to_size() + 8.)*/
        .exact_size(32.0)
        .frame(egui::Frame::side_top_panel(&ctx.global_style()).inner_margin(Margin::ZERO))
        .show(root_ui, |ui| {
            //ui.style_mut().spacing.menu_margin = Margin::symmetric(16., 8.);
            //ui.style_mut().spacing.menu_margin = Margin::ZERO;
            let bar_height = ui.available_height();
            egui::MenuBar::new().ui(ui, |ui| {
                let stl = ui.style_mut();
                stl.spacing.button_padding = egui::Vec2::new(4., 2.);
                //stl.spacing.button = egui::Vec2::ZERO;

                let metrics = BarMetrics {
                    height: bar_height,
                    text: sizing.text,
                };
                let ctx_ref: &egui::Context = ctx;
                for action in menu_state.file_menu.ui(ui, ctx_ref, &metrics) {
                    apply_file_action(
                        action,
                        &mut menu_state,
                        &mut commands,
                        &mut editor_events,
                        &registry,
                    );
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let width = ui.available_width();
                    ui.add_space(15.0);

                    menu_state
                        .toast_console
                        .ui(ui, ctx_ref, &toasts, &mut clear_toast, width);

                    // Button to start the game
                    let play_button = play_icon(sizing.small_icon.to_size(), "Play");
                    if ui.add(play_button).clicked() {
                        editor_events.write(EditorEvent::StartGame);
                    }

                    if !background_tasks.tasks.is_empty() {
                        //Spinning circle
                        ui.spinner();

                        match &background_tasks.tasks[0] {
                            BackgroundTask::AssetLoading(path, _) => {
                                ui.label(format!("Loading {}", path));
                            }
                            BackgroundTask::None => {}
                        }
                    }
                });
            });
        });
    });

    match menu_state.migrate_window.ui(ctx) {
        Some(MigrateWindowAction::Confirm) => {
            run_migration(&registry, &mut toast_writer);
            menu_state.migrate_window.close();
        }
        Some(MigrateWindowAction::Close) => menu_state.migrate_window.close(),
        None => {}
    }

    for event in events.read() {
        menu_state.path.clone_from(&event.path);
        editor_events.write(EditorEvent::Load(EditorPrefabPath::File(format!(
            "{}.scn.ron",
            menu_state.path.clone()
        ))));
    }
    events.clear();
    Ok(())
}

/// Carries out what the file menu reported.
fn apply_file_action(
    action: FileMenuAction,
    menu_state: &mut MenuToolbarState,
    commands: &mut Commands,
    editor_events: &mut MessageWriter<EditorEvent>,
    registry: &AppTypeRegistry,
) {
    match action {
        FileMenuAction::LoadScene { name } => {
            editor_events.write(EditorEvent::Load(EditorPrefabPath::File(format!(
                "{name}.scn.ron"
            ))));
            menu_state.path = name;
        }
        FileMenuAction::SaveScene { path } => {
            editor_events.write(EditorEvent::Save(EditorPrefabPath::File(path)));
        }
        FileMenuAction::LoadGltf { path } => {
            editor_events.write(EditorEvent::LoadGltfAsPrefab(path));
        }
        FileMenuAction::OpenSubscene { path } => spawn_subscene(commands, path),
        FileMenuAction::PreviewMigration => {
            // Dry run first, so nothing is written until the user confirms
            menu_state
                .migrate_window
                .open(preview_migration(registry));
        }
    }
}

/// Spawns a scene or glTF picked in the subscene dialog as a prefab entity.
fn spawn_subscene(commands: &mut Commands, path: String) {
    if path.ends_with(".scn.ron") {
        commands.spawn((PrefabBundle::new(&path), PrefabMarker));
        return;
    }
    if path.ends_with(".gltf") || path.ends_with(".glb") {
        commands.spawn((
            Transform::default(),
            Visibility::default(),
            GltfPrefab {
                path,
                scene: "Scene0".into(),
            },
            PrefabMarker,
        ));
        return;
    }
    error!("Unknown file type: {}", path);
}
