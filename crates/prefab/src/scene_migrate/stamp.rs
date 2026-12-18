//! Version stamp written at the top of saved scenes.
//!
//! It's a plain comment, so it can never break a loader, and losing it is harmless:
//! a scene without a stamp is checked again, and migration changes nothing that is already current.

use std::fmt;

/// Bevy version this build of the editor writes and loads natively.
///
/// A test checks this against `Cargo.lock`, so it can't go stale unnoticed.
pub const CURRENT_BEVY: &str = "0.20.1";

/// Bumped when the editor's own prefab types change shape in a way old scenes need migrating for.
///
/// 2: glTF material paths point at the `StandardMaterial` label (`#Material0/std`).
pub const CURRENT_FORMAT: u32 = 2;

const HEADER_KEY: &str = "// space_editor:";

/// What a scene says about the version that wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub bevy: (u32, u32, u32),
    pub format: u32,
}

/// What to do with a scene given its stamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Same Bevy minor and format as this build, so Bevy loads it as it is.
    Current,
    /// No stamp: written before stamps existed, which means Bevy 0.14.
    Legacy,
    /// Stamped by an older Bevy minor or format.
    Outdated(Stamp),
    /// Stamped by something newer than this build. Left alone, since migrating would lose data.
    Newer(Stamp),
}

impl Verdict {
    /// True when the scene text should be migrated before Bevy sees it.
    pub fn needs_migration(&self) -> bool {
        matches!(self, Verdict::Legacy | Verdict::Outdated(_))
    }
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Verdict::Current => write!(f, "current"),
            Verdict::Legacy => write!(f, "unstamped (Bevy 0.14)"),
            Verdict::Outdated(stamp) | Verdict::Newer(stamp) => write!(f, "{stamp}"),
        }
    }
}

impl Stamp {
    /// The stamp this build writes.
    pub fn current() -> Self {
        Self {
            bevy: parse_version(CURRENT_BEVY).unwrap_or((0, 0, 0)),
            format: CURRENT_FORMAT,
        }
    }

    /// The header line, without a trailing newline.
    pub fn header(&self) -> String {
        format!("{HEADER_KEY} bevy={}.{}.{} format={}", self.bevy.0, self.bevy.1, self.bevy.2, self.format)
    }

    /// Reads the stamp from the comment lines at the top of a scene.
    pub fn read(text: &str) -> Option<Self> {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            // Stamps live in the leading comment block only
            if !line.starts_with("//") {
                return None;
            }
            if let Some(rest) = line.strip_prefix(HEADER_KEY) {
                return Self::parse_fields(rest);
            }
        }
        None
    }

    fn parse_fields(fields: &str) -> Option<Self> {
        let mut bevy = None;
        let mut format = None;
        for field in fields.split_whitespace() {
            let (key, value) = field.split_once('=')?;
            match key {
                "bevy" => bevy = parse_version(value),
                "format" => format = value.parse().ok(),
                _ => {}
            }
        }
        Some(Self {
            bevy: bevy?,
            format: format?,
        })
    }

    /// Decides what a scene with this stamp (or none) needs.
    pub fn verdict(stamp: Option<Stamp>) -> Verdict {
        let Some(stamp) = stamp else {
            return Verdict::Legacy;
        };

        let current = Self::current();
        // Patch releases don't change scene formats, minors do
        let theirs = (stamp.bevy.0, stamp.bevy.1, stamp.format);
        let ours = (current.bevy.0, current.bevy.1, current.format);

        if theirs == ours {
            return Verdict::Current;
        }
        if theirs > ours {
            return Verdict::Newer(stamp);
        }
        Verdict::Outdated(stamp)
    }

    /// Reads a scene's stamp and decides what it needs.
    pub fn verdict_for(text: &str) -> Verdict {
        Self::verdict(Self::read(text))
    }

    /// Puts the current stamp at the top of scene text, replacing any stamp already there.
    pub fn apply(text: &str) -> String {
        let mut out = String::with_capacity(text.len() + 48);
        out.push_str(&Self::current().header());
        out.push('\n');

        let mut in_header = true;
        for line in text.split_inclusive('\n') {
            if in_header && line.trim_start().starts_with(HEADER_KEY) {
                continue;
            }
            if !line.trim().is_empty() {
                in_header = false;
            }
            out.push_str(line);
        }
        out
    }
}

impl fmt::Display for Stamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bevy {}.{}.{} format {}", self.bevy.0, self.bevy.1, self.bevy.2, self.format)
    }
}

fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_bevy_matches_the_lockfile() {
        let lock = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock"),
        )
        .unwrap();
        let version = lock
            .split("[[package]]")
            .find(|block| block.contains("\nname = \"bevy\"\n"))
            .and_then(|block| block.lines().find_map(|l| l.strip_prefix("version = \"")))
            .and_then(|v| v.strip_suffix('"'))
            .expect("bevy not found in Cargo.lock");
        assert_eq!(
            CURRENT_BEVY, version,
            "bump CURRENT_BEVY (and CURRENT_FORMAT if prefab types changed)"
        );
    }

    #[test]
    fn stamp_round_trips() {
        let text = Stamp::apply("(resources: {})\n");
        assert_eq!(Stamp::read(&text), Some(Stamp::current()));
        assert_eq!(Stamp::verdict_for(&text), Verdict::Current);
    }

    #[test]
    fn applying_twice_keeps_one_stamp() {
        let once = Stamp::apply("(a: 1)\n");
        let twice = Stamp::apply(&once);
        assert_eq!(once, twice);
        assert_eq!(twice.matches("space_editor:").count(), 1);
    }

    #[test]
    fn unstamped_text_is_legacy() {
        assert_eq!(Stamp::verdict_for("(resources: {})"), Verdict::Legacy);
        assert!(Verdict::Legacy.needs_migration());
    }

    #[test]
    fn older_and_newer_stamps_are_told_apart() {
        let old = "// space_editor: bevy=0.14.2 format=1\n(a: 1)";
        assert!(matches!(Stamp::verdict_for(old), Verdict::Outdated(_)));

        let old_format = format!("// space_editor: bevy={CURRENT_BEVY} format=0\n(a: 1)");
        assert!(matches!(Stamp::verdict_for(&old_format), Verdict::Outdated(_)));

        let newer = "// space_editor: bevy=0.99.0 format=1\n(a: 1)";
        let verdict = Stamp::verdict_for(newer);
        assert!(matches!(verdict, Verdict::Newer(_)));
        assert!(!verdict.needs_migration());
    }

    #[test]
    fn patch_releases_are_current() {
        let patch = format!("// space_editor: bevy=0.20.0 format={CURRENT_FORMAT}\n(a: 1)");
        assert_eq!(Stamp::verdict_for(&patch), Verdict::Current);
    }

    #[test]
    fn a_stamp_inside_the_body_is_ignored() {
        let text = "(a: 1)\n// space_editor: bevy=0.20.1 format=1\n";
        assert_eq!(Stamp::read(text), None);
    }
}
