//! Repository registry, driven through the core service API.

mod support;

use reviewer_core::{Core, CoreConfig, RegistrationOutcome, Repository, RepositoryId, ToolEnv};
use support::{Sandbox, add_remote_branch, path_str, set_remote_head};

fn folders(repository: &Repository) -> Vec<&str> {
    repository.folders.iter().map(|f| f.path.as_str()).collect()
}

#[test]
fn registering_a_clone_adds_its_github_repository() {
    let sandbox = Sandbox::new();
    let clone = sandbox.clone_of("widgets", "git@github.com:acme/widgets.git");
    set_remote_head(&clone, "origin", "develop");
    let core = sandbox.open_core();

    let registration = core.register_repository(&clone).unwrap();

    assert_eq!(registration.outcome, RegistrationOutcome::Added);
    let repository = &registration.repository;
    assert_eq!(repository.full_name, "acme/widgets");
    assert_eq!(repository.owner, "acme");
    assert_eq!(repository.name, "widgets");
    assert_eq!(repository.default_branch, "develop");
    assert_eq!(repository.remote_name, "origin");
    assert_eq!(repository.remote_url, "git@github.com:acme/widgets.git");
    assert_eq!(repository.common_git_dir, path_str(&clone.join(".git")));
    assert_eq!(folders(repository), [path_str(&clone)]);
    assert_eq!(
        core.list_repositories().unwrap(),
        std::slice::from_ref(repository)
    );
}

#[test]
fn another_worktree_of_the_same_clone_resolves_to_the_existing_repository() {
    let sandbox = Sandbox::new();
    let clone = sandbox.clone_of("widgets", "https://github.com/acme/widgets.git");
    let worktree = sandbox.add_worktree(&clone, "widgets--FEAT-1707");
    let core = sandbox.open_core();

    let first = core.register_repository(&worktree).unwrap();
    let second = core.register_repository(&clone).unwrap();

    assert_eq!(first.outcome, RegistrationOutcome::Added);
    assert_eq!(second.outcome, RegistrationOutcome::AlreadyRegistered);
    assert_eq!(second.repository.id, first.repository.id);
    // Registering through a worktree brings the whole clone: main clone first.
    assert_eq!(
        folders(&first.repository),
        [path_str(&clone), path_str(&worktree)]
    );
    assert_eq!(first.repository, second.repository);
    let all = core.list_repositories().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0], second.repository);
}

#[test]
fn registering_a_known_folder_again_changes_nothing() {
    let sandbox = Sandbox::new();
    let clone = sandbox.clone_of("widgets", "git@github.com:acme/widgets.git");
    let nested = clone.join("src/components");
    std::fs::create_dir_all(&nested).unwrap();
    let core = sandbox.open_core();
    let added = core.register_repository(&clone).unwrap();

    let again = core.register_repository(&clone).unwrap();
    let from_inside = core.register_repository(&nested).unwrap();

    for registration in [&again, &from_inside] {
        assert_eq!(registration.outcome, RegistrationOutcome::AlreadyRegistered);
        assert_eq!(registration.repository, added.repository);
    }
}

#[test]
fn a_folder_outside_git_is_refused_and_nothing_is_registered() {
    let sandbox = Sandbox::new();
    let folder = sandbox.folder("notes");
    let core = sandbox.open_core();

    let error = core.register_repository(&folder).unwrap_err();

    assert_eq!(error.code(), "not_a_git_repository");
    assert_eq!(
        error.to_string(),
        format!(
            "{} isn't inside a git repository. Pick the folder of a local clone or one of its worktrees.",
            folder.display()
        )
    );
    assert!(core.list_repositories().unwrap().is_empty());
}

#[test]
fn a_missing_folder_is_refused() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();

    let error = core.register_repository(sandbox.path("gone")).unwrap_err();

    assert_eq!(error.code(), "folder_not_found");
    assert!(error.to_string().contains("gone"), "{error}");
}

