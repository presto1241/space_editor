/// This library contains dock-tab implementation for Space Editor
pub mod editor_tab;
pub mod root_ui;
pub mod schedule_editor_tab;
pub mod start_layout;
pub mod tab_name;
pub mod tab_style;
pub mod tab_viewer;

use std::{collections::HashSet, fmt::Display};

use bevy::{
    ecs::{system::ScheduleSystem, world::CommandQueue},
    platform::collections::HashMap,
    prelude::*,
};

use bevy_egui::{egui, EguiContext, PrimaryEguiContext};

use editor_tab::*;
use egui_dock::DockArea;
use schedule_editor_tab::*;
use start_layout::StartLayout;
use tab_name::{TabName, TabNameHolder};
use tab_style::*;
use tab_viewer::*;

pub mod prelude {
    pub use super::editor_tab::*;
    pub use super::schedule_editor_tab::*;
    pub use super::start_layout::*;
    pub use super::tab_name::*;
    pub use super::tab_style::*;
    pub use super::tab_viewer::*;

    pub use super::{
        show_editor_ui, EditorTabGetTitleFn, EditorTabShowFn, EditorUi, EditorUiAppExt,
        EditorUiReg, NewTabBehaviour, NewWindowSettings,
    };
}

/// This system use to show all egui editor ui on primary window
/// Will be useful in some specific cases to ad new system before/after this system
pub fn show_editor_ui(world: &mut World) {
    let Ok(egui_context) = world
        .query_filtered::<&mut EguiContext, With<PrimaryEguiContext>>()
        .single(world)
    else {
        return;
    };
    let mut egui_context = egui_context.clone();
    let ctx = egui_context.get_mut();
    egui_extras::install_image_loaders(ctx);

    // set style for editor
    if let Some(editor_ui) = world.get_resource::<EditorUi>() {
        let tab_style = (editor_ui.style_getter)(world);
        ctx.global_style_mut(|stl| {
            tab_style.set_egui_style(world, stl);
        });

        world.resource_scope::<EditorUi, _>(|world, mut editor_ui| {
            editor_ui.ui(world, ctx);
        });
    }
}

/// What the editor UI currently has focused, refreshed every frame.
#[derive(Resource, Default)]
pub struct EditorFocus {
    pub tab: Option<TabNameHolder>,
    pub typing: bool,
    /// Latest pointer position, if egui has seen one
    pub pointer_pos: Option<egui::Pos2>,
    /// Topmost window, popup or menu under the pointer. None while it is over the plain dock
    pub pointer_layer: Option<egui::LayerId>,
    /// A popup or menu is open
    pub popup_open: bool,
    /// Window or popup that last took focus. Clicking the dock hands the keyboard back
    pub keyboard_layer: Option<egui::LayerId>,
    /// Floating windows seen last pass, used to spot new ones
    known_windows: HashSet<egui::LayerId>,
}

impl EditorFocus {
    /// True if tab hotkeys may fire. Typing, popups and focused windows all keep them quiet.
    pub fn accepts_hotkeys(&self) -> bool {
        !self.typing && !self.popup_open && self.keyboard_layer.is_none()
    }

    /// True if the pointer is over this layer with nothing on top of it.
    pub fn pointer_reaches(&self, layer: egui::LayerId) -> bool {
        let Some(top) = self.pointer_layer else {
            return layer.order == egui::Order::Background;
        };
        top == layer
    }

    /// Forgets everything, for when the editor ui stops being drawn.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Re-reads window, popup and pointer state from egui at the end of the ui pass.
    /// `dock_layers` are the layers the dock drew its tabs into this pass.
    pub fn refresh_overlays(&mut self, ctx: &egui::Context, dock_layers: &[egui::LayerId]) {
        let is_dock = |layer: &egui::LayerId| {
            layer.order == egui::Order::Background || dock_layers.contains(layer)
        };

        self.pointer_pos = ctx.input(|i| i.pointer.latest_pos());
        self.pointer_layer = self
            .pointer_pos
            .and_then(|pos| ctx.layer_id_at(pos))
            .filter(|layer| layer.order != egui::Order::Background);
        self.popup_open = ctx.any_popup_open();

        // A window that just appeared takes the keyboard, like a new OS window would
        let windows: HashSet<egui::LayerId> = ctx
            .memory(|m| m.areas().visible_layer_ids())
            .into_iter()
            .filter(|layer| layer.order == egui::Order::Middle && !dock_layers.contains(layer))
            .collect();
        if let Some(new_window) = windows.difference(&self.known_windows).next() {
            self.keyboard_layer = Some(*new_window);
        }
        self.known_windows = windows;

        // Clicking a window focuses it, clicking the dock gives the keyboard back
        if ctx.input(|i| i.pointer.any_pressed()) {
            let hit = ctx
                .input(|i| i.pointer.interact_pos())
                .and_then(|pos| ctx.layer_id_at(pos));
            self.keyboard_layer = hit.filter(|layer| !is_dock(layer));
        }

        // A window that closed can't hold the keyboard
        let Some(layer) = self.keyboard_layer else {
            return;
        };
        if !ctx.memory(|m| m.areas().is_visible(&layer)) {
            self.keyboard_layer = None;
        }
    }
}

