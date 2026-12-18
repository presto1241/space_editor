//! Upgrades scenes written by older Bevy versions so they load on the current one.
//!
//! Works on the RON text before Bevy's deserializer sees it, in three steps:
//! 1. Type paths that moved crates are found again by short name (`Name`, `Camera`...).
//! 2. Fields that no longer exist are dropped and new ones are left to their defaults.
//! 3. Values whose datatype changed are converted when a safe mapping exists
//!    (bool to enum, int to float, value to `Option`, struct to newtype...).
//!
//! Everything it does is listed in a [`MigrationReport`], nothing is changed silently.

mod coerce;
pub mod loader;
pub mod project;
pub mod ron_ast;
pub mod stamp;

#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

use bevy::reflect::{ReflectKind, TypeRegistration, TypeRegistry};

use ron_ast::{Node, ParseError};
pub use stamp::{Stamp, Verdict};

/// What to do with components whose type can't be found in the registry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnresolvedPolicy {
    /// Leave them in the text untouched, so rewriting a file loses nothing.
    #[default]
    Keep,
    /// Remove them, so the rest of the scene can load.
    Drop,
}

/// Settings for one migration run.
#[derive(Clone, Debug, Default)]
pub struct MigrateOptions {
    pub unresolved: UnresolvedPolicy,
}

/// One thing the migration did, or couldn't do.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// A type path was replaced by the path of the same-named registered type.
    RenamedType { from: String, to: String },
    /// A field no longer exists on the type and was removed.
    DroppedField { at: String },
    /// A field was renamed through the alias table.
    RenamedField { at: String, to: String },
    /// A value was converted to the datatype the field has now.
    Converted { at: String, from: String, to: String },
    /// A value moved onto another component.
    MovedField { from: String, to: String },
    /// A value could not be converted and was removed, so its field (or component) is gone.
    ConversionFailed { at: String, reason: String },
    /// No registered type matches this path.
    UnresolvedType { path: String },
    /// Several registered types share the short name, so nothing was guessed.
    AmbiguousType { path: String, candidates: Vec<String> },
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Change::RenamedType { from, to } => write!(f, "renamed type {from} -> {to}"),
            Change::DroppedField { at } => write!(f, "dropped removed field {at}"),
            Change::RenamedField { at, to } => write!(f, "renamed field {at} -> {to}"),
            Change::Converted { at, from, to } => write!(f, "converted {at}: {from} -> {to}"),
            Change::MovedField { from, to } => write!(f, "moved {from} -> {to}"),
            Change::ConversionFailed { at, reason } => {
                write!(f, "could not convert {at}: {reason}")
            }
            Change::UnresolvedType { path } => write!(f, "no registered type for {path}"),
            Change::AmbiguousType { path, candidates } => {
                write!(f, "{path} matches several types: {}", candidates.join(", "))
            }
        }
    }
}

/// Everything a migration did.
#[derive(Clone, Debug, Default)]
pub struct MigrationReport {
    pub changes: Vec<Change>,
}

impl MigrationReport {
    /// True when the scene needed no changes at all.
    pub fn is_clean(&self) -> bool {
        self.changes.is_empty()
    }

    /// Type paths that could not be matched to a registered type.
    pub fn unresolved_types(&self) -> Vec<&str> {
        let mut paths: Vec<&str> = self
            .changes
            .iter()
            .filter_map(|change| match change {
                Change::UnresolvedType { path } | Change::AmbiguousType { path, .. } => {
                    Some(path.as_str())
                }
                _ => None,
            })
            .collect();
        paths.sort_unstable();
        paths.dedup();
        paths
    }
}

/// A migrated scene and the record of what changed.
#[derive(Clone, Debug)]
pub struct Migration {
    pub text: String,
    pub report: MigrationReport,
}

/// Migrates scene text against the types currently registered.
pub fn migrate_scene(
    text: &str,
    registry: &TypeRegistry,
    options: &MigrateOptions,
) -> Result<Migration, ParseError> {
    let mut root = ron_ast::parse(text)?;
    let mut migrator = Migrator::new(registry, options);
    migrator.migrate_world(&mut root);

    Ok(Migration {
        text: ron_ast::print(&root),
        report: MigrationReport {
            changes: migrator.changes,
        },
    })
}

/// The outcome of [`upgrade_scene`].
#[derive(Clone, Debug)]
pub struct Upgrade<'a> {
    /// Scene text ready for Bevy. Borrowed and byte for byte the input when nothing was needed.
    pub text: Cow<'a, str>,
    /// What the stamp said about the input.
    pub verdict: Verdict,
    /// What was changed. Empty when the scene was left alone.
    pub report: MigrationReport,
}

impl Upgrade<'_> {
    /// True when the text differs from what was passed in.
    pub fn was_migrated(&self) -> bool {
        matches!(self.text, Cow::Owned(_))
    }
}

