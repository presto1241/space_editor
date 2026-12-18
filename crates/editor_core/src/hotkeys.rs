#![allow(clippy::type_complexity)]
#![allow(clippy::too_many_arguments)]

use bevy::prelude::*;
use bevy::reflect::{GetTypeRegistration, Typed};
use bevy::platform::collections::{HashMap, HashSet};

use space_editor_tabs::EditorFocus;
#[cfg(feature = "persistence_editor")]
use space_persistence::AppPersistenceExt;
use space_persistence::PersistenceRegistry;

use space_editor_tabs::tab_name::TabNameHolder;

pub enum HotkeyContext {
    Global,
    Tab(TabNameHolder),
}

impl HotkeyContext {
    /// True if a hotkey with this context may fire given the current focus.
    pub fn is_active(&self, focus: &EditorFocus) -> bool {
        match self {
            Self::Global => true,
            Self::Tab(tab) => focus.tab.as_ref() == Some(tab),
        }
    }
}

pub trait Hotkey:
    Send
    + Sync
    + Reflect
    + FromReflect
    + GetTypeRegistration
    + Typed
    + TypePath
    + PartialEq
    + Eq
    + Copy
    + std::hash::Hash
    + 'static
{
    fn name(&self) -> String;
    fn context(&self) -> HotkeyContext {
        HotkeyContext::Global
    }
}

#[derive(Resource, Reflect)]
pub struct HotkeySet<T: Hotkey> {
    pub bindings: HashMap<T, Vec<KeyCode>>,
    pub name: String,
}