/// This resource contains registered editor tabs and current dock tree state
#[derive(Resource)]
pub struct EditorUi {
    pub registry: HashMap<TabNameHolder, EditorUiReg>,
    pub tree: egui_dock::DockState<TabNameHolder>,
    pub style_getter: fn(&World) -> &dyn TabStyle,
}

impl Default for EditorUi {
    fn default() -> Self {
        Self {
            registry: HashMap::default(),
            tree: egui_dock::DockState::new(vec![]),
            style_getter: |_| &DEFAULT_STYLE,
        }
    }
}

impl EditorUi {
    pub fn set_style<T: TabStyle + Resource>(&mut self) {
        self.style_getter = |world: &World| world.resource::<T>();
    }

    pub fn set_layout<T: StartLayout>(&mut self, layout: &T) {
        self.tree = layout.build();
    }

    pub fn ui(&mut self, world: &mut World, ctx: &mut egui::Context) {
        //collect tab names to vec to detect visible
        let mut visible = vec![];
        for (_surface_index, tab) in self.tree.iter_all_nodes() {
            match tab {
                egui_dock::Node::Empty => {}
                egui_dock::Node::Leaf(leaf) => visible.extend(leaf.tabs.clone()),
                egui_dock::Node::Vertical(_) => {}
                egui_dock::Node::Horizontal(_) => {}
            }
        }

        let collected_style = {
            let editor_style = (self.style_getter)(world);
            editor_style.collect_style(world)
        };

        let cell = world.as_unsafe_world_cell();

        let mut command_queue = CommandQueue::default();
        let mut commands = Commands::new(&mut command_queue, unsafe { cell.world() });

        let mut tab_viewer = unsafe {
            EditorTabViewer {
                commands: &mut commands,
                world: cell.world_mut(),
                registry: &mut self.registry,
                visible,
                dock_layers: vec![],
                tab_commands: vec![],
                style: collected_style,
            }
        };

        // The dock fills whatever space the other panels left over
        root_ui::with_root_ui(ctx, |root_ui| {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(root_ui, |ui| {
                    DockArea::new(&mut self.tree)
                        .show_add_buttons(true)
                        .show_add_popup(true)
                        .show_inside(ui, &mut tab_viewer);
                });
        });

        let focused = self.tree.find_active_focused().map(|(_, tab)| tab.clone());
        if let Some(mut focus) = unsafe { cell.world_mut().get_resource_mut::<EditorFocus>() } {
            focus.tab = focused;
            focus.typing = ctx.egui_wants_keyboard_input();
            focus.refresh_overlays(ctx, &tab_viewer.dock_layers);
        }

        let Some(windows_setting) =
            (unsafe { cell.world_mut().get_resource_mut::<NewWindowSettings>() })
        else {
            error!("Failed to load new window settings");
            return;
        };
        for command in tab_viewer.tab_commands {
            match command {
                EditorTabCommand::Add {
                    name,
                    surface,
                    node,
                } => match windows_setting.new_tab {
                    NewTabBehaviour::Pop => {
                        self.tree.add_window(vec![name]);
                    }
                    NewTabBehaviour::SameNode => {
                        if let Some(tree) = self
                            .tree
                            .get_surface_mut(surface)
                            .and_then(|surface| surface.node_tree_mut())
                        {
                            tree.set_focused_node(node);
                            tree.push_to_focused_leaf(name);
                        }
                    }
                    NewTabBehaviour::SplitNode => {
                        if let Some(surface) = self.tree.get_surface_mut(surface) {
                            surface
                                .node_tree_mut()
                                .unwrap() // Guaranteed to exist
                                .split_right(node, 0.5, vec![name]);
                        }
                    }
                },
            }
        }

        unsafe {
            command_queue.apply(cell.world_mut());
        }
    }
}

