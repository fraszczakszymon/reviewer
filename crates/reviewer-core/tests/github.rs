//! GitHub status (R1) and repository details (R2), driven through the core service API against
//! the fake GitHub.

mod support;

use reviewer_core::GitHubStatus;
use reviewer_github::{Error, OperationId, RepoRef};
use support::{Sandbox, VIEWER, set_remote_head};

fn r2_calls(sandbox: &Sandbox) -> usize {
    sandbox
        .github
        .reads()
        .iter()
        .filter(|read| read.operation == OperationId::R2)
        .count()
}

#[test]
fn github_status_reports_the_gh_login() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();

    assert_eq!(
        core.github_status(),
        GitHubStatus::SignedIn {
            login: VIEWER.into()
        }
    );
}

#[test]
fn github_status_explains_what_is_wrong() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();

    sandbox.github.fail_next(
        OperationId::R1,
        Error::NotAuthenticated {
            message: "no token".into(),
        },
    );
    assert!(matches!(
        core.github_status(),
        GitHubStatus::NotAuthenticated { message } if message.contains("gh auth login")
    ));

    sandbox.github.fail_next(OperationId::R1, Error::GhMissing);
    assert!(matches!(
        core.github_status(),
        GitHubStatus::GhMissing { message } if message.contains("brew install gh")
    ));

    sandbox.github.set_offline(true);
    assert!(matches!(core.github_status(), GitHubStatus::Offline { .. }));
}

#[test]
fn registering_fills_in_github_details() {
    let sandbox = Sandbox::new();
    let clone = sandbox.clone_of("widgets", "git@github.com:acme/widgets.git");
    // Locally the remote HEAD says `develop`; GitHub's answer wins.
    set_remote_head(&clone, "origin", "develop");
    let info = sandbox
        .github
        .add_repository(&RepoRef::new("acme", "widgets"), "main");
    let core = sandbox.open_core();

    let registration = core.register_repository(&clone).unwrap();

    assert_eq!(registration.github_warning, None);
    let repository = registration.repository;
    assert_eq!(repository.github_node_id.as_deref(), Some(info.id.as_str()));
    assert_eq!(repository.viewer_permission.as_deref(), Some("WRITE"));
    assert_eq!(repository.default_branch, "main");
    assert_eq!(core.repository(repository.id).unwrap(), repository);
}

#[test]
fn registering_offline_works_and_details_follow_once_online() {
    let sandbox = Sandbox::new();
    let clone = sandbox.clone_of("widgets", "git@github.com:acme/widgets.git");
    sandbox
        .github
        .add_repository(&RepoRef::new("acme", "widgets"), "main");
    sandbox.github.set_offline(true);
    let core = sandbox.open_core();

    let registration = core.register_repository(&clone).unwrap();

    let warning = registration.github_warning.expect("a warning");
    assert!(warning.contains("can't be reached"), "{warning}");
    assert_eq!(registration.repository.github_node_id, None);
    // Still offline: nothing to refresh, and no error.
    assert!(core.refresh_repository_details().unwrap().is_empty());

    sandbox.github.set_offline(false);
    let updated = core.refresh_repository_details().unwrap();

    assert_eq!(updated.len(), 1);
    assert!(updated[0].github_node_id.is_some());
    assert_eq!(updated[0].viewer_permission.as_deref(), Some("WRITE"));
    // Nothing left to resolve.
    assert!(core.refresh_repository_details().unwrap().is_empty());
}

#[test]
fn a_repository_github_cannot_see_is_registered_with_a_warning() {
    let sandbox = Sandbox::new();
    let clone = sandbox.clone_of("secret", "git@github.com:acme/secret.git");
    let core = sandbox.open_core();

    let registration = core.register_repository(&clone).unwrap();

    let warning = registration.github_warning.expect("a warning");
    assert!(warning.contains("can't see it on GitHub"), "{warning}");
    assert_eq!(registration.repository.github_node_id, None);
}

#[test]
fn a_resolved_repository_is_not_looked_up_again() {
    let sandbox = Sandbox::new();
    let clone = sandbox.clone_of("widgets", "git@github.com:acme/widgets.git");
    let worktree = sandbox.add_worktree(&clone, "widgets--feature");
    sandbox
        .github
        .add_repository(&RepoRef::new("acme", "widgets"), "main");
    let core = sandbox.open_core();

    core.register_repository(&clone).unwrap();
    core.register_repository(&worktree).unwrap();
    core.refresh_repository_details().unwrap();

    assert_eq!(r2_calls(&sandbox), 1);
}
