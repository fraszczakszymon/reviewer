//! Per-repository layer rules: the detected preset by default, editing, validation, reset, the
//! preview, and that saving changes what the Layers view shows. Driven through the core
//! service API on a real fixture repository shaped like the Python clean-architecture preset.

mod support;

use reviewer_core::{Core, LayerEntry, LayerFile, ReadingDirection, RepositoryId};
use reviewer_testkit::write;
use support::scenario::Scenario;

const SHIFT: &str = "class Shift:\n    def __init__(self, hours):\n        self.hours = hours\n";
const COMPUTE: &str = "from modules.payroll.domain.shift import Shift\n\n\ndef compute(hours):\n    return Shift(hours).hours\n";
const API: &str = "from modules.payroll.application.compute import compute\n\n\ndef endpoint(h):\n    return compute(h)\n";

struct Pr {
    _s: Scenario,
    core: Core,
    id: RepositoryId,
    number: u64,
}

fn pr() -> Pr {
    let s = Scenario::new();
    s.fx.commit(
        "main",
        "base",
        vec![
            write("modules/payroll/domain/shift.py", SHIFT),
            write("modules/payroll/application/compute.py", COMPUTE),
            write("modules/payroll/presentation/api.py", API),
            write("scripts/tool.py", "def run():\n    return 1\n"),
        ],
    );
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "work",
        vec![
            write(
                "modules/payroll/domain/shift.py",
                format!("{SHIFT}\nX = 1\n"),
            ),
            write(
                "modules/payroll/application/compute.py",
                format!("{COMPUTE}\nY = 1\n"),
            ),
            write(
                "modules/payroll/presentation/api.py",
                format!("{API}\nZ = 1\n"),
            ),
            write("scripts/tool.py", "def run():\n    return 2\n"),
        ],
    );
    let number = s.fx.open_pr("feature", "main");
    s.publish(number);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, number).expect("follow");
    Pr {
        _s: s,
        core,
        id,
        number,
    }
}

fn entry(name: &str, globs: &[&str]) -> LayerEntry {
    LayerEntry {
        name: name.into(),
        globs: globs.iter().map(|g| (*g).into()).collect(),
        priority: false,
    }
}

fn priority(name: &str, globs: &[&str]) -> LayerEntry {
    LayerEntry {
        priority: true,
        ..entry(name, globs)
    }
}

fn names(layers: &[LayerEntry]) -> Vec<&str> {
    layers.iter().map(|l| l.name.as_str()).collect()
}

fn structure_layers(pr: &Pr) -> Vec<String> {
    pr.core
        .pr_structure(pr.id, pr.number, ReadingDirection::DependenciesFirst)
        .unwrap()
        .structure
        .layers
        .iter()
        .map(|l| l.name.clone())
        .collect()
}

fn layer_of(files: &[LayerFile], path: &str) -> Option<String> {
    files
        .iter()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("{path} missing"))
        .layer
        .clone()
}

#[test]
fn the_default_is_the_detected_preset() {
    let pr = pr();
    let view = pr.core.layer_rules_view(pr.id).unwrap();
    assert!(!view.customised);
    assert_eq!(view.preset.as_deref(), Some("Python clean architecture"));
    // The preset's code layers between docs (read first) and other and tests (read last).
    assert_eq!(
        names(&view.layers),
        [
            "docs",
            "domain",
            "application",
            "infrastructure",
            "presentation",
            "other",
            "tests"
        ]
    );
    let flagged: Vec<&str> = view
        .layers
        .iter()
        .filter(|l| l.priority)
        .map(|l| l.name.as_str())
        .collect();
    assert_eq!(flagged, ["docs", "tests"]);
}

