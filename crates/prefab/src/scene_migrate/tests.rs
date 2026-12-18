use bevy::{
    camera::{Camera, Camera3d, Projection},
    ecs::reflect::ReflectComponent,
    light::DirectionalLight,
    prelude::*,
    reflect::{TypeRegistry, serde::TypedReflectDeserializer},
    world_serialization::serde::WorldDeserializer,
};
use serde::de::DeserializeSeed;

use super::{
    Change, MigrateOptions, MigrationReport, UnresolvedPolicy, migrate_scene, ron_ast,
};

/// A component with the kinds of field whose datatype can change between versions.
#[derive(Component, Reflect, Default, Debug, PartialEq)]
#[reflect(Component, Default)]
struct Mixed {
    ratio: f32,
    count: u32,
    maybe: Option<f32>,
    enabled: bool,
}

fn registry() -> TypeRegistry {
    let mut registry = TypeRegistry::default();
    registry.register::<Name>();
    registry.register::<Transform>();
    registry.register::<Visibility>();
    registry.register::<Camera>();
    registry.register::<Camera3d>();
    registry.register::<Projection>();
    registry.register::<DirectionalLight>();
    registry.register::<Mixed>();
    registry
}

fn scene_with(component: &str, value: &str) -> String {
    format!(
        "(resources: {{}}, entities: {{ 1: (components: {{ \"{component}\": {value} }}) }})"
    )
}

fn migrate(text: &str) -> (ron_ast::Node, MigrationReport) {
    let migration = migrate_scene(text, &registry(), &MigrateOptions::default()).unwrap();
    (ron_ast::parse(&migration.text).unwrap(), migration.report)
}

/// The component entries of entity 1 after migration.
fn components(node: &ron_ast::Node) -> &ron_ast::Node {
    let entities = node.field("entities").unwrap();
    let ron_ast::Node::Map(entries) = entities else {
        panic!("entities is not a map");
    };
    entries[0].1.field("components").unwrap()
}

fn has(report: &MigrationReport, wanted: impl Fn(&Change) -> bool) -> bool {
    report.changes.iter().any(wanted)
}

#[test]
fn renames_a_type_that_moved_crates() {
    let (node, report) = migrate(&scene_with("bevy_render::view::visibility::Visibility", "Inherited"));
    let visibility = components(&node).entry("bevy_camera::visibility::Visibility");
    assert_eq!(visibility, Some(&ron_ast::Node::Ident("Inherited".into())));
    assert!(has(&report, |c| matches!(c, Change::RenamedType { .. })));
}

#[test]
fn leaves_current_type_paths_alone() {
    let (_, report) = migrate(&scene_with(
        "bevy_transform::components::transform::Transform",
        "(translation: (0.0, 0.0, 0.0), rotation: (0.0, 0.0, 0.0, 1.0), scale: (1.0, 1.0, 1.0))",
    ));
    assert!(report.is_clean(), "{:?}", report.changes);
}

#[test]
fn old_named_vectors_become_positional_but_colors_stay_named() {
    let (node, report) = migrate(&scene_with(
        "bevy_transform::components::transform::Transform",
        "(translation: (x: 1.0, y: 2.0, z: 3.0), rotation: (x: 0.0, y: 0.0, z: 0.0, w: 1.0), scale: (x: 1.0, y: 1.0, z: 1.0))",
    ));
    let transform = components(&node)
        .entry("bevy_transform::components::transform::Transform")
        .unwrap();
    let ron_ast::Node::Tuple { items, .. } = transform.field("translation").unwrap() else {
        panic!("translation should be positional");
    };
    assert_eq!(items.len(), 3);
    assert_eq!(items[2], ron_ast::Node::Number("3.0".into()));
    assert!(!report.is_clean());

    // The old Rgba struct variant becomes Srgba wrapping a still-named struct
    let (node, _) = migrate(&scene_with(
        "bevy_pbr::light::directional_light::DirectionalLight",
        "(color: Rgba(red: 1.0, green: 0.5, blue: 0.0, alpha: 1.0), illuminance: 1000.0)",
    ));
    let light = components(&node)
        .entry("bevy_light::directional_light::DirectionalLight")
        .unwrap();
    let ron_ast::Node::Tuple { name, items } = light.field("color").unwrap() else {
        panic!("color should be a tuple variant");
    };
    assert_eq!(name.as_deref(), Some("Srgba"));
    assert_eq!(items[0].field("green"), Some(&ron_ast::Node::Number("0.5".into())));
}