#[test]
fn a_clone_without_a_github_remote_is_refused_and_nothing_is_registered() {
    let sandbox = Sandbox::new();
    let no_remotes = sandbox.clone_with_remotes("scratch", &[]);
    let elsewhere = sandbox.clone_of("mirror", "git@gitlab.com:acme/widgets.git");
    let core = sandbox.open_core();

    let error = core.register_repository(&no_remotes).unwrap_err();
    assert_eq!(error.code(), "no_github_remote");
    assert_eq!(
        error.to_string(),
        format!(
            "{} has no remotes. Reviewer needs a remote on github.com to know which repository this is.",
            no_remotes.display()
        )
    );

    let error = core.register_repository(&elsewhere).unwrap_err();
    assert_eq!(error.code(), "no_github_remote");
    assert!(
        error
            .to_string()
            .contains("(origin git@gitlab.com:acme/widgets.git)"),
        "{error}"
    );

    assert!(core.list_repositories().unwrap().is_empty());
}

#[test]
fn owner_and_repo_are_read_from_ssh_and_https_remotes() {
    for url in [
        "git@github.com:acme/widgets.git",
        "ssh://git@github.com/acme/widgets.git",
        "https://github.com/acme/widgets",
    ] {
        let sandbox = Sandbox::new();
        let clone = sandbox.clone_of("widgets", url);
        let core = sandbox.open_core();

        let repository = core.register_repository(&clone).unwrap().repository;

        assert_eq!(repository.full_name, "acme/widgets", "{url}");
    }
}

#[test]
fn the_upstream_remote_wins_over_a_fork_and_non_github_remotes_are_skipped() {
    let sandbox = Sandbox::new();
    let fork = sandbox.clone_with_remotes(
        "fork",
        &[
            ("origin", "git@github.com:someone/widgets.git"),
            ("upstream", "git@github.com:acme/widgets.git"),
        ],
    );
    let mirrored = sandbox.clone_with_remotes(
        "mirrored",
        &[
            ("origin", "git@gitlab.com:acme/gadgets.git"),
            ("hub", "https://github.com/acme/gadgets.git"),
        ],
    );
    let core = sandbox.open_core();

    let fork = core.register_repository(&fork).unwrap().repository;
    let mirrored = core.register_repository(&mirrored).unwrap().repository;

    assert_eq!(
        (fork.full_name.as_str(), fork.remote_name.as_str()),
        ("acme/widgets", "upstream")
    );
    assert_eq!(
        (mirrored.full_name.as_str(), mirrored.remote_name.as_str()),
        ("acme/gadgets", "hub")
    );
}

#[test]
fn the_default_branch_falls_back_when_the_remote_has_no_head() {
    let sandbox = Sandbox::new();
    let legacy = sandbox.clone_of("legacy", "git@github.com:acme/legacy.git");
    add_remote_branch(&legacy, "origin", "master");
    let fresh = sandbox.clone_of("fresh", "git@github.com:acme/fresh.git");
    let core = sandbox.open_core();

    let legacy = core.register_repository(&legacy).unwrap().repository;
    let fresh = core.register_repository(&fresh).unwrap().repository;

    assert_eq!(legacy.default_branch, "master");
    assert_eq!(fresh.default_branch, "main");
}

#[test]
fn a_second_clone_of_a_registered_repository_is_refused() {
    let sandbox = Sandbox::new();
    let first = sandbox.clone_of("widgets", "git@github.com:acme/widgets.git");
    let second = sandbox.clone_of("widgets-copy", "https://github.com/Acme/Widgets.git");
    let core = sandbox.open_core();
    core.register_repository(&first).unwrap();

    let error = core.register_repository(&second).unwrap_err();

    assert_eq!(error.code(), "registered_from_another_clone");
    assert!(error.to_string().contains(path_str(&first)), "{error}");
    assert_eq!(core.list_repositories().unwrap().len(), 1);
}

#[test]
fn removing_a_repository_forgets_it_and_its_folders() {
    let sandbox = Sandbox::new();
    let clone = sandbox.clone_of("widgets", "git@github.com:acme/widgets.git");
    let worktree = sandbox.add_worktree(&clone, "widgets--feature");
    let other = sandbox.clone_of("gadgets", "git@github.com:acme/gadgets.git");
    let core = sandbox.open_core();
    let widgets = core.register_repository(&clone).unwrap().repository;
    core.register_repository(&worktree).unwrap();
    let gadgets = core.register_repository(&other).unwrap().repository;

    core.remove_repository(widgets.id).unwrap();

    assert_eq!(core.list_repositories().unwrap(), [gadgets]);
    assert!(clone.join(".git").is_dir(), "the clone itself is untouched");
    let error = core.remove_repository(widgets.id).unwrap_err();
    assert_eq!(error.code(), "repository_not_found");
    // Registering it again starts afresh.
    let again = core.register_repository(&worktree).unwrap();
    assert_eq!(again.outcome, RegistrationOutcome::Added);
    assert_eq!(
        folders(&again.repository),
        [path_str(&clone), path_str(&worktree)]
    );
}

