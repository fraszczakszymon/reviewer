//! What Settings shows: the operation catalog, the tools and the storage location.

mod support;

use serde_json::json;
use support::Sandbox;

#[test]
fn settings_list_every_catalog_operation_with_access_and_permission() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();

    let catalog = serde_json::to_value(core.operation_catalog()).unwrap();
    let rows = catalog.as_array().unwrap();

    let ids: Vec<&str> = rows.iter().map(|row| row["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            "R1", "R2", "R3", "R4", "R5", "R6", "R7", "R8", "R9", "R10", "R11", "R12", "R13", "W1",
            "W2", "W3", "W4", "W5", "W6", "W7", "W8", "W9", "W10", "W11"
        ]
    );
    for row in rows {
        let expected_access = if row["id"].as_str().unwrap().starts_with('R') {
            "read"
        } else {
            "write"
        };
        assert_eq!(row["access"], expected_access, "{row}");
        for field in ["name", "when", "api", "patPermission"] {
            assert!(
                !row[field].as_str().unwrap().is_empty(),
                "{field} missing in {row}"
            );
        }
    }
    assert_eq!(
        rows[0],
        json!({
            "id": "R1",
            "access": "read",
            "name": "Current user login",
            "when": "startup",
            "api": "GraphQL viewer",
            "patPermission": "none",
        })
    );
}

#[test]
fn the_environment_reports_tools_and_where_data_is_stored() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();

    let environment = core.environment();

    let git = environment
        .git
        .path
        .expect("git is installed on test machines");
    assert!(git.ends_with("/git"), "{git}");
    assert_eq!(environment.git.missing_hint, None);
    assert!(
        environment
            .database_path
            .starts_with(sandbox.data_dir().to_str().unwrap()),
        "{}",
        environment.database_path
    );
}