#[test]
fn old_name_struct_becomes_a_string() {
    let (node, _) = migrate(&scene_with(
        "bevy_core::name::Name",
        "(hash: 14419212950200963620, name: \"Light\")",
    ));
    assert_eq!(
        components(&node).entry("bevy_ecs::name::Name"),
        Some(&ron_ast::Node::Str("Light".into()))
    );
}

#[test]
fn bool_becomes_the_matching_enum_variant() {
    let (node, report) = migrate(&scene_with(
        "bevy_render::camera::camera::Camera",
        "(order: 0, is_active: true, msaa_writeback: true)",
    ));
    let camera = components(&node).entry("bevy_camera::camera::Camera").unwrap();
    assert_eq!(camera.field("msaa_writeback"), Some(&ron_ast::Node::Ident("Auto".into())));
    assert!(has(&report, |c| matches!(c, Change::Converted { to, .. } if to == "Auto")));

    let (node, _) = migrate(&scene_with(
        "bevy_render::camera::camera::Camera",
        "(msaa_writeback: false)",
    ));
    let camera = components(&node).entry("bevy_camera::camera::Camera").unwrap();
    assert_eq!(camera.field("msaa_writeback"), Some(&ron_ast::Node::Ident("Off".into())));
}

#[test]
fn removed_fields_are_dropped_and_reported() {
    let (node, report) = migrate(&scene_with(
        "bevy_render::camera::camera::Camera",
        "(order: 3, hdr: false)",
    ));
    let camera = components(&node).entry("bevy_camera::camera::Camera").unwrap();
    assert_eq!(camera.field("order"), Some(&ron_ast::Node::Number("3".into())));
    assert!(camera.field("hdr").is_none());
    assert!(!report.is_clean());
}

#[test]
fn renamed_fields_follow_the_alias_table() {
    let (node, report) = migrate(&scene_with(
        "bevy_pbr::light::directional_light::DirectionalLight",
        "(illuminance: 10000.0, shadows_enabled: true)",
    ));
    let light = components(&node)
        .entry("bevy_light::directional_light::DirectionalLight")
        .unwrap();
    assert_eq!(light.field("shadow_maps_enabled"), Some(&ron_ast::Node::Bool(true)));
    assert!(light.field("shadows_enabled").is_none());
    assert!(has(&report, |c| matches!(c, Change::RenamedField { .. })));
}

#[test]
fn gltf_material_paths_point_at_the_standard_material() {
    let scene = |path: &str| {
        scene_with(
            "space_prefab::component::AssetMaterial",
            &format!("(path: \"{path}\")"),
        )
    };
    let path_of = |node: &ron_ast::Node| {
        let component = components(node).entry("space_prefab::component::AssetMaterial");
        component.unwrap().field("path").unwrap().as_str().unwrap().to_string()
    };

    let (node, report) = migrate(&scene("models/low_poly_fighter_2.gltf#Material1"));
    assert_eq!(path_of(&node), "models/low_poly_fighter_2.gltf#Material1/std");
    assert!(has(&report, |c| matches!(c, Change::Converted { .. })));

    // Windows separators from scenes authored there
    let (node, _) = migrate(&scene("models\\\\fighter.gltf#Material2"));
    assert_eq!(path_of(&node), "models/fighter.gltf#Material2/std");

    // Already pointing at the sub-asset, or not a material label at all
    for untouched in [
        "models/a.gltf#Material1/std",
        "models/a.gltf#DefaultMaterial/std",
        "models/a.gltf#Mesh0/Primitive0",
        "textures/plain.png",
    ] {
        let (node, report) = migrate(&scene(untouched));
        assert_eq!(path_of(&node), untouched);
        assert!(!has(&report, |c| matches!(c, Change::Converted { .. })));
    }
}

