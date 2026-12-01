//! Noise files: generated files, lockfiles, snapshots and minified files that
//! are collapsed into a single change block.
//!
//! A path is noise when, in this order:
//!
//! 1. it is **not** a migration ([`is_migration`]) — migrations are never
//!    noise, whatever the attributes or patterns say — and matches none of
//!    the user's opt-out patterns ([`NoiseRules::with_opt_outs`]);
//! 2. `.gitattributes` at the commit marks it `linguist-generated`, or
//!    disables its diff (`-diff`, including the `binary` macro);
//! 3. otherwise, unless `.gitattributes` explicitly says
//!    `-linguist-generated` / `linguist-generated=false`, it matches one of
//!    the repository's noise patterns ([`NoiseRules`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::oid::Oid;
use crate::repo::Repo;

/// Default noise patterns: lockfiles, snapshots and minified files.
pub const DEFAULT_NOISE_PATTERNS: &[&str] = &[
    // Lockfiles
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lock",
    "bun.lockb",
    "deno.lock",
    "Cargo.lock",
    "poetry.lock",
    "Pipfile.lock",
    "uv.lock",
    "pdm.lock",
    "Gemfile.lock",
    "composer.lock",
    "go.sum",
    "mix.lock",
    "pubspec.lock",
    "Podfile.lock",
    "Package.resolved",
    "flake.lock",
    "packages.lock.json",
    "gradle.lockfile",
    // Snapshots
    "*.snap",
    "*.ambr",
    "__snapshots__/",
    // Minified files and their source maps
    "*.min.js",
    "*.min.mjs",
    "*.min.cjs",
    "*.min.css",
    "*.js.map",
    "*.css.map",
];

/// The noise-relevant attributes of a path at a commit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoiseAttributes {
    /// `linguist-generated`: `Some(true)` when set or `=true`, `Some(false)`
    /// when unset (`-linguist-generated`) or `=false`, `None` otherwise.
    pub generated: Option<bool>,
    /// `-diff` (or the `binary` macro) is in effect.
    pub diff_disabled: bool,
}

/// Why a path is noise.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoiseReason {
    /// `.gitattributes` marks it `linguist-generated`.
    Generated,
    /// `.gitattributes` disables its diff (`-diff`).
    DiffDisabled,
    /// It matches this noise pattern.
    Pattern(String),
}

/// A repository's noise patterns (gitignore-style globs; see [`glob_match`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoiseRules {
    patterns: Vec<String>,
    /// Patterns that force a matching path *not* to be noise, whatever the defaults,
    /// `.gitattributes` or `patterns` say (the user's "never noise" list).
    #[serde(default)]
    opt_outs: Vec<String>,
}

impl Default for NoiseRules {
    fn default() -> Self {
        Self::new(DEFAULT_NOISE_PATTERNS.iter().copied())
    }
}

impl NoiseRules {
    /// Exactly these patterns (e.g. the defaults as edited by the user).
    pub fn new<I, S>(patterns: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        NoiseRules {
            patterns: patterns
                .into_iter()
                .map(Into::into)
                .filter(|p: &String| !p.trim().is_empty())
                .collect(),
            opt_outs: Vec::new(),
        }
    }

    /// Patterns whose matches are never noise (the user's opt-out list). Migrations are
    /// already never noise.
    pub fn with_opt_outs<I, S>(mut self, opt_outs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.opt_outs.extend(
            opt_outs
                .into_iter()
                .map(Into::into)
                .filter(|p: &String| !p.trim().is_empty()),
        );
        self
    }

    pub fn opt_outs(&self) -> &[String] {
        &self.opt_outs
    }

    /// A stable fingerprint of these rules (SHA-256, hex). Anything derived from a diff's noise
    /// classification (cached diffs, block identities, review state) must be keyed on it.
    pub fn fingerprint(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        for (tag, list) in [(b'p', &self.patterns), (b'o', &self.opt_outs)] {
            hasher.update([tag]);
            for pattern in list {
                hasher.update(pattern.trim().as_bytes());
                hasher.update([0]);
            }
        }
        hex::encode(hasher.finalize())
    }