#[test]
fn rules_round_trip_and_reset_restores_the_preset() {
    let pr = pr();
    let layers = vec![
        entry("ui", &["**/presentation/**"]),
        entry("core", &["**/domain/**", "**/application/**"]),
    ];
    let saved = pr.core.set_layer_rules(pr.id, layers.clone()).unwrap();
    assert!(saved.customised);
    assert_eq!(saved.layers, layers);
    assert_eq!(pr.core.layer_rules_view(pr.id).unwrap(), saved);

    let reset = pr.core.reset_layer_rules(pr.id).unwrap();
    assert!(!reset.customised);
    assert_eq!(names(&reset.layers)[1], "domain");
    assert_eq!(pr.core.layer_rules_view(pr.id).unwrap(), reset);
}

#[test]
fn an_invalid_glob_or_name_is_refused_and_nothing_is_saved() {
    let pr = pr();
    let error = pr
        .core
        .set_layer_rules(pr.id, vec![entry("broken", &["src/[abc"])])
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("src/[abc") && error.contains("broken"),
        "{error}"
    );
    assert!(
        pr.core
            .set_layer_rules(pr.id, vec![entry(" ", &["a"])])
            .is_err()
    );
    assert!(
        pr.core
            .set_layer_rules(pr.id, vec![entry("a", &["x"]), entry("a", &["y"])])
            .is_err()
    );
    assert!(!pr.core.layer_rules_view(pr.id).unwrap().customised);
}

#[test]
fn the_preview_places_each_changed_file_and_accepts_unsaved_rules() {
    let pr = pr();
    let files = pr.core.layer_preview(pr.id, pr.number, None).unwrap();
    assert_eq!(files.len(), 4);
    assert_eq!(
        layer_of(&files, "modules/payroll/domain/shift.py").as_deref(),
        Some("domain")
    );
    // Nothing else matches the script: the preset's catch-all takes it.
    assert_eq!(layer_of(&files, "scripts/tool.py").as_deref(), Some("other"));

    let edited = vec![
        entry("scripts", &["scripts/**"]),
        entry("rest", &["**/*.py"]),
    ];
    let files = pr
        .core
        .layer_preview(pr.id, pr.number, Some(edited))
        .unwrap();
    assert_eq!(
        layer_of(&files, "scripts/tool.py").as_deref(),
        Some("scripts")
    );
    assert_eq!(
        layer_of(&files, "modules/payroll/domain/shift.py").as_deref(),
        Some("rest")
    );
    // Previewing doesn't save.
    assert!(!pr.core.layer_rules_view(pr.id).unwrap().customised);
    assert!(
        pr.core
            .layer_preview(pr.id, pr.number, Some(vec![entry("x", &["a/[b"])]))
            .is_err()
    );
}

#[test]
fn custom_order_changes_the_structure_and_the_cache_follows_every_change() {
    let pr = pr();
    let before = structure_layers(&pr);
    assert_eq!(&before[..3], ["domain", "application", "presentation"]);

    // Presentation first.
    pr.core
        .set_layer_rules(
            pr.id,
            vec![
                entry("presentation", &["**/presentation/**"]),
                entry("application", &["**/application/**"]),
                entry("domain", &["**/domain/**"]),
            ],
        )
        .unwrap();
    let custom = structure_layers(&pr);
    assert_eq!(&custom[..3], ["presentation", "application", "domain"]);

    pr.core.reset_layer_rules(pr.id).unwrap();
    assert_eq!(structure_layers(&pr), before);
}

#[test]
fn a_priority_layer_claims_files_an_earlier_layer_matches_and_round_trips() {
    let pr = pr();
    let edited = vec![
        entry("domain", &["**/domain/**"]),
        priority("python", &["**/*.py"]),
    ];
    let files = pr
        .core
        .layer_preview(pr.id, pr.number, Some(edited.clone()))
        .unwrap();
    assert_eq!(
        layer_of(&files, "modules/payroll/domain/shift.py").as_deref(),
        Some("python")
    );

    let saved = pr.core.set_layer_rules(pr.id, edited.clone()).unwrap();
    assert_eq!(saved.layers, edited);
    assert_eq!(pr.core.layer_rules_view(pr.id).unwrap().layers, edited);
}
