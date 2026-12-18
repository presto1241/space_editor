use std::sync::Arc;

use bevy::{
    prelude::*,
    world_serialization::{WorldInstanceReady, WorldInstanceSpawner},
};

type HookFn = dyn Fn(&EntityRef, &mut EntityCommands) + Send + Sync + 'static;

/// Runs a callback on every entity of the world instance spawned under this entity.
/// Replacement for the old `bevy-scene-hook` crate.
#[derive(Component, Clone)]
pub struct SceneHook {
    hook: Arc<HookFn>,
}

impl SceneHook {
    /// Creates a hook from a callback that gets each spawned entity and its commands
    pub fn new<F>(hook: F) -> Self
    where
        F: Fn(&EntityRef, &mut EntityCommands) + Send + Sync + 'static,
    {
        Self {
            hook: Arc::new(hook),
        }
    }
}

/// Plugin that runs [`SceneHook`]s once their world instance is ready
pub struct HookPlugin;

impl Plugin for HookPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(run_scene_hooks);
    }
}

/// Applies the hook to each entity of the instance, then removes it so it only runs once
fn run_scene_hooks(
    ready: On<WorldInstanceReady>,
    hooks: Query<&SceneHook>,
    spawner: Res<WorldInstanceSpawner>,
    world: &World,
    mut commands: Commands,
) {
    let Ok(hook) = hooks.get(ready.entity) else {
        return;
    };

    for entity in spawner.iter_instance_entities(ready.instance_id) {
        let Ok(entity_ref) = world.get_entity(entity) else {
            continue;
        };
        let mut entity_commands = commands.entity(entity);
        (hook.hook)(&entity_ref, &mut entity_commands);
    }

    commands.entity(ready.entity).remove::<SceneHook>();
}