#[test]
fn camera3d_clear_color_moves_onto_camera() {
    let text = "(resources: {}, entities: { 1: (components: {
        \"bevy_render::camera::camera::Camera\": (order: 1),
        \"bevy_core_pipeline::core_3d::camera_3d::Camera3d\": (clear_color: Default, depth_load_op: Clear(0.0)),
    })})";
    let (node, report) = migrate(text);
    let camera = components(&node).entry("bevy_camera::camera::Camera").unwrap();
    assert_eq!(camera.field("clear_color"), Some(&ron_ast::Node::Ident("Default".into())));
    let camera3d = components(&node).entry("bevy_camera::components::Camera3d").unwrap();
    assert!(camera3d.field("clear_color").is_none());
    assert!(has(&report, |c| matches!(c, Change::MovedField { .. })));
}

#[test]
fn integers_widen_to_floats_and_options_wrap() {
    let (node, report) = migrate(&scene_with(
        &std::any::type_name::<Mixed>().replace("::{{closure}}", ""),
        "(ratio: 2, count: 3.0, maybe: 4.5, enabled: 1)",
    ));
    let mixed = components(&node)
        .entry(<Mixed as bevy::reflect::TypePath>::type_path())
        .unwrap();
    assert_eq!(mixed.field("ratio"), Some(&ron_ast::Node::Number("2.0".into())));
    assert_eq!(mixed.field("count"), Some(&ron_ast::Node::Number("3".into())));
    assert_eq!(
        mixed.field("maybe"),
        Some(&ron_ast::Node::some(ron_ast::Node::Number("4.5".into())))
    );
    assert_eq!(mixed.field("enabled"), Some(&ron_ast::Node::Bool(true)));
    assert!(report.changes.len() >= 4);
}

#[test]
fn unit_structs_and_emptied_structs_survive() {
    // PrefabMarker is a unit struct, and Mixed shows a struct left with no fields
    let (node, report) = migrate(&scene_with(<Mixed as bevy::reflect::TypePath>::type_path(), "()"));
    assert!(components(&node).entry(<Mixed as bevy::reflect::TypePath>::type_path()).is_some());
    assert!(report.is_clean(), "{:?}", report.changes);
}

#[test]
fn a_value_that_cannot_convert_is_dropped_not_guessed() {
    let (node, report) = migrate(&scene_with(
        <Mixed as bevy::reflect::TypePath>::type_path(),
        "(ratio: \"fast\", count: 1.5)",
    ));
    let mixed = components(&node)
        .entry(<Mixed as bevy::reflect::TypePath>::type_path())
        .unwrap();
    assert!(mixed.field("ratio").is_none());
    assert!(mixed.field("count").is_none());
    assert!(has(&report, |c| matches!(c, Change::ConversionFailed { .. })));
}

#[test]
fn unresolved_types_follow_the_policy() {
    let text = scene_with("some_game::PlayerController", "(speed: 1.0)");

    let kept = migrate_scene(&text, &registry(), &MigrateOptions::default()).unwrap();
    assert!(kept.text.contains("some_game::PlayerController"));
    assert_eq!(kept.report.unresolved_types(), vec!["some_game::PlayerController"]);

    let dropped = migrate_scene(
        &text,
        &registry(),
        &MigrateOptions {
            unresolved: UnresolvedPolicy::Drop,
        },
    )
    .unwrap();
    assert!(!dropped.text.contains("some_game::PlayerController"));
    assert_eq!(dropped.report.unresolved_types(), vec!["some_game::PlayerController"]);
}

