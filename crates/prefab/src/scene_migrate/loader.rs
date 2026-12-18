//! Scene asset loader that migrates old scenes first.
//!
//! It claims the same extensions as Bevy's own loader and is registered after it, so it wins.
//! Scenes that are already current go straight to Bevy's deserializer, byte for byte.

use std::{
    fmt,
    sync::{Arc, Mutex},
};

use bevy::{
    asset::{io::Reader, AssetLoadFailedEvent, AssetLoader, LoadContext},
    ecs::reflect::AppTypeRegistry,
    prelude::*,
    reflect::TypeRegistryArc,
    world_serialization::{serde::WorldDeserializer, DynamicWorld},
};
use serde::de::DeserializeSeed;

use space_shared::toast::{ToastKind, ToastMessage};

use super::{
    migrate_scene, ron_ast::ParseError, upgrade_scene, MigrateOptions, UnresolvedPolicy, Verdict,
};

/// Something the loader wants the user told about.
#[derive(Clone, Debug)]
pub struct MigrationNotice {
    pub text: String,
    pub kind: ToastKind,
}

/// Queue the loader fills from the asset thread, and [`forward_notices`] empties into toasts.
#[derive(Resource, Clone, Default, Debug)]
pub struct MigrationNotices(Arc<Mutex<Vec<MigrationNotice>>>);

impl MigrationNotices {
    /// Adds a notice. Safe to call from any thread.
    pub fn push(&self, text: String, kind: ToastKind) {
        if let Ok(mut queue) = self.0.lock() {
            queue.push(MigrationNotice { text, kind });
        }
    }

    /// Takes everything queued so far.
    pub fn drain(&self) -> Vec<MigrationNotice> {
        self.0.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
    }
}

/// Turns queued notices into toasts, when the app has toasts at all.
fn forward_notices(
    notices: Res<MigrationNotices>,
    toasts: Option<ResMut<Messages<ToastMessage>>>,
) {
    let Some(mut toasts) = toasts else {
        return;
    };
    for notice in notices.drain() {
        toasts.write(ToastMessage::new(&notice.text, notice.kind));
    }
}

/// Loads `.scn` and `.scn.ron`, migrating them when their stamp is missing or old.
#[derive(Debug, TypePath)]
pub struct MigratingWorldLoader {
    type_registry: TypeRegistryArc,
    notices: MigrationNotices,
}

impl FromWorld for MigratingWorldLoader {
    fn from_world(world: &mut World) -> Self {
        Self {
            type_registry: world.resource::<AppTypeRegistry>().0.clone(),
            notices: world.get_resource_or_insert_with(MigrationNotices::default).clone(),
        }
    }
}

/// Why a scene failed to load.
#[derive(Debug)]
pub enum SceneLoadError {
    /// Not valid UTF-8.
    Encoding(std::string::FromUtf8Error),
    /// The migrator couldn't read the old scene's syntax.
    Migrate(ParseError),
    /// The file could not be read.
    Io(std::io::Error),
    /// The scene text is not valid RON, or doesn't match the registered types.
    Ron(String),
}

impl fmt::Display for SceneLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SceneLoadError::Encoding(e) => write!(f, "scene is not valid UTF-8: {e}"),
            SceneLoadError::Migrate(e) => write!(f, "could not migrate old scene: {e}"),
            SceneLoadError::Io(e) => write!(f, "Error while trying to read the world file: {e}"),
            SceneLoadError::Ron(e) => write!(f, "Could not parse RON: {e}"),
        }
    }
}

impl std::error::Error for SceneLoadError {}

impl MigratingWorldLoader {
    /// Runs Bevy's own deserializer on scene text.
    fn deserialize(
        text: &str,
        registry: &bevy::reflect::TypeRegistry,
        load_context: &mut LoadContext<'_>,
    ) -> Result<DynamicWorld, String> {
        let mut deserializer = ron::de::Deserializer::from_str(text).map_err(|e| e.to_string())?;
        let scene_deserializer = WorldDeserializer {
            type_registry: registry,
            load_from_path: load_context,
        };
        scene_deserializer
            .deserialize(&mut deserializer)
            .map_err(|e| deserializer.span_error(e).to_string())
    }
}