#[test]
fn an_unknown_repository_id_is_reported() {
    let sandbox = Sandbox::new();
    let core = sandbox.open_core();

    let error = core.repository(RepositoryId(42)).unwrap_err();

    assert_eq!(error.code(), "repository_not_found");
    assert_eq!(
        error.to_string(),
        "That repository isn't registered any more."
    );
}

#[test]
fn registrations_survive_reopening_the_database() {
    let sandbox = Sandbox::new();
    let clone = sandbox.clone_of("widgets", "git@github.com:acme/widgets.git");
    let worktree = sandbox.add_worktree(&clone, "widgets--feature");
    let before = {
        let core = sandbox.open_core();
        core.register_repository(&clone).unwrap();
        core.register_repository(&worktree).unwrap();
        core.list_repositories().unwrap()
    };

    let reopened = sandbox.open_core();

    assert_eq!(reopened.list_repositories().unwrap(), before);
    assert_eq!(
        reopened.register_repository(&worktree).unwrap().outcome,
        RegistrationOutcome::AlreadyRegistered
    );
}

#[test]
fn git_is_resolved_on_the_injected_path() {
    let sandbox = Sandbox::new();
    let clone = sandbox.clone_of("widgets", "git@github.com:acme/widgets.git");
    let empty_bin = sandbox.folder("empty-bin");
    let core =
        Core::open(CoreConfig::new(sandbox.data_dir()).tools(ToolEnv::with_path(&empty_bin)))
            .unwrap();

    let error = core.register_repository(&clone).unwrap_err();

    assert_eq!(error.code(), "git_not_found");
    let environment = core.environment();
    assert_eq!(environment.git.path, None);
    assert!(environment.git.missing_hint.is_some());
    assert_eq!(environment.search_path, path_str(&empty_bin));
}

#[test]
fn the_core_can_be_shared_across_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Core>();
}

#[test]
fn worktrees_are_read_live_from_git() {
    let sandbox = Sandbox::new();
    let clone = sandbox.clone_of("widgets", "git@github.com:acme/widgets.git");
    let core = sandbox.open_core();
    let id = core.register_repository(&clone).unwrap().repository.id;

    // Created after registration: shows up without registering it.
    let worktree = sandbox.add_worktree(&clone, "widgets--FEAT-1707");
    let repository = core.repository(id).unwrap();
    assert_eq!(
        folders(&repository),
        [path_str(&clone), path_str(&worktree)]
    );
    let main = &repository.folders[0];
    assert!(main.is_main);
    let linked = &repository.folders[1];
    assert!(!linked.is_main);
    assert_eq!(linked.branch.as_deref(), Some("widgets--FEAT-1707"));
    assert_eq!(core.list_repositories().unwrap(), [repository]);

    // Removed with git: gone from the list.
    support::git(&clone, &["worktree", "remove", path_str(&worktree)]);
    assert_eq!(folders(&core.repository(id).unwrap()), [path_str(&clone)]);

    // Deleted by hand (git would call it prunable): also gone.
    let stale = sandbox.add_worktree(&clone, "widgets--stale");
    std::fs::remove_dir_all(&stale).unwrap();
    assert_eq!(folders(&core.repository(id).unwrap()), [path_str(&clone)]);
}

#[test]
fn a_clone_that_disappeared_keeps_its_repository_with_no_folders() {
    let sandbox = Sandbox::new();
    let clone = sandbox.clone_of("widgets", "git@github.com:acme/widgets.git");
    let core = sandbox.open_core();
    let id = core.register_repository(&clone).unwrap().repository.id;

    std::fs::remove_dir_all(&clone).unwrap();

    assert!(core.repository(id).unwrap().folders.is_empty());
}