#[test]
fn migrating_twice_changes_nothing_the_second_time() {
    let text = scene_with(
        "bevy_render::camera::camera::Camera",
        "(order: 3, hdr: false, msaa_writeback: true)",
    );
    let first = migrate_scene(&text, &registry(), &MigrateOptions::default()).unwrap();
    let second = migrate_scene(&first.text, &registry(), &MigrateOptions::default()).unwrap();
    assert!(second.report.is_clean(), "{:?}", second.report.changes);
    assert_eq!(first.text, second.text);
}

/// Every shipped scene must survive parse, print, parse unchanged.
#[test]
fn real_scenes_round_trip_through_the_ast() {
    let mut checked = 0;
    for (path, text) in real_scenes() {
        let node = ron_ast::parse(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let again = ron_ast::parse(&ron_ast::print(&node)).unwrap();
        assert_eq!(node, again, "{}", path.display());
        checked += 1;
    }
    assert!(checked > 0, "no scenes found to check");
}

/// Total component entries across every entity of a scene.
fn component_count(root: &ron_ast::Node) -> usize {
    let Some(ron_ast::Node::Map(entities)) = root.field("entities") else {
        return 0;
    };
    entities
        .iter()
        .filter_map(|(_, entity)| entity.field("components"))
        .map(|components| match components {
            ron_ast::Node::Map(entries) => entries.len(),
            _ => 0,
        })
        .sum()
}

/// Reads every parseable scene under `assets/`.
fn real_scenes() -> Vec<(std::path::PathBuf, String)> {
    let root = fixtures_dir();
    let mut found = Vec::new();
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if !path.to_string_lossy().ends_with(".scn.ron") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            // LFS pointer files are not scenes
            if text.starts_with("version https://git-lfs") {
                continue;
            }
            // A committed merge conflict can't be parsed by anything, so name it and move on
            if text.lines().any(|l| l.starts_with("<<<<<<<")) {
                eprintln!("skipping {} (unresolved merge conflict)", path.display());
                continue;
            }
            found.push((path, text));
        }
    }
    found.sort();
    found
}

/// The real thing: migrate every shipped scene and load it with Bevy's own deserializer.
#[test]
fn migrated_real_scenes_load_with_the_bevy_deserializer() {
    use crate::component::{
        AssetMaterial, AssetMesh, GltfPrefab, camera::PlaymodeCamera, material::MaterialPrefab,
        shape::MeshPrimitive3dPrefab,
    };
    use crate::save::ChildrenPrefab;
    use space_shared::PrefabMarker;

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, AssetPlugin::default()));
    {
        let mut registry = app.world().resource::<AppTypeRegistry>().write();
        registry.register::<Name>();
        registry.register::<Transform>();
        registry.register::<Visibility>();
        registry.register::<Camera>();
        registry.register::<Camera3d>();
        registry.register::<Projection>();
        registry.register::<DirectionalLight>();
        registry.register::<PrefabMarker>();
        registry.register::<MaterialPrefab>();
        registry.register::<MeshPrimitive3dPrefab>();
        registry.register::<ChildrenPrefab>();
        registry.register::<GltfPrefab>();
        registry.register::<AssetMesh>();
        registry.register::<AssetMaterial>();
        registry.register::<PlaymodeCamera>();
    }
    let mut loader = app.world().resource::<AssetServer>().clone();
    let registry = app.world().resource::<AppTypeRegistry>().read();

    let options = MigrateOptions {
        // Physics and game types live outside this workspace, so they can't be registered here
        unresolved: UnresolvedPolicy::Drop,
    };

    let mut failures = Vec::new();
    let mut loaded = 0;
    for (path, text) in real_scenes() {
        let migration = migrate_scene(&text, &registry, &options).unwrap();

        // Migrated output must already be current, or the migrator isn't stable
        let again = migrate_scene(&migration.text, &registry, &options).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        for change in &again.report.changes {
            failures.push(format!("{name}: not idempotent: {change}"));
        }

        // Nothing may vanish except external types that were asked to be dropped
        let before = component_count(&ron_ast::parse(&text).unwrap());
        let after = component_count(&ron_ast::parse(&migration.text).unwrap());
        let unresolved = migration
            .report
            .changes
            .iter()
            .filter(|c| matches!(c, Change::UnresolvedType { .. }))
            .count();
        let added = migration
            .report
            .changes
            .iter()
            .filter(|c| matches!(c, Change::MovedField { to, .. } if to == "Hdr"))
            .count();
        if after + unresolved != before + added {
            failures.push(format!(
                "{name}: {before} components before, {after} after, {unresolved} unresolved, {added} added"
            ));
        }

        // Data loss that isn't just an external game type
        for change in &migration.report.changes {
            if matches!(change, Change::ConversionFailed { .. } | Change::AmbiguousType { .. }) {
                failures.push(format!("{name}: lost data: {change}"));
            }
        }

        let deserializer = WorldDeserializer {
            type_registry: &registry,
            load_from_path: &mut loader,
        };
        let mut ron = ron::de::Deserializer::from_str(&migration.text).unwrap();
        match deserializer.deserialize(&mut ron) {
            Ok(world) => {
                loaded += 1;
                eprintln!(
                    "{}: loaded {} entities, {} changes",
                    path.file_name().unwrap().to_string_lossy(),
                    world.entities.len(),
                    migration.report.changes.len()
                );
            }
            Err(error) => failures.push(format!("{}: {error}", path.display())),
        }
    }

    assert!(failures.is_empty(), "scenes that failed to load:\n{}", failures.join("\n"));
    assert!(loaded > 0);

    // Keep the unused-import lint quiet for the helper types used above
    let _ = (std::any::type_name::<ReflectComponent>(), std::any::type_name::<TypedReflectDeserializer>());
}


