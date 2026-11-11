//! Noise file detection from `.gitattributes` at a commit plus patterns.

mod common;

use common::{file, follow, oid, open};
use reviewer_git::{BlockKind, NoiseAttributes, NoiseReason, NoiseRules};
use reviewer_testkit::{Fixture, write};

const ATTRIBUTES: &str = "\
generated/** linguist-generated
*.pb.go linguist-generated=true
data/*.csv -diff
*.bin binary
vendor/app.min.js -linguist-generated
migrations/** linguist-generated
";

fn fixture() -> Fixture {
    Fixture::with_initial_files(vec![
        write(".gitattributes", ATTRIBUTES),
        write("web/.gitattributes", "*.gen.ts linguist-generated\n"),
        write("README.md", "readme\n"),
    ])
}

const PATHS: &[&str] = &[
    "generated/api/client.ts",
    "proto/user.pb.go",
    "data/rows.csv",
    "assets/blob.bin",
    "vendor/app.min.js",
    "vendor/other.min.js",
    "web/src/schema.gen.ts",
    "migrations/0001_initial.py",
    "package-lock.json",
    "web/yarn.lock",
    "src/__snapshots__/view.test.tsx.snap",
    "app/db/migrations/package-lock.json",
    "src/main.py",
];

#[test]
fn reads_attributes_from_the_commit_including_nested_files() {
    let fx = fixture();
    let repo = open(&fx);
    let attrs = repo
        .noise_attributes(&oid(&fx.branch_tip("main")), PATHS)
        .unwrap();
    let generated = NoiseAttributes {
        generated: Some(true),
        diff_disabled: false,
    };
    let no_diff = NoiseAttributes {
        generated: None,
        diff_disabled: true,
    };
    assert_eq!(attrs["generated/api/client.ts"], generated);
    assert_eq!(attrs["proto/user.pb.go"], generated);
    assert_eq!(attrs["web/src/schema.gen.ts"], generated);
    assert_eq!(attrs["data/rows.csv"], no_diff);
    assert_eq!(attrs["assets/blob.bin"], no_diff);
    assert_eq!(attrs["vendor/app.min.js"].generated, Some(false));
    assert_eq!(attrs["src/main.py"], NoiseAttributes::default());
}

#[test]
fn classifies_with_attributes_defaults_and_migrations() {
    let fx = fixture();
    let repo = open(&fx);
    let main = oid(&fx.branch_tip("main"));
    let noise = repo
        .classify_noise(&main, PATHS, &NoiseRules::default())
        .unwrap();

    let pattern = |p: &str| NoiseReason::Pattern(p.to_owned());
    let expected = [
        ("generated/api/client.ts", NoiseReason::Generated),
        ("proto/user.pb.go", NoiseReason::Generated),
        ("data/rows.csv", NoiseReason::DiffDisabled),
        ("assets/blob.bin", NoiseReason::DiffDisabled),
        ("vendor/other.min.js", pattern("*.min.js")),
        ("web/src/schema.gen.ts", NoiseReason::Generated),
        ("package-lock.json", pattern("package-lock.json")),
        ("web/yarn.lock", pattern("yarn.lock")),
        ("src/__snapshots__/view.test.tsx.snap", pattern("*.snap")),
    ];
    assert_eq!(
        noise,
        expected
            .into_iter()
            .map(|(p, r)| (p.to_owned(), r))
            .collect()
    );
    // Never noise: migrations (even marked generated or matching a pattern),
    // an explicit -linguist-generated opt-out, ordinary code.
    for path in [
        "migrations/0001_initial.py",
        "app/db/migrations/package-lock.json",
        "vendor/app.min.js",
        "src/main.py",
    ] {
        assert!(!noise.contains_key(path), "{path}");
    }
}

#[test]
fn extra_patterns_and_edited_defaults() {
    let fx = fixture();
    let repo = open(&fx);
    let main = oid(&fx.branch_tip("main"));
    let rules = NoiseRules::default().with_extra_patterns(["src/*.py"]);
    let noise = repo
        .classify_noise(&main, &["src/main.py", "src/deep/x.py"], &rules)
        .unwrap();
    assert_eq!(noise.keys().collect::<Vec<_>>(), ["src/main.py"]);

    let without_lockfiles = NoiseRules::new(["*.snap"]);
    let noise = repo
        .classify_noise(&main, &["package-lock.json", "a.snap"], &without_lockfiles)
        .unwrap();
    assert_eq!(noise.keys().collect::<Vec<_>>(), ["a.snap"]);
}

#[test]
fn attributes_come_from_the_pinned_head_not_the_working_tree_or_user() {
    let fx = fixture();
    fx.create_branch("feature", "main");
    fx.commit(
        "feature",
        "generate",
        vec![
            write(
                ".gitattributes",
                format!("{ATTRIBUTES}src/schema.py linguist-generated\n"),
            ),
            write("src/schema.py", "SCHEMA = {}\n"),
            write("src/main.py", "print('hi')\n"),
            write("package-lock.json", "{}\n"),
        ],
    );
    let pr = fx.open_pr("feature", "main");
    // Local attributes that would mark everything generated must not matter.
    std::fs::write(
        fx.clone_dir().join(".gitattributes"),
        "* linguist-generated\n",
    )
    .unwrap();
    fx.write_user_attributes("* linguist-generated\n");

    let repo = open(&fx);
    let revision = follow(&fx, &repo, pr);
    let diff = repo
        .diff_revision(&revision, &NoiseRules::default())
        .unwrap();
    let noisy: Vec<&str> = diff
        .files
        .iter()
        .filter(|f| f.noise)
        .map(|f| f.path())
        .collect();
    assert_eq!(noisy, ["package-lock.json", "src/schema.py"]);
    let schema = file(&diff, "src/schema.py");
    assert_eq!(schema.blocks.len(), 1);
    assert_eq!(schema.blocks[0].kind, BlockKind::Noise);
}
