//! Settings → System's disk usage: the database, and per repository the private refs and the
//! objects only they reach; unfollowing gives the refs back, compacting the database's space.

mod support;

use reviewer_testkit::{numbered_lines, write};
use support::scenario::Scenario;

/// A PR whose commit adds a file of its own (reached only through Reviewer's refs once fetched).
fn feature_pr(s: &Scenario) -> u64 {
    s.fx.create_branch("feature", "main");
    s.fx.commit(
        "feature",
        "feature work",
        vec![write("src/feature.py", numbered_lines("feature", 1..=200))],
    );
    let pr = s.fx.open_pr("feature", "main");
    s.publish_with(pr, |new| new.title("Add the feature").author("alice"));
    pr
}

#[test]
fn following_shows_in_the_repository_usage_and_unfollowing_takes_it_back() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();

    let before = core.disk_usage().unwrap();
    assert!(before.database_bytes > 0);
    let repository = &before.repositories[0];
    assert_eq!(repository.repository_id, id);
    assert_eq!(
        (repository.followed, repository.refs, repository.bytes),
        (0, 0, 0)
    );
    assert_eq!(repository.error, None);

    core.follow_pull_request(id, pr).unwrap();
    let following = core.disk_usage().unwrap();
    let repository = &following.repositories[0];
    assert_eq!((repository.followed, repository.refs), (1, 3));
    assert!(repository.bytes > 0, "{repository:?}");

    core.unfollow_pull_request(id, pr).unwrap();
    let after = core.disk_usage().unwrap();
    let repository = &after.repositories[0];
    assert_eq!(
        (repository.followed, repository.refs, repository.bytes),
        (0, 0, 0)
    );
}

#[test]
fn compacting_gives_the_freed_space_back() {
    let s = Scenario::new();
    let pr = feature_pr(&s);
    let (core, id) = s.core_with_repository();
    core.follow_pull_request(id, pr).unwrap();
    core.unfollow_pull_request(id, pr).unwrap();

    let compacted = core.compact_database().unwrap();
    assert_eq!(compacted.database_reclaimable_bytes, 0);
    assert!(compacted.database_bytes > 0);
}