    /// The defaults plus per-repository extras.
    pub fn with_extra_patterns<I, S>(mut self, extra: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.patterns.extend(
            extra
                .into_iter()
                .map(Into::into)
                .filter(|p: &String| !p.trim().is_empty()),
        );
        self
    }

    pub fn patterns(&self) -> &[String] {
        &self.patterns
    }

    /// The first pattern matching `path`.
    pub fn matching_pattern(&self, path: &str) -> Option<&str> {
        self.patterns
            .iter()
            .find(|p| glob_match(p.trim(), path))
            .map(String::as_str)
    }

    /// Classify one path given its attributes (see the module docs for the
    /// precedence). `None` means the path is reviewed normally.
    pub fn classify(&self, path: &str, attributes: NoiseAttributes) -> Option<NoiseReason> {
        if is_migration(path) || self.opt_outs.iter().any(|p| glob_match(p.trim(), path)) {
            return None;
        }
        if attributes.generated == Some(true) {
            return Some(NoiseReason::Generated);
        }
        if attributes.diff_disabled {
            return Some(NoiseReason::DiffDisabled);
        }
        if attributes.generated == Some(false) {
            return None;
        }
        self.matching_pattern(path)
            .map(|p| NoiseReason::Pattern(p.to_owned()))
    }
}

/// Whether a path is a database migration, which is never noise: any path
/// component containing `migration` (`migrations/`, `db/migration/`,
/// `20240101_add_migration.sql`…), a `migrate/` directory (Rails
/// `db/migrate/`) or Alembic's `alembic/versions/`.
pub fn is_migration(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('/').collect();
    let dirs = &parts[..parts.len().saturating_sub(1)];
    parts.iter().any(|p| p.contains("migration"))
        || dirs.contains(&"migrate")
        || dirs.windows(2).any(|w| w == ["alembic", "versions"])
}

impl Repo {
    /// The `linguist-generated` and `diff` attributes of `paths`, read from
    /// the `.gitattributes` files in `commit`'s tree (plus the repository's
    /// `info/attributes`), never from a working tree or the user's global
    /// attributes file.
    pub fn noise_attributes<S: AsRef<str>>(
        &self,
        commit: &Oid,
        paths: &[S],
    ) -> Result<BTreeMap<String, NoiseAttributes>> {
        let mut result: BTreeMap<String, NoiseAttributes> = BTreeMap::new();
        if paths.is_empty() {
            return Ok(result);
        }
        let mut input = Vec::new();
        for path in paths {
            let path = path.as_ref();
            if path.contains('\0') {
                return Err(Error::Invalid {
                    what: "repository path",
                    value: path.to_owned(),
                });
            }
            input.extend_from_slice(path.as_bytes());
            input.push(0);
            result.insert(path.to_owned(), NoiseAttributes::default());
        }
        let git_dir = format!("--git-dir={}", self.git_dir().display());
        let mut args = vec![
            git_dir.as_str(),
            // check-attr needs a work tree unless the repository is bare; it reads attributes
            // from the commit (or the index), so pretend.
            "-c",
            "core.bare=true",
            "-c",
            "core.attributesFile=/dev/null",
            "check-attr",
        ];
        // From the commit; before git 2.40 (`--source`) from the clone's index, i.e. the branch
        // checked out: close, and the best an older git can do.
        if self.git().has(crate::command::CHECK_ATTR_SOURCE) {
            args.extend(["--source", commit.as_str()]);
        } else {
            args.push("--cached");
        }
        args.extend(["-z", "--stdin", "linguist-generated", "diff"]);
        let out = self.git().run(self.git_dir(), args, Some(&input))?;
        let mut tokens = out.split(|b| *b == 0);
        while let (Some(path), Some(attr), Some(value)) =
            (tokens.next(), tokens.next(), tokens.next())
        {
            let path = String::from_utf8_lossy(path);
            let value = String::from_utf8_lossy(value);
            let Some(entry) = result.get_mut(path.as_ref()) else {
                continue;
            };
            match attr {
                b"linguist-generated" => {
                    entry.generated = match value.as_ref() {
                        "set" | "true" => Some(true),
                        "unset" | "false" => Some(false),
                        _ => None,
                    }
                }
                b"diff" => entry.diff_disabled = value == "unset",
                _ => {}
            }
        }
        Ok(result)
    }