/// Migrates a scene only if its stamp says it's from an older version, and stamps the result.
///
/// Current scenes, and scenes from a newer version, are returned untouched and never parsed,
/// so Bevy loads them exactly as it would without this module.
pub fn upgrade_scene<'a>(
    text: &'a str,
    registry: &TypeRegistry,
    options: &MigrateOptions,
) -> Result<Upgrade<'a>, ParseError> {
    let verdict = Stamp::verdict_for(text);
    if !verdict.needs_migration() {
        return Ok(Upgrade {
            text: Cow::Borrowed(text),
            verdict,
            report: MigrationReport::default(),
        });
    }

    let migration = migrate_scene(text, registry, options)?;
    Ok(Upgrade {
        text: Cow::Owned(Stamp::apply(&migration.text)),
        verdict,
        report: migration.report,
    })
}

/// How a scene key (a type path) resolved against the registry.
enum Resolved<'r> {
    Found(&'r TypeRegistration),
    Renamed(&'r TypeRegistration),
    Ambiguous(Vec<String>),
    Missing,
}

pub(crate) struct Migrator<'r> {
    registry: &'r TypeRegistry,
    options: &'r MigrateOptions,
    /// Short type name to every registered component or resource with that name.
    short_names: HashMap<String, Vec<&'r TypeRegistration>>,
    /// Serde form of each serde-driven type seen so far.
    shapes: HashMap<std::any::TypeId, Option<coerce::SerdeShape>>,
    pub(crate) changes: Vec<Change>,
}

impl<'r> Migrator<'r> {
    fn new(registry: &'r TypeRegistry, options: &'r MigrateOptions) -> Self {
        let mut short_names: HashMap<String, Vec<&TypeRegistration>> = HashMap::new();
        for registration in registry.iter() {
            let info = registration.type_info();
            if !matches!(info.kind(), ReflectKind::Struct | ReflectKind::TupleStruct | ReflectKind::Enum) {
                continue;
            }
            // Only things that can live in a scene are candidates for a rename
            let spawnable = registration.data::<bevy::ecs::reflect::ReflectComponent>().is_some()
                || registration.data::<bevy::ecs::reflect::ReflectResource>().is_some();
            if !spawnable {
                continue;
            }
            let Some(ident) = info.type_path_table().ident() else {
                continue;
            };
            short_names.entry(ident.to_string()).or_default().push(registration);
        }

        Self {
            registry,
            options,
            short_names,
            shapes: HashMap::new(),
            changes: Vec::new(),
        }
    }

    /// Finds the registered type a scene key refers to.
    fn resolve(&self, path: &str) -> Resolved<'r> {
        if let Some(registration) = self.registry.get_with_type_path(path) {
            return Resolved::Found(registration);
        }

        // Generic types can't be matched by short name
        if path.contains('<') {
            return Resolved::Missing;
        }
        let short = path.rsplit("::").next().unwrap_or(path);
        match self.short_names.get(short).map(Vec::as_slice) {
            Some([only]) => Resolved::Renamed(only),
            Some(many) if many.len() > 1 => Resolved::Ambiguous(
                many.iter()
                    .map(|r| r.type_info().type_path().to_string())
                    .collect(),
            ),
            _ => Resolved::Missing,
        }
    }

    fn migrate_world(&mut self, root: &mut Node) {
        if let Some(resources) = root.field_mut("resources") {
            self.migrate_type_map(resources);
        }

        let Some(Node::Map(entities)) = root.field_mut("entities") else {
            return;
        };
        for (_, entity) in entities.iter_mut() {
            let Some(components) = entity.field_mut("components") else {
                continue;
            };
            // Cross component moves use the old names, so they run first
            self.apply_component_rules(components);
            self.migrate_type_map(components);
        }
    }

    /// Resolves and converts every `"type::path": value` entry of a map.
    fn migrate_type_map(&mut self, map: &mut Node) {
        let Node::Map(entries) = map else {
            return;
        };

        let old = std::mem::take(entries);
        for (key, value) in old {
            let Some(path) = key.as_str().map(str::to_owned) else {
                entries.push((key, value));
                continue;
            };

            let registration = match self.resolve(&path) {
                Resolved::Found(registration) => registration,
                Resolved::Renamed(registration) => {
                    self.changes.push(Change::RenamedType {
                        from: path.clone(),
                        to: registration.type_info().type_path().to_string(),
                    });
                    registration
                }
                Resolved::Ambiguous(candidates) => {
                    self.changes.push(Change::AmbiguousType {
                        path: path.clone(),
                        candidates,
                    });
                    self.keep_unresolved(entries, key, value);
                    continue;
                }
                Resolved::Missing => {
                    self.changes.push(Change::UnresolvedType { path: path.clone() });
                    self.keep_unresolved(entries, key, value);
                    continue;
                }
            };

            let type_path = registration.type_info().type_path().to_string();
            let at = registration
                .type_info()
                .type_path_table()
                .ident()
                .unwrap_or(&type_path)
                .to_string();

            let Some(converted) = self.coerce(value, registration.type_id(), &at) else {
                self.changes.push(Change::ConversionFailed {
                    at,
                    reason: "value does not fit the type, component removed".into(),
                });
                continue;
            };
            entries.push((Node::Str(type_path), converted));
        }
    }

    fn keep_unresolved(&self, entries: &mut Vec<(Node, Node)>, key: Node, value: Node) {
        if self.options.unresolved == UnresolvedPolicy::Keep {
            entries.push((key, value));
        }
    }
}