/// Frozen copies of the shipped scenes as the 0.14 editor wrote them.
///
/// The live `assets/` scenes get migrated in place, so tests can't use them as "old" scenes.
fn fixtures_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/scene_migrate/fixtures")
}

/// A registry holding the types the shipped scenes use.
fn scene_types(registry: &mut TypeRegistry) {
    use crate::component::{
        camera::PlaymodeCamera, material::MaterialPrefab, shape::MeshPrimitive3dPrefab,
    };
    use space_shared::PrefabMarker;
    registry.register::<Name>();
    registry.register::<Transform>();
    registry.register::<Visibility>();
    registry.register::<PrefabMarker>();
    registry.register::<MaterialPrefab>();
    registry.register::<MeshPrimitive3dPrefab>();
    registry.register::<PlaymodeCamera>();
}

#[test]
fn current_scenes_are_returned_untouched() {
    use std::borrow::Cow;
    let mut registry = TypeRegistry::default();
    scene_types(&mut registry);
    let text = super::Stamp::apply("(resources: {}, entities: {})");

    let upgrade = super::upgrade_scene(&text, &registry, &MigrateOptions::default()).unwrap();
    assert!(!upgrade.was_migrated());
    assert!(matches!(upgrade.text, Cow::Borrowed(t) if std::ptr::eq(t, text.as_str())));
    assert!(upgrade.report.is_clean());
}

#[test]
fn legacy_scenes_are_migrated_and_stamped_once() {
    let mut registry = TypeRegistry::default();
    scene_types(&mut registry);
    let legacy = scene_with("bevy_render::view::visibility::Visibility", "Inherited");

    let first = super::upgrade_scene(&legacy, &registry, &MigrateOptions::default()).unwrap();
    assert!(first.was_migrated());
    assert_eq!(first.verdict, super::Verdict::Legacy);
    assert_eq!(super::Stamp::verdict_for(&first.text), super::Verdict::Current);

    // The stamped output is current, so the second run doesn't even parse it
    let second = super::upgrade_scene(&first.text, &registry, &MigrateOptions::default()).unwrap();
    assert!(!second.was_migrated());
}

/// Builds an app that loads scenes from the repo's assets folder.
fn asset_app(with_migrating_loader: bool) -> App {
    asset_app_in(fixtures_dir(), with_migrating_loader)
}

