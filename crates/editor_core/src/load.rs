use bevy::{ecs::entity::EntityHashMap, prelude::*};
use space_shared::{toast::ToastMessage, *};

use crate::EditorLoader;

pub fn load_listener(world: &mut World) {
    // AppTypeRegistry and are injected in Startup
    let app_registry = world.resource::<AppTypeRegistry>().clone();
    let Some(load_server) = world.get_resource::<EditorLoader>().cloned() else {
        error!("Failed to get Editor Loader");
        return;
    };
    let mut prefab;
    {
        let assets = world.resource::<Assets<DynamicWorld>>();
        if let Some(scene) = &load_server.scene {
            if let Some(scene) = assets.get(scene) {
                let type_registry = app_registry.read();
                let Ok(scene) = WorldAsset::from_dynamic_world(scene, &type_registry) else {
                    return;
                };
                // Round trip through a world is how we get an owned copy of the dynamic world
                prefab = DynamicWorld::from_world_asset(&scene, &type_registry);
            } else {
                return;
            }
        } else {
            return;
        }
    }
    let Some(mut editor_loader) = world.get_resource_mut::<EditorLoader>() else {
        world.write_message(ToastMessage::new(
            "Failed to get prefab loader",
            egui_toast::ToastKind::Error,
        ));
        return;
    };
    editor_loader.scene = None;

    let mut query = world.query_filtered::<(Entity, Option<&Name>), With<PrefabMarker>>();
    let mark_to_delete: Vec<_> = query
        .iter(world)
        .map(|(e, name)| (e, name.cloned()))
        .collect();
    for (entity, name) in mark_to_delete {
        let mut despawned = false;
        if let Ok(e) = world.get_entity_mut(entity) {
            e.despawn();
            despawned = true;
        }

        if despawned {
            world.write_message(ToastMessage::new(
                &if name.is_some() {
                    format!(
                        "Despawning {}: {:?}",
                        name.unwrap_or_else(|| Name::from(format!("{entity:?}"))),
                        entity
                    )
                } else {
                    format!("Despawning {:?}", entity)
                },
                egui_toast::ToastKind::Warning,
            ));
        }
    }

    for entity in &mut prefab.entities {
        entity.components.push(Box::new(PrefabMarker));
    }

    let mut map = EntityHashMap::default();
    let res = prefab.write_to_world(world, &mut map);
    match res {
        Ok(_) => {
            world.write_message(ToastMessage::new(
                "Prefab loaded successfully",
                egui_toast::ToastKind::Success,
            ));
        }
        Err(err) => {
            world.write_message(ToastMessage::new(
                &format!("Failed to create scene:\n{err}"),
                egui_toast::ToastKind::Error,
            ));
            bevy::log::error!("{}", err)
        }
    }
}