    /// The noise paths among `paths` at `commit`, with the reason for each.
    pub fn classify_noise<S: AsRef<str>>(
        &self,
        commit: &Oid,
        paths: &[S],
        rules: &NoiseRules,
    ) -> Result<BTreeMap<String, NoiseReason>> {
        let attributes = self.noise_attributes(commit, paths)?;
        Ok(attributes
            .into_iter()
            .filter_map(|(path, attrs)| rules.classify(&path, attrs).map(|reason| (path, reason)))
            .collect())
    }
}

/// Match a repository path against a gitignore-style pattern:
///
/// - a pattern without `/` (other than a trailing one) matches the file name,
///   or with a trailing `/` any directory name, at any depth;
/// - a pattern with a `/` matches the whole path from the repository root (a
///   leading `/` is optional), or with a trailing `/` anything below a
///   directory it matches;
/// - `*` and `?` stay within one path component, `**` spans components
///   (`**/` may match none), `[...]` is a character class (`!`/`^` negates).
pub fn glob_match(pattern: &str, path: &str) -> bool {
    let (pattern, dir_only) = match pattern.strip_suffix('/') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let anchored = pattern.contains('/');
    let pattern = pattern.strip_prefix('/').unwrap_or(pattern).as_bytes();
    let components: Vec<&str> = path.split('/').collect();
    let dir_count = components.len().saturating_sub(1);
    if !anchored {
        let candidates = if dir_only {
            &components[..dir_count]
        } else {
            &components[components.len().saturating_sub(1)..]
        };
        return candidates.iter().any(|c| wildmatch(pattern, c.as_bytes()));
    }
    if dir_only {
        // Any directory prefix of the path.
        return (1..=dir_count).any(|n| wildmatch(pattern, components[..n].join("/").as_bytes()));
    }
    wildmatch(pattern, path.as_bytes())
}

fn wildmatch(p: &[u8], s: &[u8]) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some(b'*') if p.get(1) == Some(&b'*') => {
            let rest = &p[2..];
            if let Some(after) = rest.strip_prefix(b"/") {
                // `**/`: zero or more whole directories.
                wildmatch(after, s)
                    || s.iter()
                        .enumerate()
                        .any(|(i, b)| *b == b'/' && wildmatch(after, &s[i + 1..]))
            } else {
                (0..=s.len()).any(|i| wildmatch(rest, &s[i..]))
            }
        }
        Some(b'*') => {
            let rest = &p[1..];
            for i in 0..=s.len() {
                if wildmatch(rest, &s[i..]) {
                    return true;
                }
                if s.get(i) == Some(&b'/') {
                    break;
                }
            }
            false
        }
        Some(b'?') => matches!(s.first(), Some(c) if *c != b'/') && wildmatch(&p[1..], &s[1..]),
        Some(b'[') => match (s.first(), class_end(p)) {
            (Some(&c), Some(end)) if c != b'/' => {
                class_matches(&p[1..end], c) && wildmatch(&p[end + 1..], &s[1..])
            }
            (Some(&c), None) => c == b'[' && wildmatch(&p[1..], &s[1..]),
            _ => false,
        },
        Some(b'\\') if p.len() > 1 => s.first() == Some(&p[1]) && wildmatch(&p[2..], &s[1..]),
        Some(c) => s.first() == Some(c) && wildmatch(&p[1..], &s[1..]),
    }
}