/// Trait for registering editor tabs via app.**
pub trait EditorUiAppExt {
    fn editor_tab_by_trait<T>(&mut self, tab: T) -> &mut Self
    where
        T: EditorTab + Resource + Send + Sync + 'static;
    fn editor_tab<T, N: TabName>(
        &mut self,
        tab_name: N,
        tab_systems: impl IntoScheduleConfigs<ScheduleSystem, T>,
    ) -> &mut Self;
}

impl EditorUiAppExt for App {
    fn editor_tab_by_trait<T>(&mut self, tab: T) -> &mut Self
    where
        T: EditorTab + Resource + Send + Sync + 'static,
    {
        let tab_name = tab.tab_name();

        self.insert_resource(tab);
        let show_fn = Box::new(
            |ui: &mut egui::Ui, commands: &mut Commands, world: &mut World| {
                world.resource_scope(|scoped_world, mut data: Mut<T>| {
                    data.ui(ui, commands, scoped_world)
                });
            },
        );

        let reg = EditorUiReg::ResourceBased {
            show_command: show_fn,
            title_command: Box::new(|world| {
                let text_size =
                    world
                        .get_resource::<EditorUi>()
                        .map_or(DEFAULT_TAB_FONT_SIZE, |editor| {
                            let editor_style = (editor.style_getter)(world);
                            editor_style.text_size(world)
                        });

                to_label(
                    &world
                        .get_resource::<T>()
                        .map(|tab| tab.tab_name().title)
                        .unwrap_or_else(|| "Unknown".to_string()),
                    text_size,
                )
                .into()
            }),
        };

        if let Some(mut editor) = self.world_mut().get_resource_mut::<EditorUi>() {
            editor.registry.insert(tab_name, reg);
        };
        self
    }

    fn editor_tab<T, N: TabName>(
        &mut self,
        tab_name: N,
        tab_systems: impl IntoScheduleConfigs<ScheduleSystem, T>,
    ) -> &mut Self {
        let tab_name_holder = TabNameHolder::new(tab_name);

        let mut tab = ScheduleEditorTab {
            schedule: Schedule::default(),
            tab_name: tab_name_holder.clone(),
        };

        tab.schedule.add_systems(tab_systems);

        // Not much we can do here
        self.world_mut()
            .resource_mut::<ScheduleEditorTabStorage>()
            .0
            .insert(tab_name_holder.clone(), tab);
        if let Some(mut editor) = self.world_mut().get_resource_mut::<EditorUi>() {
            editor
                .registry
                .insert(tab_name_holder, EditorUiReg::Schedule);
        };
        self
    }
}

pub type EditorTabShowFn = Box<dyn Fn(&mut egui::Ui, &mut Commands, &mut World) + Send + Sync>;
pub type EditorTabGetTitleFn = Box<dyn Fn(&mut World) -> egui::WidgetText + Send + Sync>;

/// This enum determine how tab was registered.
/// ResourceBased - tab will be registered as resource
/// Schedule - tab will be registered as system
pub enum EditorUiReg {
    ResourceBased {
        show_command: EditorTabShowFn,
        title_command: EditorTabGetTitleFn,
    },
    Schedule,
}

#[derive(Default, Reflect, PartialEq, Eq, Clone)]
pub enum NewTabBehaviour {
    Pop,
    #[default]
    SameNode,
    SplitNode,
}

impl Display for NewTabBehaviour {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pop => write!(f, "New window"),
            Self::SameNode => write!(f, "Same Node"),
            Self::SplitNode => write!(f, "Splits Node"),
        }
    }
}

#[derive(Default, Resource, Reflect)]
#[reflect(Resource)]
pub struct NewWindowSettings {
    pub new_tab: NewTabBehaviour,
}

impl NewWindowSettings {
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        egui::ComboBox::new("new_tab", "")
            .selected_text(self.new_tab.to_string())
            .show_ui(ui, |ui| {
                for mode in TAB_MODES.into_iter() {
                    if ui
                        .selectable_label(self.new_tab == mode, mode.to_string())
                        .clicked()
                    {
                        self.new_tab = mode;
                    }
                }
            });
    }
}

#[cfg(test)]
mod focus_tests {
    use super::*;