fn asset_app_in(dir: std::path::PathBuf, with_migrating_loader: bool) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin {
            file_path: dir.to_string_lossy().to_string(),
            ..default()
        },
        bevy::world_serialization::WorldSerializationPlugin,
    ));
    scene_types(&mut app.world().resource::<AppTypeRegistry>().write());
    if with_migrating_loader {
        app.add_plugins(super::loader::SceneMigrationPlugin);
    }
    app
}

/// Loads a scene through the real asset server and says how it ended.
fn load_state(app: &mut App, path: &str) -> bevy::asset::LoadState {
    let handle: Handle<bevy::world_serialization::DynamicWorld> =
        app.world().resource::<AssetServer>().load(path.to_string());
    for _ in 0..500 {
        app.update();
        let state = app.world().resource::<AssetServer>().load_state(&handle);
        if matches!(state, bevy::asset::LoadState::Loaded | bevy::asset::LoadState::Failed(_)) {
            return state;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    app.world().resource::<AssetServer>().load_state(&handle)
}

#[test]
fn asset_server_loads_a_legacy_scene_through_the_migrating_loader() {
    // legacy/gate.scn.ron is a real 0.14 scene with no stamp
    let mut app = asset_app(true);
    let state = load_state(&mut app, "legacy/gate.scn.ron");
    assert!(matches!(state, bevy::asset::LoadState::Loaded), "{state:?}");

    // The user is told, once, that the scene was migrated on load
    let notices = app.world().resource::<super::loader::MigrationNotices>().drain();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].text.contains("gate.scn.ron"));
}

#[test]
fn a_current_scene_loads_silently() {
    let dir = scratch("current_scene");
    let text = super::Stamp::apply(&scene_with("bevy_ecs::name::Name", "\"x\""));
    std::fs::write(dir.join("ok.scn.ron"), text).unwrap();

    let mut app = asset_app_in(dir, true);
    let state = load_state(&mut app, "ok.scn.ron");
    assert!(matches!(state, bevy::asset::LoadState::Loaded), "{state:?}");
    assert!(app.world().resource::<super::loader::MigrationNotices>().drain().is_empty());
}

#[test]
fn a_current_scene_with_unknown_game_types_still_opens() {
    // This is what a batch-migrated project looks like in an editor without the game's types
    let dir = scratch("unknown_types");
    let text = super::Stamp::apply(
        "(resources: {}, entities: { 1: (components: { \"bevy_ecs::name::Name\": \"x\", \"some_game::PlayerController\": (speed: 1.0) }) })",
    );
    std::fs::write(dir.join("game.scn.ron"), text).unwrap();

    let mut app = asset_app_in(dir, true);
    let state = load_state(&mut app, "game.scn.ron");
    assert!(matches!(state, bevy::asset::LoadState::Loaded), "{state:?}");

    let notices = app.world().resource::<super::loader::MigrationNotices>().drain();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].text.contains("unknown component types"));
}

#[test]
fn a_current_scene_with_real_errors_still_fails() {
    // The fallback must not hide a genuinely broken scene
    let dir = scratch("broken_scene");
    let text = super::Stamp::apply("(resources: {}, entities: { 1: (components: { \"bevy_ecs::name::Name\": 12 }) })");
    std::fs::write(dir.join("bad.scn.ron"), text).unwrap();

    let mut app = asset_app_in(dir, true);
    let state = load_state(&mut app, "bad.scn.ron");
    assert!(matches!(state, bevy::asset::LoadState::Failed(_)), "{state:?}");
}

#[test]
fn the_same_legacy_scene_fails_in_plain_bevy() {
    // Proves the migrating loader is what makes the difference
    let mut app = asset_app(false);
    let state = load_state(&mut app, "legacy/gate.scn.ron");
    assert!(matches!(state, bevy::asset::LoadState::Failed(_)), "{state:?}");
}