/// Index of the `]` closing the class that starts at `p[0] == '['`.
fn class_end(p: &[u8]) -> Option<usize> {
    let mut i = 1;
    if matches!(p.get(i), Some(b'!' | b'^')) {
        i += 1;
    }
    if p.get(i) == Some(&b']') {
        i += 1;
    }
    while i < p.len() {
        if p[i] == b']' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn class_matches(class: &[u8], c: u8) -> bool {
    let (negated, class) = match class.first() {
        Some(b'!' | b'^') => (true, &class[1..]),
        _ => (false, class),
    };
    let mut found = false;
    let mut i = 0;
    while i < class.len() {
        if i + 2 < class.len() && class[i + 1] == b'-' {
            found |= class[i] <= c && c <= class[i + 2];
            i += 3;
        } else {
            found |= class[i] == c;
            i += 1;
        }
    }
    found != negated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basename_patterns_match_at_any_depth() {
        assert!(glob_match("*.min.js", "static/vendor/app.min.js"));
        assert!(glob_match("yarn.lock", "yarn.lock"));
        assert!(glob_match("yarn.lock", "apps/web/yarn.lock"));
        assert!(!glob_match("yarn.lock", "yarn.lock.bak"));
        assert!(!glob_match("*.min.js", "app.min.js/readme.md"));
    }

    #[test]
    fn directory_patterns_match_contents() {
        assert!(glob_match(
            "__snapshots__/",
            "src/__snapshots__/a.test.ts.snap"
        ));
        assert!(!glob_match("__snapshots__/", "src/__snapshots__"));
        assert!(glob_match("generated/api/", "generated/api/client.ts"));
        assert!(!glob_match("generated/api/", "src/generated/api/client.ts"));
    }

    #[test]
    fn anchored_patterns_and_double_stars() {
        assert!(glob_match("src/*.gen.ts", "src/a.gen.ts"));
        assert!(!glob_match("src/*.gen.ts", "src/x/a.gen.ts"));
        assert!(glob_match("src/**/*.gen.ts", "src/a.gen.ts"));
        assert!(glob_match("src/**/*.gen.ts", "src/x/y/a.gen.ts"));
        assert!(glob_match("/docs/**", "docs/a/b.md"));
        assert!(glob_match("**/fixtures/*.json", "a/b/fixtures/x.json"));
        assert!(glob_match("file?.txt", "file1.txt"));
        assert!(glob_match("file[0-9].txt", "file7.txt"));
        assert!(!glob_match("file[!0-9].txt", "file7.txt"));
    }

    #[test]
    fn migrations_are_recognized() {
        for path in [
            "app/migrations/0001_initial.py",
            "db/migrate/20240101000000_create_users.rb",
            "src/main/resources/db/migration/V1__init.sql",
            "alembic/versions/abc123_add_table.py",
            "prisma/migrations/20240101_init/migration.sql",
            "src/AddUsersMigration.ts",
        ] {
            assert!(is_migration(path), "{path}");
        }
        assert!(!is_migration("src/migrate.py"));
        assert!(!is_migration("package-lock.json"));
    }

    #[test]
    fn opt_outs_beat_everything_and_change_the_fingerprint() {
        let plain = NoiseRules::default();
        let rules = NoiseRules::default().with_opt_outs(["Cargo.lock", "gen/"]);
        let generated = NoiseAttributes {
            generated: Some(true),
            diff_disabled: false,
        };
        assert!(
            plain
                .classify("Cargo.lock", NoiseAttributes::default())
                .is_some()
        );
        assert_eq!(
            rules.classify("Cargo.lock", NoiseAttributes::default()),
            None
        );
        assert_eq!(rules.classify("gen/api.ts", generated), None);
        assert_ne!(plain.fingerprint(), rules.fingerprint());
        assert_eq!(plain.fingerprint(), NoiseRules::default().fingerprint());
    }

    #[test]
    fn precedence_of_classification() {
        let rules = NoiseRules::default().with_extra_patterns(["**/migrations/*.py", "gen/"]);
        let none = NoiseAttributes::default();
        let generated = NoiseAttributes {
            generated: Some(true),
            diff_disabled: false,
        };
        let opted_out = NoiseAttributes {
            generated: Some(false),
            diff_disabled: false,
        };
        assert_eq!(
            rules.classify("package-lock.json", none),
            Some(NoiseReason::Pattern("package-lock.json".into()))
        );
        assert_eq!(rules.classify("package-lock.json", opted_out), None);
        assert_eq!(
            rules.classify("src/api.ts", generated),
            Some(NoiseReason::Generated)
        );
        assert_eq!(rules.classify("app/migrations/0002.py", none), None);
        assert_eq!(rules.classify("app/migrations/0002.py", generated), None);
        assert_eq!(
            rules.classify("gen/x.ts", none),
            Some(NoiseReason::Pattern("gen/".into()))
        );
        assert_eq!(rules.classify("src/main.rs", none), None);
    }
}
