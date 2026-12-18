use crate::global_hotkeys::EditorGlobalHotkey;
use crate::*;
use bevy::{
    picking::{
        events::PointerPress,
        mesh_picking::{ray_cast::RayCastVisibility, MeshPickingPlugin, MeshPickingSettings},
        pointer::PointerButton,
    },
    prelude::*,
};

pub struct EditorPickingPlugin;

impl Plugin for EditorPickingPlugin {
    #[cfg(not(tarpaulin_include))]
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<MeshPickingPlugin>() {
            app.add_plugins(MeshPickingPlugin);
        }

        // Only marked cameras and Pickable entities take part. Hidden selection
        // helpers (icon spheres) must still be hit, so visibility is ignored
        app.insert_resource(MeshPickingSettings {
            require_markers: true,
            ray_cast_visibility: RayCastVisibility::Any,
        });

        app.add_systems(
            PostUpdate,
            (
                auto_add_picking,
                // The gizmo claims the pointer inside the egui pass, so selection has to wait for it
                select_listener
                    .after(UiSystemSet)
                    .after(bevy_egui::EguiPostUpdateSet::EndPass),
            )
                .run_if(in_state(EditorState::Editor)),
        );
        app.add_systems(PostUpdate, auto_add_picking_dummy);
    }
}

pub fn auto_add_picking(
    mut commands: Commands,
    query: Query<Entity, (With<PrefabMarker>, Without<Pickable>)>,
) {
    for e in query.iter() {
        commands.entity(e).insert(Pickable::default());
    }
}

//Auto add picking for each child to propagate picking event up to prefab entity
pub fn auto_add_picking_dummy(
    mut commands: Commands,
    query: Query<(Entity, &Mesh3d), AutoAddQueryFilter>,
    meshs: Res<Assets<Mesh>>,
) {
    for (e, mesh) in query.iter() {
        //Only meshed entity need to be pickable
        if let Some(mesh) = meshs.get(&mesh.0) {
            if mesh.primitive_topology() == PrimitiveTopology::TriangleList {
                commands.entity(e).insert(Pickable::default());
            }
        }
    }
}

pub fn select_listener(
    mut commands: Commands,
    query: Query<Entity, With<Selected>>,
    // may need to be optimized a bit so that there is less overlap
    prefabs: Query<Entity, With<PrefabMarker>>,
    parents: Query<&ChildOf>,
    mut events: MessageReader<PointerPress>,
    pan_orbit_state: ResMut<EditorCameraEnabled>,
    keyboard: Res<ButtonInput<KeyCode>>,
) {
    if !pan_orbit_state.0 {
        events.clear();
        return;
    }

    // Walk up from the hit entity until we find the prefab that owns it
    let mut stack = events
        .read()
        .map(|event| (event.entity, event.button))
        .collect::<Vec<_>>();

    while let Some((hit, button)) = stack.pop() {
        info!("Select Event: {:?}", hit);

        if let Ok(entity) = prefabs.get(hit) {
            match button {
                PointerButton::Primary => {
                    commands.entity(entity).insert(Selected);
                    if !keyboard.pressed(KeyCode::ShiftLeft) {
                        for e in query.iter() {
                            commands.entity(e).remove::<Selected>();
                        }
                    }
                }
                PointerButton::Secondary => { /*Show context menu?*/ }
                PointerButton::Middle => {}
            }
        } else if let Ok(parent) = parents.get(hit) {
            stack.push((parent.parent(), button));
        }
    }
}

pub fn delete_selected(
    mut commands: Commands,
    query: Query<Entity, With<Selected>>,
    hotkeys: Res<ButtonInput<EditorGlobalHotkey>>,
) {
    let delete = hotkeys.just_pressed(EditorGlobalHotkey::DeleteSelected)
        || hotkeys.just_pressed(EditorGlobalHotkey::DeleteSelectedAlt);
    if !delete {
        return;
    }

    for entity in query.iter() {
        info!("Delete Entity: {entity:?}");
        commands.entity(entity).despawn();
    }
}
