//! Batch migration of every scene in a project folder.
//!
//! Lets a project be upgraded once, on disk, so shipped games don't need the migrator.

use std::path::{Path, PathBuf};

use bevy::reflect::TypeRegistry;

use super::{upgrade_scene, MigrateOptions, MigrationReport, Verdict};

/// What happened to one scene file.
#[derive(Clone, Debug)]
pub enum FileResult {
    /// Already current, or from a newer version: not touched.
    Untouched(Verdict),
    /// Migrated. `backup` is where the original went, `None` on a dry run.
    Migrated {
        verdict: Verdict,
        report: MigrationReport,
        backup: Option<PathBuf>,
    },
    /// Not a scene this can handle (LFS pointer, merge conflict...). The reason is given.
    Skipped(String),
    /// Reading, parsing or writing failed.
    Failed(String),
}

/// One scene file and what happened to it.
#[derive(Clone, Debug)]
pub struct FileOutcome {
    pub path: PathBuf,
    pub result: FileResult,
}

/// Finds every `.scn` and `.scn.ron` under a folder, sorted.
pub fn find_scenes(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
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
            let name = path.to_string_lossy();
            if name.ends_with(".scn.ron") || name.ends_with(".scn") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Where the backup of `path` goes. Never an existing file.
fn backup_path(path: &Path) -> PathBuf {
    let base = format!("{}.bak", path.display());
    let first = PathBuf::from(&base);
    if !first.exists() {
        return first;
    }
    (1..)
        .map(|n| PathBuf::from(format!("{base}.{n}")))
        .find(|candidate| !candidate.exists())
        .unwrap_or(first)
}

/// Migrates one file. With `dry_run` nothing is written.
pub fn migrate_file(
    path: &Path,
    registry: &TypeRegistry,
    options: &MigrateOptions,
    dry_run: bool,
) -> FileResult {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) => return FileResult::Failed(format!("could not read: {e}")),
    };
    if text.starts_with("version https://git-lfs") {
        return FileResult::Skipped("git LFS pointer, run `git lfs pull`".into());
    }
    if text.lines().any(|line| line.starts_with("<<<<<<<")) {
        return FileResult::Skipped("unresolved merge conflict".into());
    }

    let upgrade = match upgrade_scene(&text, registry, options) {
        Ok(upgrade) => upgrade,
        Err(e) => return FileResult::Failed(e.to_string()),
    };
    if !upgrade.was_migrated() {
        return FileResult::Untouched(upgrade.verdict);
    }
    if dry_run {
        return FileResult::Migrated {
            verdict: upgrade.verdict,
            report: upgrade.report,
            backup: None,
        };
    }

    // Original first, so a failed write can't lose it
    let backup = backup_path(path);
    if let Err(e) = std::fs::write(&backup, &text) {
        return FileResult::Failed(format!("could not write backup {}: {e}", backup.display()));
    }
    // Write beside the target and rename, so the scene is never half written
    let temp = PathBuf::from(format!("{}.migrating", path.display()));
    let written = std::fs::write(&temp, upgrade.text.as_bytes())
        .and_then(|_| std::fs::rename(&temp, path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&temp);
        return FileResult::Failed(format!("could not write scene: {e}"));
    }

    FileResult::Migrated {
        verdict: upgrade.verdict,
        report: upgrade.report,
        backup: Some(backup),
    }
}

/// Migrates every scene under `dir`.
pub fn migrate_project(
    dir: &Path,
    registry: &TypeRegistry,
    options: &MigrateOptions,
    dry_run: bool,
) -> Vec<FileOutcome> {
    find_scenes(dir)
        .into_iter()
        .map(|path| {
            let result = migrate_file(&path, registry, options, dry_run);
            FileOutcome { path, result }
        })
        .collect()
}

/// Counts and details of a batch run, for showing to the user.
#[derive(Clone, Debug, Default)]
pub struct ProjectSummary {
    /// Scenes that were migrated, or would be on a dry run, with their change counts.
    pub migrated: Vec<(PathBuf, usize)>,
    /// Scenes that needed nothing.
    pub untouched: usize,
    /// Scenes that can't be handled, with the reason.
    pub skipped: Vec<(PathBuf, String)>,
    /// Scenes that errored, with the error.
    pub failed: Vec<(PathBuf, String)>,
    /// Type paths no registered type matched, across all scenes.
    pub unresolved: Vec<String>,
}

impl ProjectSummary {
    /// Tallies a batch run.
    pub fn from_outcomes(outcomes: &[FileOutcome]) -> Self {
        let mut summary = Self::default();
        for outcome in outcomes {
            let path = outcome.path.clone();
            match &outcome.result {
                FileResult::Untouched(_) => summary.untouched += 1,
                FileResult::Skipped(reason) => summary.skipped.push((path, reason.clone())),
                FileResult::Failed(error) => summary.failed.push((path, error.clone())),
                FileResult::Migrated { report, .. } => {
                    summary.migrated.push((path, report.changes.len()));
                    summary
                        .unresolved
                        .extend(report.unresolved_types().into_iter().map(str::to_owned));
                }
            }
        }
        summary.unresolved.sort_unstable();
        summary.unresolved.dedup();
        summary
    }

    /// True when there's nothing to migrate.
    pub fn is_up_to_date(&self) -> bool {
        self.migrated.is_empty()
    }

    /// One line for a toast.
    pub fn headline(&self, done: bool) -> String {
        if self.migrated.is_empty() && self.failed.is_empty() {
            return format!("All {} scenes are up to date", self.untouched);
        }
        let verb = if done { "Migrated" } else { "Need migrating:" };
        let mut line = format!("{verb} {} scenes", self.migrated.len());
        if !self.failed.is_empty() {
            line.push_str(&format!(", {} failed", self.failed.len()));
        }
        if !self.skipped.is_empty() {
            line.push_str(&format!(", {} skipped", self.skipped.len()));
        }
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_counts_each_kind() {
        let outcomes = vec![
            FileOutcome {
                path: "a.scn.ron".into(),
                result: FileResult::Untouched(Verdict::Current),
            },
            FileOutcome {
                path: "b.scn.ron".into(),
                result: FileResult::Skipped("merge conflict".into()),
            },
            FileOutcome {
                path: "c.scn.ron".into(),
                result: FileResult::Failed("bad".into()),
            },
        ];
        let summary = ProjectSummary::from_outcomes(&outcomes);
        assert_eq!(summary.untouched, 1);
        assert_eq!(summary.skipped.len(), 1);
        assert_eq!(summary.failed.len(), 1);
        assert!(summary.is_up_to_date());
        assert!(summary.headline(true).contains("1 failed"));
    }
}