/// A scratch folder inside the repo's target dir.
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/scene_migrate_tests")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn batch_migration_backs_up_rewrites_and_is_stable() {
    use super::project::{migrate_project, FileResult};
    let mut registry = TypeRegistry::default();
    scene_types(&mut registry);

    let dir = scratch("batch");
    let original = std::fs::read_to_string(fixtures_dir().join("legacy/gate.scn.ron")).unwrap();
    std::fs::write(dir.join("gate.scn.ron"), &original).unwrap();
    std::fs::write(dir.join("conflict.scn.ron"), "<<<<<<< HEAD\n(a: 1)\n").unwrap();
    let options = MigrateOptions::default();

    // A dry run reports but writes nothing
    let dry = migrate_project(&dir, &registry, &options, true);
    assert!(dry.iter().any(|o| matches!(o.result, FileResult::Migrated { backup: None, .. })));
    assert_eq!(std::fs::read_to_string(dir.join("gate.scn.ron")).unwrap(), original);
    assert!(!dir.join("gate.scn.ron.bak").exists());

    let real = migrate_project(&dir, &registry, &options, false);
    assert!(real.iter().any(|o| matches!(o.result, FileResult::Skipped(_))), "conflict not skipped");
    assert!(real.iter().any(|o| matches!(o.result, FileResult::Migrated { backup: Some(_), .. })));
    assert_eq!(std::fs::read_to_string(dir.join("gate.scn.ron.bak")).unwrap(), original);
    let migrated = std::fs::read_to_string(dir.join("gate.scn.ron")).unwrap();
    assert_eq!(super::Stamp::verdict_for(&migrated), super::Verdict::Current);
    assert!(migrated.contains("bevy_ecs::name::Name"));

    // Second run: nothing to do, and the backup is not overwritten
    let again = migrate_project(&dir, &registry, &options, false);
    assert!(again.iter().any(|o| matches!(o.result, FileResult::Untouched(_))));
    assert_eq!(std::fs::read_to_string(dir.join("gate.scn.ron.bak")).unwrap(), original);
    assert!(!dir.join("gate.scn.ron.bak.1").exists());
}

#[test]
fn every_shipped_scene_loads_through_the_asset_server() {
    // The live scenes are what users open, so they must always load, migrated or not
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut checked = 0;
    for (path, text) in scenes_in(&assets.join("scenes")) {
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let mut app = asset_app_in(assets.clone(), true);
        let state = load_state(&mut app, &format!("scenes/{name}"));
        assert!(matches!(state, bevy::asset::LoadState::Loaded), "{name}: {state:?} ({} bytes)", text.len());
        checked += 1;
    }
    assert!(checked > 0, "no shipped scenes found");
}

/// Parseable `.scn.ron` files directly inside a folder (not backups, LFS pointers or conflicts).
fn scenes_in(dir: &std::path::Path) -> Vec<(std::path::PathBuf, String)> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.to_string_lossy().ends_with(".scn.ron") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if text.starts_with("version https://git-lfs") || text.lines().any(|l| l.starts_with("<<<<<<<")) {
            continue;
        }
        found.push((path, text));
    }
    found.sort();
    found
}

#[test]
fn a_failed_scene_load_raises_an_error_toast() {
    use space_shared::toast::{ToastKind, ToastMessage};
    let mut app = asset_app_in(scratch("missing_scene"), true);
    app.add_message::<ToastMessage>();

    let state = load_state(&mut app, "nope.scn.ron");
    assert!(matches!(state, bevy::asset::LoadState::Failed(_)), "{state:?}");
    // Let the reporting system see the failure
    app.update();

    let toasts: Vec<_> = app
        .world_mut()
        .resource_mut::<bevy::ecs::message::Messages<ToastMessage>>()
        .drain()
        .collect();
    assert_eq!(toasts.len(), 1);
    assert!(matches!(toasts[0].kind, ToastKind::Error));
    assert!(toasts[0].text.contains("nope.scn.ron"), "{}", toasts[0].text);
}
