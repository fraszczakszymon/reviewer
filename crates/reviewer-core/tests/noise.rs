//! Noise files and per-repository noise settings, driven through the core service API against
//! real fixture repositories and the fake GitHub.

mod support;

use reviewer_core::{
    Core, DiffFile, DiffView, NoiseFile, NoiseSettings, NoiseSource, RepositoryId,
};
use reviewer_testkit::write;
use support::scenario::Scenario;

fn body(value: &str) -> String {
    (1..=40)
        .map(|n| {
            if n % 10 == 0 {
                format!("line {n} {value}\n")
            } else {
                format!("line {n}\n")
            }
        })
        .collect()
}

/// A followed PR changing one file of every kind. `.gitattributes` marks `gen/api.ts`
/// `linguist-generated` and `vendor/blob.dat` `-diff` on the PR's head.
struct Review {
    _s: Scenario,
    core: Core,
    id: RepositoryId,
    pr: u64,
}

const PATHS: &[&str] = &[
    "Cargo.lock",
    "web/app.snap",
    "web/bundle.min.js",
    "gen/api.ts",
    "vendor/blob.dat",
    "docs/api/spec.json",
    "db/migrations/0002_add.json",
    "src/main.rs",
];

impl Review {
    fn new() -> Self {
        let s = Scenario::new();
        s.fx.commit(
            "main",
            "base",
            PATHS.iter().map(|p| write(p, body("old"))).collect(),
        );
        s.fx.create_branch("feature", "main");
        let mut changes: Vec<_> = PATHS.iter().map(|p| write(p, body("new"))).collect();
        changes.push(write(
            ".gitattributes",
            "gen/api.ts linguist-generated\nvendor/blob.dat -diff\n",
        ));
        s.fx.commit("feature", "feature", changes);
        let pr = s.fx.open_pr("feature", "main");
        s.publish(pr);
        let (core, id) = s.core_with_repository();
        core.follow_pull_request(id, pr).expect("follow");
        Self {
            _s: s,
            core,
            id,
            pr,
        }
    }

    fn view(&self) -> DiffView {
        let revision = self.core.pinned_revision(self.id, self.pr).unwrap();
        self.core.diff_revision(self.id, &revision).unwrap()
    }

    fn preview(&self) -> Vec<NoiseFile> {
        self.core.noise_preview(self.id, self.pr, None).unwrap()
    }

    fn entry(&self, path: &str) -> NoiseFile {
        self.preview()
            .into_iter()
            .find(|file| file.path == path)
            .unwrap_or_else(|| panic!("no {path} in the preview"))
    }

    fn noise_of(&self, path: &str) -> Option<NoiseSource> {
        self.entry(path).noise
    }

    fn set(&self, patterns: &[&str], opt_outs: &[&str]) {
        self.core
            .set_noise_settings(
                self.id,
                NoiseSettings {
                    patterns: patterns.iter().map(|p| p.to_string()).collect(),
                    opt_outs: opt_outs.iter().map(|p| p.to_string()).collect(),
                    default_patterns: Vec::new(),
                },
            )
            .unwrap();
    }
}

fn file<'a>(view: &'a DiffView, path: &str) -> &'a DiffFile {
    view.files.iter().find(|f| f.path == path).unwrap()
}

#[test]
fn default_patterns_collapse_lockfiles_snapshots_and_minified_files() {
    let r = Review::new();
    let view = r.view();
    for path in ["Cargo.lock", "web/app.snap", "web/bundle.min.js"] {
        assert!(file(&view, path).noise, "{path}");
    }
    for path in ["src/main.rs", "docs/api/spec.json"] {
        assert!(!file(&view, path).noise, "{path}");
    }
    assert_eq!(
        r.noise_of("Cargo.lock"),
        Some(NoiseSource::DefaultPattern("Cargo.lock".into()))
    );
    // Nothing is configured by default.
    let settings = r.core.noise_settings(r.id).unwrap();
    assert!(settings.patterns.is_empty() && settings.opt_outs.is_empty());
    assert!(settings.default_patterns.contains(&"yarn.lock".to_string()));
}

#[test]
fn gitattributes_generated_and_diff_disabled_files_are_noise() {
    let r = Review::new();
    let view = r.view();
    assert!(file(&view, "gen/api.ts").noise);
    assert!(file(&view, "vendor/blob.dat").noise);
    assert_eq!(r.noise_of("gen/api.ts"), Some(NoiseSource::Generated));
    assert_eq!(
        r.noise_of("vendor/blob.dat"),
        Some(NoiseSource::DiffDisabled)
    );
}

