//! Layer rules: preset detection, grouping by layer → module → file, overrides and reset.

mod support;

use reviewer_structure::{
    LayerPlacement, LayerRule, LayerRules, Preset, RulesOrigin, SourceProvider, StructureError,
    StructureOptions, build_structure, detect_presets, module_of,
};
use support::fixtures::{no_preset, python_clean_architecture, ts_frontend};
use support::{layer_names, layer_node_ids};

#[test]
fn python_clean_architecture_is_detected_and_read_domain_first() {
    let fixture = python_clean_architecture();
    let s = fixture.build();

    assert_eq!(
        s.rules.origin,
        RulesOrigin::Detected {
            presets: vec![Preset::PythonCleanArchitecture]
        }
    );
    assert_eq!(
        layer_names(&s),
        ["domain", "application", "infrastructure", "presentation"]
    );
    assert_eq!(
        s.layers.iter().map(|l| l.number).collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    assert!(
        s.layers
            .iter()
            .all(|l| l.modules.len() == 1 && l.modules[0].name == "payroll")
    );

    // Grouped by layer, then module, then file; the unparsed migration sits with infrastructure.
    let infrastructure = &s.layers[2];
    let files: Vec<&str> = infrastructure.modules[0]
        .files
        .iter()
        .map(|f| f.path.as_str())
        .collect();
    assert_eq!(
        files,
        [
            "modules/payroll/infrastructure/migrations/0002_overtime.sql",
            "modules/payroll/infrastructure/sql_repository.py"
        ]
    );
    assert_eq!(
        layer_node_ids(&s, "infrastructure"),
        [
            "modules/payroll/infrastructure/migrations/0002_overtime.sql#file",
            "modules/payroll/infrastructure/sql_repository.py#method:SqlShiftRepository.for_employee",
        ]
    );
}

#[test]
fn ts_frontend_is_detected_across_monorepo_packages() {
    let s = ts_frontend().build();

    assert_eq!(
        s.rules.origin,
        RulesOrigin::Detected {
            presets: vec![Preset::TsFrontend]
        }
    );
    assert_eq!(
        layer_names(&s),
        [
            "types/schemas",
            "api/services",
            "hooks/providers",
            "components",
            "routes"
        ]
    );
    let modules: Vec<Vec<&str>> = s
        .layers
        .iter()
        .map(|l| l.modules.iter().map(|m| m.name.as_str()).collect())
        .collect();
    assert_eq!(
        modules,
        [
            vec!["core"],
            vec!["web"],
            vec!["web"],
            vec!["web"],
            vec!["web"]
        ]
    );
    assert_eq!(
        layer_node_ids(&s, "types/schemas"),
        ["packages/core/src/schemas/shift.ts#module"]
    );
    assert_eq!(
        layer_node_ids(&s, "routes"),
        ["apps/web/src/routes/shifts.tsx#component:ShiftsRoute"]
    );
}

#[test]
fn a_repository_matching_no_preset_reads_docs_then_everything_else() {
    let s = no_preset().build();

    assert_eq!(s.rules, LayerRules::from_presets(&[]));
    assert_eq!(
        s.rules.layers.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
        ["docs", "other", "tests"]
    );
    // The README is docs; the tool's code lands in the catch-all, read in dependency order.
    assert_eq!(layer_names(&s), ["docs", "other"]);
    assert_eq!(layer_node_ids(&s, "docs"), ["README.md#file"]);
    assert!(matches!(s.layers[1].placement, LayerPlacement::Rule { .. }));
}

#[test]
fn priority_layers_claim_files_first_and_the_catch_all_takes_the_rest() {
    let rules = LayerRules::from_presets(&[Preset::PythonCleanArchitecture, Preset::TsFrontend]);
    let paths = [
        "docs/adr/0001-overtime.md",
        "modules/payroll/CONTEXT.md",
        "modules/payroll/domain/shift.py",
        "modules/payroll/domain/tests/test_shift.py",
        "modules/payroll/tests/unit/domain/test_shift.py",
        "modules/payroll/application/compute_payroll.py",
        "modules/i18n/locales/en/payroll.json",
        "modules/payroll/providers.py",
        "seed/factories/shift.py",
        "web/src/components/ShiftCard.tsx",
        "web/src/components/ShiftCard.test.tsx",
        "pyproject.toml",
    ];
    let layers: Vec<Option<&str>> = rules
        .assign(paths)
        .expect("valid globs")
        .into_iter()
        .map(|index| index.map(|i| rules.layers[i].name.as_str()))
        .collect();
    assert_eq!(
        layers,
        [
            Some("docs"),
            Some("docs"),
            Some("domain"),
            // Tests claim their files before the layer whose folder they sit in.
            Some("tests"),
            Some("tests"),
            Some("application"),
            Some("presentation"),
            // Nothing else matches module wiring or project files: the catch-all takes them.
            Some("other"),
            Some("tests"),
            Some("components"),
            Some("tests"),
            Some("other"),
        ]
    );
}

#[test]
fn a_custom_priority_layer_wins_over_an_earlier_match() {
    let paths = ["modules/payroll/domain/shift.py"];
    let without = LayerRules::custom(vec![
        LayerRule::new("domain", 0, &["**/domain/**"]),
        LayerRule::new("python", 1, &["**/*.py"]),
    ]);
    let with = LayerRules::custom(vec![
        LayerRule::new("domain", 0, &["**/domain/**"]),
        LayerRule::new("python", 1, &["**/*.py"]).with_priority(),
    ]);
    assert_eq!(without.assign(paths).unwrap(), [Some(0)]);
    assert_eq!(with.assign(paths).unwrap(), [Some(1)]);
}

#[test]
fn detection_needs_two_layers_of_the_preset_language() {
    // One stray `api/` folder isn't a frontend; Python under `modules/` needs two layers.
    assert!(detect_presets(["src/api/client.ts", "src/main.ts"]).is_empty());
    assert!(detect_presets(["modules/a/domain/x.py", "modules/a/tests/test_x.py"]).is_empty());
    assert!(detect_presets(["modules/a/domain/x.ts", "modules/a/application/y.ts"]).is_empty());
    assert!(
        detect_presets([
            "node_modules/x/hooks/a.ts",
            "node_modules/x/components/b.tsx"
        ])
        .is_empty()
    );
    assert_eq!(
        detect_presets(["src/hooks/useX.ts", "src/components/X.tsx"]),
        [Preset::TsFrontend]
    );
    assert_eq!(
        detect_presets([
            "backend/modules/a/domain/x.py",
            "backend/modules/b/presentation.py",
            "web/src/types/a.ts",
            "web/src/routes/b.tsx"
        ]),
        [Preset::PythonCleanArchitecture, Preset::TsFrontend]
    );
}

#[test]
fn both_presets_combine_with_backend_ranks_first() {
    let rules = LayerRules::from_presets(&[Preset::PythonCleanArchitecture, Preset::TsFrontend]);
    let ranked: Vec<(&str, i32)> = rules
        .layers
        .iter()
        .map(|l| (l.name.as_str(), l.rank))
        .collect();
    assert_eq!(
        ranked,
        [
            ("docs", 0),
            ("domain", 1),
            ("application", 2),
            ("infrastructure", 3),
            ("presentation", 4),
            ("types/schemas", 5),
            ("api/services", 6),
            ("hooks/providers", 7),
            ("components", 8),
            ("routes", 9),
            ("other", 10),
            ("tests", 11),
        ]
    );
}

#[test]
fn overriding_rules_reorders_renames_and_redefines_layers_and_reset_restores_the_preset() {
    let fixture = python_clean_architecture();
    let detected = fixture.build().rules;

    // Presentation first, application renamed, infrastructure narrowed to Python files.
    let custom = LayerRules::custom(vec![
        LayerRule::new("presentation", 0, &["**/modules/*/presentation/**"]),
        LayerRule::new("domain", 1, &["**/modules/*/domain/**"]),
        LayerRule::new("use cases", 2, &["**/modules/*/application/**"]),
        LayerRule::new("infrastructure", 3, &["**/modules/*/infrastructure/*.py"]),
    ]);
    let s = fixture.with_rules(custom.clone());
    assert_eq!(s.rules, custom);
    // The migration no longer matches a rule (and there's no catch-all), so it goes to the
    // final "other" layer.
    assert_eq!(
        layer_names(&s),
        ["presentation", "domain", "use cases", "infrastructure", "other"]
    );
    assert_eq!(s.layers[4].rank, 4);
    assert_eq!(s.layers[4].placement, LayerPlacement::Unmatched);
    assert_eq!(
        layer_node_ids(&s, "other"),
        ["modules/payroll/infrastructure/migrations/0002_overtime.sql#file"]
    );

    // Reset to preset: detection from the repository's paths gives the original rules back.
    let paths = fixture.source.list_paths().expect("paths");
    assert_eq!(LayerRules::detect(&paths), detected);
    assert_eq!(
        fixture.with_rules(LayerRules::detect(&paths)),
        fixture.build()
    );
}

#[test]
fn an_invalid_glob_is_an_error() {
    let fixture = python_clean_architecture();
    let options = StructureOptions {
        layer_rules: Some(LayerRules::custom(vec![LayerRule::new(
            "broken",
            0,
            &["modules/[a"],
        )])),
        ..Default::default()
    };
    let err = build_structure(&fixture.files, &fixture.source, &options).unwrap_err();
    assert!(
        matches!(err, StructureError::InvalidGlob { ref layer, .. } if layer == "broken"),
        "{err}"
    );
}

#[test]
fn modules_are_python_modules_packages_and_apps() {
    assert_eq!(module_of("src/modules/payroll/domain/shift.py"), "payroll");
    assert_eq!(module_of("packages/core/src/schemas/shift.ts"), "core");
    assert_eq!(module_of("apps/web/src/routes/index.tsx"), "web");
    assert_eq!(module_of("tool/cli.py"), "tool");
    assert_eq!(module_of("README.md"), "(root)");
}