impl<T> Default for HotkeySet<T>
where
    T: Hotkey,
{
    fn default() -> Self {
        Self {
            bindings: HashMap::new(),
            name: T::short_type_path().to_string(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Modifier {
    Ctrl,
    Shift,
    Alt,
    Super,
}

impl Modifier {
    const ALL: [Self; 4] = [Self::Ctrl, Self::Shift, Self::Alt, Self::Super];

    /// Maps left/right variants onto one modifier.
    fn from_key(key: KeyCode) -> Option<Self> {
        match key {
            KeyCode::ControlLeft | KeyCode::ControlRight => Some(Self::Ctrl),
            KeyCode::ShiftLeft | KeyCode::ShiftRight => Some(Self::Shift),
            KeyCode::AltLeft | KeyCode::AltRight => Some(Self::Alt),
            KeyCode::SuperLeft | KeyCode::SuperRight => Some(Self::Super),
            _ => None,
        }
    }

    /// True if either side's key is held.
    fn is_held(self, input: &ButtonInput<KeyCode>) -> bool {
        let (left, right) = match self {
            Self::Ctrl => (KeyCode::ControlLeft, KeyCode::ControlRight),
            Self::Shift => (KeyCode::ShiftLeft, KeyCode::ShiftRight),
            Self::Alt => (KeyCode::AltLeft, KeyCode::AltRight),
            Self::Super => (KeyCode::SuperLeft, KeyCode::SuperRight),
        };
        input.pressed(left) || input.pressed(right)
    }
}

fn chord_pressed(binding: &[KeyCode], input: &ButtonInput<KeyCode>) -> bool {
    if binding.is_empty() {
        return false;
    }
    let wanted: Vec<Modifier> = binding
        .iter()
        .filter_map(|k| Modifier::from_key(*k))
        .collect();
    let keys: Vec<KeyCode> = binding
        .iter()
        .copied()
        .filter(|k| Modifier::from_key(*k).is_none())
        .collect();

    if !wanted.iter().all(|m| m.is_held(input)) {
        return false;
    }
    if keys.is_empty() {
        return true;
    } // modifier-only: held flag
    if !keys.iter().all(|k| input.pressed(*k)) {
        return false;
    }
    Modifier::ALL
        .iter()
        .all(|m| wanted.contains(m) || !m.is_held(input)) // exact
}

#[derive(Resource, Default)]
pub struct AllHotkeys {
    pub mappers: Vec<
        Box<
            dyn Fn(&mut World, &mut dyn FnMut(&mut World, String, &mut Vec<KeyCode>)) + Send + Sync,
        >,
    >,
    pub global_mapper: Vec<
        Box<
            dyn Fn(&mut World, &mut dyn FnMut(&mut World, &mut dyn UntypedHotkeySet)) + Send + Sync,
        >,
    >,
}

impl AllHotkeys {
    pub fn map(
        &self,
        world: &mut World,
        map_fun: &mut dyn FnMut(&mut World, String, &mut Vec<KeyCode>),
    ) {
        for mapper in &self.mappers {
            mapper(world, map_fun);
        }
    }

    pub fn global_map(
        &self,
        world: &mut World,
        map_fun: &mut dyn FnMut(&mut World, &mut dyn UntypedHotkeySet),
    ) {
        for mapper in &self.global_mapper {
            mapper(world, map_fun);
        }
    }
}

pub trait UntypedHotkeySet {
    fn get_flat_bindings(&mut self) -> Vec<(String, &mut Vec<KeyCode>)>;
    fn get_name(&self) -> &str;
}

impl<T: Hotkey> UntypedHotkeySet for HotkeySet<T> {
    fn get_flat_bindings(&mut self) -> Vec<(String, &mut Vec<KeyCode>)> {
        let mut res = self
            .bindings
            .iter_mut()
            .map(|(k, v)| (k.name(), v))
            .collect::<Vec<_>>();

        res.sort_by(|a, b| a.0.cmp(&b.0));
        res
    }

    fn get_name(&self) -> &str {
        &self.name
    }
}

pub trait HotkeyAppExt {
    fn editor_hotkey<T: Hotkey>(&mut self, key: T, binding: Vec<KeyCode>) -> &mut Self;
}

impl HotkeyAppExt for App {
    fn editor_hotkey<T: Hotkey>(&mut self, key: T, binding: Vec<KeyCode>) -> &mut Self {
        if !self.world().contains_resource::<AllHotkeys>() {
            self.insert_resource(AllHotkeys::default());
        }

        if !self.world().contains_resource::<EditorFocus>() {
            self.insert_resource(EditorFocus::default());
        }

        if !self.world().contains_resource::<HotkeySet<T>>() {
            self.insert_resource(HotkeySet::<T>::default());
            self.init_resource::<ButtonInput<T>>();
            #[cfg(feature = "persistence_editor")]
            {
                if self.world().contains_resource::<PersistenceRegistry>() {
                    self.persistence_resource_with_fn::<HotkeySet<T>>(Box::new(
                        |dst: &mut HotkeySet<T>, src: HotkeySet<T>| {
                            dst.bindings.extend(src.bindings);
                        },
                    ));
                }
            }
            self.add_systems(PreUpdate, hotkey_mapper::<T>);
            self.register_type::<Vec<KeyCode>>();
            self.register_type::<HotkeySet<T>>();
            self.register_type::<HashMap<T, Vec<KeyCode>>>();
            self.register_type::<T>();
            self.world_mut()
                // Safe, was injected in this function
                .resource_mut::<AllHotkeys>()
                .mappers
                .push(Box::new(|w, map_fun| {
                    w.resource_scope::<HotkeySet<T>, _>(|world, mut set| {
                        for (name, binding) in set.get_flat_bindings() {
                            map_fun(world, name, binding);
                        }
                    });
                }));

            self.world_mut()
                // Safe, was injected in this function
                .resource_mut::<AllHotkeys>()
                .global_mapper
                .push(Box::new(|w, map_fun| {
                    w.resource_scope::<HotkeySet<T>, _>(|world, mut set| {
                        map_fun(world, set.as_mut());
                    })
                }))
        }

        let Some(mut set) = self.world_mut().get_resource_mut::<HotkeySet<T>>() else {
            return self;
        };
        set.bindings.insert(key, binding);
        self
    }
}

fn hotkey_mapper<T>(
    bindings: Res<HotkeySet<T>>,
    mut hotkeys: ResMut<ButtonInput<T>>,
    input: Res<ButtonInput<KeyCode>>,
    focus: Res<EditorFocus>,
    // Chords that began while input was blocked, ignored until they are let go
    mut suppressed: Local<HashSet<T>>,
) where
    T: Hotkey,
{
    hotkeys.clear();
    for (key, binding) in bindings.bindings.iter() {
        if !chord_pressed(binding, &input) {
            suppressed.remove(key);
            hotkeys.release(*key);
            continue;
        }

        let active = focus.accepts_hotkeys() && key.context().is_active(&focus);

        // A key that closed a popup must not fire once the popup is gone
        if !active {
            suppressed.insert(*key);
        }
        if suppressed.contains(key) {
            hotkeys.release(*key);
            continue;
        }
        hotkeys.press(*key);
    }
}

/// Run condition that flips on every press of the hotkey, like bevy's `input_toggle_active`.
pub fn hotkey_toggle_active<T: Hotkey>(
    default: bool,
    key: T,
) -> impl FnMut(Res<ButtonInput<T>>) -> bool + Clone {
    let mut active = default;
    move |input: Res<ButtonInput<T>>| {
        if input.just_pressed(key) {
            active = !active;
        }
        active
    }
}

#[cfg(test)]
mod tests {
    use bevy::input::InputPlugin;

    use super::*;

    #[derive(Reflect, Hash, PartialEq, Eq, Clone, Copy, Debug)]
    enum TestKey {
        A,
        B,
    }

    impl Hotkey for TestKey {
        fn name(&self) -> String {
            format!("{:?}", self)
        }
    }

    #[test]
    fn hotkey_tester() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(InputPlugin);

        app.editor_hotkey(TestKey::A, vec![KeyCode::KeyA]);
        app.editor_hotkey(TestKey::B, vec![KeyCode::KeyB]);
        assert_eq!(TestKey::A.name(), "A");

        app.update();
        {
            let mut input = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            input.press(KeyCode::KeyA);
            assert!(input.pressed(KeyCode::KeyA));
        }
        app.update();

        {
            let input = app.world().resource::<ButtonInput<TestKey>>();
            assert_eq!(input.pressed(TestKey::A), true);
        }
    }

    /// Presses A for one frame with the given focus and reports if the hotkey fired.
    fn fires_with(focus: EditorFocus) -> bool {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(InputPlugin);
        app.editor_hotkey(TestKey::A, vec![KeyCode::KeyA]);
        app.insert_resource(focus);
        app.update();

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyA);
        app.update();

        app.world()
            .resource::<ButtonInput<TestKey>>()
            .pressed(TestKey::A)
    }

    #[test]
    fn hotkeys_fire_when_nothing_else_has_focus() {
        assert!(fires_with(EditorFocus::default()));
    }

    #[test]
    fn typing_blocks_hotkeys() {
        let mut focus = EditorFocus::default();
        focus.typing = true;
        assert!(!fires_with(focus));
    }

    #[test]
    fn open_popup_blocks_hotkeys() {
        let mut focus = EditorFocus::default();
        focus.popup_open = true;
        assert!(!fires_with(focus));
    }

    #[test]
    fn focused_window_blocks_hotkeys() {
        let mut focus = EditorFocus::default();
        focus.keyboard_layer = Some(bevy_egui::egui::LayerId::new(
            bevy_egui::egui::Order::Middle,
            bevy_egui::egui::Id::new("window"),
        ));
        assert!(!fires_with(focus));
    }

    /// Builds an app with hotkey A bound to the A key and runs one frame.
    fn hotkey_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(InputPlugin);
        app.editor_hotkey(TestKey::A, vec![KeyCode::KeyA]);
        app.update();
        app
    }

    fn hotkey_state(app: &App) -> (bool, bool) {
        let input = app.world().resource::<ButtonInput<TestKey>>();
        (input.pressed(TestKey::A), input.just_pressed(TestKey::A))
    }

    #[test]
    fn key_held_through_a_popup_closing_does_not_fire() {
        let mut app = hotkey_app();
        app.world_mut().resource_mut::<EditorFocus>().popup_open = true;
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyA);
        app.update();
        assert_eq!(hotkey_state(&app), (false, false));

        // The popup closes while the key is still down
        app.world_mut().resource_mut::<EditorFocus>().popup_open = false;
        app.update();
        assert_eq!(hotkey_state(&app), (false, false));
    }

    #[test]
    fn suppressed_key_fires_again_after_a_fresh_press() {
        let mut app = hotkey_app();
        app.world_mut().resource_mut::<EditorFocus>().popup_open = true;
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyA);
        app.update();
        app.world_mut().resource_mut::<EditorFocus>().popup_open = false;
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyA);
        app.update();

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyA);
        app.update();
        assert_eq!(hotkey_state(&app), (true, true));
    }

    #[test]
    fn key_held_when_input_is_blocked_stops_firing() {
        let mut app = hotkey_app();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyA);
        app.update();
        assert_eq!(hotkey_state(&app), (true, true));

        app.world_mut().resource_mut::<EditorFocus>().popup_open = true;
        app.update();
        assert_eq!(hotkey_state(&app), (false, false));
    }

    #[test]
    fn toggle_flips_on_each_press() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(InputPlugin);
        app.editor_hotkey(TestKey::A, vec![KeyCode::KeyA]);
        let mut condition = IntoSystem::into_system(hotkey_toggle_active(false, TestKey::A));
        condition.initialize(app.world_mut());

        app.update();
        assert!(!condition.run((), app.world_mut()).unwrap());

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyA);
        app.update();
        assert!(condition.run((), app.world_mut()).unwrap());

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .release(KeyCode::KeyA);
        app.update();
        assert!(condition.run((), app.world_mut()).unwrap());

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyA);
        app.update();
        assert!(!condition.run((), app.world_mut()).unwrap());
    }
}