    const WINDOW_POS: egui::Pos2 = egui::pos2(100.0, 100.0);
    const OVER_WINDOW: egui::Pos2 = egui::pos2(150.0, 150.0);
    const OVER_DOCK: egui::Pos2 = egui::pos2(10.0, 10.0);

    fn background() -> egui::LayerId {
        egui::LayerId::background()
    }

    /// Runs one egui pass, optionally with a floating window, then refreshes the focus.
    fn frame(
        ctx: &egui::Context,
        focus: &mut EditorFocus,
        window_open: bool,
        events: Vec<egui::Event>,
    ) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events,
            ..Default::default()
        };
        ctx.begin_pass(input);
        if window_open {
            egui::Window::new("popup")
                .fixed_pos(WINDOW_POS)
                .fixed_size(egui::vec2(100.0, 100.0))
                .show(ctx, |ui| {
                    ui.label("hello");
                });
        }
        focus.refresh_overlays(ctx, &[]);
        // egui panics if a pass is dropped with unapplied texture deltas
        ctx.end_pass().drop_without_applying_deltas();
    }

    /// Passes needed for a window to size itself and show up in egui's memory.
    fn settle(ctx: &egui::Context, focus: &mut EditorFocus, window_open: bool) {
        for _ in 0..3 {
            frame(ctx, focus, window_open, vec![]);
        }
    }

    fn move_to(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![egui::Event::PointerMoved(pos)]
    }

    fn press_at(pos: egui::Pos2) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    }

    #[test]
    fn dock_only_lets_the_pointer_through_to_the_background() {
        let ctx = egui::Context::default();
        let mut focus = EditorFocus::default();
        frame(&ctx, &mut focus, false, move_to(OVER_DOCK));

        assert!(focus.pointer_layer.is_none());
        assert!(focus.pointer_reaches(background()));
    }

    #[test]
    fn window_over_the_pointer_covers_the_background() {
        let ctx = egui::Context::default();
        let mut focus = EditorFocus::default();
        settle(&ctx, &mut focus, true);
        frame(&ctx, &mut focus, true, move_to(OVER_WINDOW));

        assert!(focus.pointer_layer.is_some());
        assert!(!focus.pointer_reaches(background()));
    }

    #[test]
    fn pointer_beside_the_window_still_reaches_the_background() {
        let ctx = egui::Context::default();
        let mut focus = EditorFocus::default();
        settle(&ctx, &mut focus, true);
        frame(&ctx, &mut focus, true, move_to(OVER_DOCK));

        assert!(focus.pointer_reaches(background()));
    }

    #[test]
    fn new_window_takes_the_keyboard() {
        let ctx = egui::Context::default();
        let mut focus = EditorFocus::default();
        assert!(focus.accepts_hotkeys());

        settle(&ctx, &mut focus, true);
        assert!(!focus.accepts_hotkeys());
    }

    #[test]
    fn closing_the_window_hands_the_keyboard_back() {
        let ctx = egui::Context::default();
        let mut focus = EditorFocus::default();
        settle(&ctx, &mut focus, true);
        assert!(!focus.accepts_hotkeys());

        settle(&ctx, &mut focus, false);
        assert!(focus.accepts_hotkeys());
    }

    #[test]
    fn clicking_the_dock_hands_the_keyboard_back() {
        let ctx = egui::Context::default();
        let mut focus = EditorFocus::default();
        settle(&ctx, &mut focus, true);
        assert!(!focus.accepts_hotkeys());

        frame(&ctx, &mut focus, true, press_at(OVER_DOCK));
        assert!(focus.accepts_hotkeys());
    }

    #[test]
    fn clicking_the_window_keeps_the_keyboard() {
        let ctx = egui::Context::default();
        let mut focus = EditorFocus::default();
        settle(&ctx, &mut focus, true);
        frame(&ctx, &mut focus, true, press_at(OVER_DOCK));
        assert!(focus.accepts_hotkeys());

        frame(&ctx, &mut focus, true, press_at(OVER_WINDOW));
        assert!(!focus.accepts_hotkeys());
    }

    #[test]
    fn reset_forgets_everything() {
        let ctx = egui::Context::default();
        let mut focus = EditorFocus::default();
        settle(&ctx, &mut focus, true);
        focus.typing = true;
        focus.popup_open = true;

        focus.reset();
        assert!(focus.accepts_hotkeys());
        assert!(focus.pointer_layer.is_none());
    }
}