#[test]
fn an_extra_pattern_makes_a_file_noise() {
    let r = Review::new();
    assert!(!file(&r.view(), "docs/api/spec.json").noise);
    r.set(&["docs/api/*.json"], &[]);
    assert!(file(&r.view(), "docs/api/spec.json").noise);
    assert_eq!(
        r.noise_of("docs/api/spec.json"),
        Some(NoiseSource::YourPattern("docs/api/*.json".into()))
    );
}

#[test]
fn an_opt_out_pattern_un_noises_a_default_lockfile() {
    let r = Review::new();
    r.set(&[], &["Cargo.lock"]);
    let view = r.view();
    let lock = file(&view, "Cargo.lock");
    assert!(!lock.noise && !lock.hunks.is_empty());
    let explained = r.entry("Cargo.lock");
    assert_eq!(explained.noise, None);
    assert_eq!(
        explained.never_noise,
        Some(NoiseSource::OptedOut("Cargo.lock".into()))
    );
    // Other defaults still apply.
    assert!(file(&view, "web/app.snap").noise);
}

#[test]
fn a_migration_is_never_noise_even_when_a_pattern_matches() {
    let r = Review::new();
    r.set(&["*.json", "db/"], &[]);
    let view = r.view();
    assert!(!file(&view, "db/migrations/0002_add.json").noise);
    assert!(file(&view, "docs/api/spec.json").noise);
    let migration = r.entry("db/migrations/0002_add.json");
    assert_eq!(migration.noise, None);
    assert_eq!(migration.never_noise, Some(NoiseSource::Migration));
}

#[test]
fn a_noise_file_counts_as_one_block() {
    let r = Review::new();
    let view = r.view();
    // Four hunks' worth of changes, one block, shown as a single collapsed item.
    let lock = file(&view, "Cargo.lock");
    assert_eq!(lock.blocks.len(), 1);
    assert!(lock.noise && lock.hunks.is_empty() && lock.hunks_omitted);
    let state = r.core.review_state(r.id, r.pr).unwrap();
    let progress = state
        .progress
        .files
        .iter()
        .find(|f| f.path == "Cargo.lock")
        .unwrap();
    assert_eq!((progress.applied_blocks, progress.total_blocks), (0, 1));
}

#[test]
fn changing_the_rules_invalidates_the_cached_diff_and_block_identities() {
    let r = Review::new();
    let before = r.view();
    let before_state = r.core.review_state(r.id, r.pr).unwrap();
    assert_eq!(file(&before, "Cargo.lock").blocks.len(), 1);

    // The cached diff is served while the rules stay the same.
    assert_eq!(r.view().files.len(), before.files.len());

    r.set(&[], &["Cargo.lock"]);
    let after = r.view();
    let lock = file(&after, "Cargo.lock");
    assert!(!lock.noise);
    assert!(
        lock.blocks.len() > 1,
        "its hunks are blocks of their own now"
    );
    assert_ne!(lock.blocks, file(&before, "Cargo.lock").blocks);
    // Review state follows the same rules.
    let after_state = r.core.review_state(r.id, r.pr).unwrap();
    assert_ne!(
        before_state.progress.total_blocks,
        after_state.progress.total_blocks
    );

    // Back to the defaults: the first diff again.
    r.core.reset_noise_settings(r.id).unwrap();
    assert!(file(&r.view(), "Cargo.lock").noise);
    assert_eq!(
        r.core
            .review_state(r.id, r.pr)
            .unwrap()
            .progress
            .total_blocks,
        before_state.progress.total_blocks
    );
}

#[test]
fn settings_are_trimmed_deduplicated_and_reset() {
    let r = Review::new();
    let saved = r
        .core
        .set_noise_settings(
            r.id,
            NoiseSettings {
                patterns: vec![" gen/ ".into(), "gen/".into(), "".into()],
                opt_outs: vec!["Cargo.lock".into()],
                default_patterns: Vec::new(),
            },
        )
        .unwrap();
    assert_eq!(saved.patterns, ["gen/"]);
    assert_eq!(r.core.noise_settings(r.id).unwrap(), saved);
    let reset = r.core.reset_noise_settings(r.id).unwrap();
    assert!(reset.patterns.is_empty() && reset.opt_outs.is_empty());
}

#[test]
fn the_preview_can_show_unsaved_settings() {
    let r = Review::new();
    let unsaved = NoiseSettings {
        patterns: vec!["src/*.rs".into()],
        ..NoiseSettings::default()
    };
    let preview = r.core.noise_preview(r.id, r.pr, Some(unsaved)).unwrap();
    let main = preview.iter().find(|f| f.path == "src/main.rs").unwrap();
    assert_eq!(
        main.noise,
        Some(NoiseSource::YourPattern("src/*.rs".into()))
    );
    // Not saved.
    assert_eq!(r.noise_of("src/main.rs"), None);
}