/// Tells the user when a scene fails to load, which would otherwise only reach the log.
fn report_failed_scenes(
    mut failed: MessageReader<AssetLoadFailedEvent<DynamicWorld>>,
    toasts: Option<ResMut<Messages<ToastMessage>>>,
) {
    let mut toasts = toasts;
    for event in failed.read() {
        error!("Failed to load scene {}: {}", event.path, event.error);
        let Some(toasts) = toasts.as_mut() else {
            continue;
        };
        // RON errors can be long, and a toast is small
        let mut text = format!("Failed to load {}: {}", event.path, event.error);
        if text.len() > 300 {
            text.truncate(300);
            text.push_str("...");
        }
        toasts.write(ToastMessage::new(&text, ToastKind::Error));
    }
}

impl AssetLoader for MigratingWorldLoader {
    type Asset = DynamicWorld;
    type Settings = ();
    type Error = SceneLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        load_context: &mut LoadContext<'_>,
    ) -> Result<Self::Asset, Self::Error> {
        let mut bytes = Vec::new();
        reader
            .read_to_end(&mut bytes)
            .await
            .map_err(SceneLoadError::Io)?;
        let text = String::from_utf8(bytes).map_err(SceneLoadError::Encoding)?;

        // External game types can't be matched here, so they're dropped to let the rest load
        let options = MigrateOptions {
            unresolved: UnresolvedPolicy::Drop,
        };
        let registry = self.type_registry.read();
        let upgrade = upgrade_scene(&text, &registry, &options).map_err(SceneLoadError::Migrate)?;

        let path = load_context.path().to_string();
        if upgrade.was_migrated() {
            warn!(
                "Scene {path} was saved as {}, migrated {} things on load. Save it again, or run Migrate Scenes, to update the file.",
                upgrade.verdict,
                upgrade.report.changes.len()
            );
            for change in &upgrade.report.changes {
                debug!("{path}: {change}");
            }
            let dropped = upgrade.report.unresolved_types();
            for unresolved in &dropped {
                warn!("{path}: dropped component of unknown type {unresolved}");
            }
            let mut text = format!("{path}: old scene migrated on load ({} changes)", upgrade.report.changes.len());
            if !dropped.is_empty() {
                text.push_str(&format!(", {} unknown component types dropped", dropped.len()));
            }
            // A stale stamp on an otherwise current scene isn't worth interrupting for
            if !upgrade.report.changes.is_empty() || !dropped.is_empty() {
                self.notices.push(text, ToastKind::Warning);
            }
        } else if matches!(upgrade.verdict, Verdict::Newer(_)) {
            warn!(
                "Scene {path} was saved by a newer version ({}), loading it as it is",
                upgrade.verdict
            );
        }

        let first = Self::deserialize(&upgrade.text, &registry, load_context);
        let Err(error) = first else {
            return first.map_err(SceneLoadError::Ron);
        };

        // A scene that needs no migration can still hold types this editor doesn't know,
        // such as game components. Retry without them so the rest still opens.
        if !upgrade.was_migrated() {
            let retry = migrate_scene(&text, &registry, &options).map_err(SceneLoadError::Migrate)?;
            let dropped = retry.report.unresolved_types();
            if !dropped.is_empty() {
                warn!("{path}: loading without unknown component types {dropped:?}");
                self.notices.push(
                    format!("{path}: {} unknown component types skipped", dropped.len()),
                    ToastKind::Warning,
                );
                return Self::deserialize(&retry.text, &registry, load_context)
                    .map_err(SceneLoadError::Ron);
            }
        }
        Err(SceneLoadError::Ron(error))
    }

    fn extensions(&self) -> &[&str] {
        &["scn", "scn.ron"]
    }
}

/// Registers the migrating loader. Add it after Bevy's `WorldSerializationPlugin`.
pub struct SceneMigrationPlugin;

impl Plugin for SceneMigrationPlugin {
    fn build(&self, app: &mut App) {
        // Bevy's loader claims the same extensions and logs a duplicate warning. Ours is last, so it wins.
        app.init_resource::<MigrationNotices>()
            .add_systems(Update, (forward_notices, report_failed_scenes))
            .init_asset_loader::<MigratingWorldLoader>();
    }
}
