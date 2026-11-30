//! Assigning people to a PR from the PR list (spec: user story 161; catalog operations R12, W9).
//!
//! The PR list's assignee avatars open a menu of everyone who can be assigned to the
//! repository's PRs (R12, loaded once per session and repository). Picking someone assigns or
//! unassigns them (W9, recorded in the audit log under the PR). Assigning yourself also follows
//! the PR, so it's on this machine ready for review. The cached PR lists pick up the new
//! assignees at once.
//!
//! Assignees are the one thing about a PR that Reviewer changes on GitHub besides reviews and
//! comments; titles, bodies, labels and state stay untouched.

use std::collections::HashMap;
use std::sync::Mutex;

use reviewer_github::{AssignableUser, RepoRef, SetAssigned};
use serde::Serialize;

use crate::Core;
use crate::audit;
use crate::error::{CoreError, Result};
use crate::follow::FollowedPr;
use crate::github::github_failure;
use crate::pull_requests::{PrAssignee, store as list_store};
use crate::registry::RepositoryId;

/// Someone who can be assigned to the repository's PRs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Assignable {
    pub login: String,
    /// Their profile name, when they set one.
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    /// It's you (listed first).
    pub is_viewer: bool,
}

/// What assigning or unassigning did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssigneeChange {
    /// The PR's assignees now, in GitHub's order.
    pub assignees: Vec<PrAssignee>,
    /// The PR, when assigning yourself just followed it.
    pub followed: Option<FollowedPr>,
}

/// R12 results for this session, per repository.
#[derive(Default)]
pub(crate) struct AssignableCache {
    users: Mutex<HashMap<RepositoryId, Vec<AssignableUser>>>,
}

impl AssignableCache {
    fn get(&self, repository_id: RepositoryId) -> Option<Vec<AssignableUser>> {
        self.lock().get(&repository_id).cloned()
    }

    fn put(&self, repository_id: RepositoryId, users: Vec<AssignableUser>) {
        self.lock().insert(repository_id, users);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<RepositoryId, Vec<AssignableUser>>> {
        self.users
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Core {
    /// Everyone who can be assigned to the repository's PRs, you first, then by login. Loaded
    /// from GitHub (R12) once per session; `refresh` loads it again.
    pub fn assignable_users(
        &self,
        repository_id: RepositoryId,
        refresh: bool,
    ) -> Result<Vec<Assignable>> {
        let users = self.assignable(repository_id, refresh)?;
        let viewer = self.viewer_login()?;
        let is_viewer = |login: &str| {
            viewer
                .as_deref()
                .is_some_and(|me| me.eq_ignore_ascii_case(login))
        };
        let mut out: Vec<Assignable> = users
            .into_iter()
            .map(|user| Assignable {
                is_viewer: is_viewer(&user.login),
                login: user.login,
                name: user.name,
                avatar_url: user.avatar_url,
            })
            .collect();
        out.sort_by(|a, b| {
            b.is_viewer
                .cmp(&a.is_viewer)
                .then_with(|| a.login.to_lowercase().cmp(&b.login.to_lowercase()))
        });
        Ok(out)
    }

    /// Assigns `login` to PR `number` (or unassigns them) on GitHub (W9). Assigning yourself
    /// also follows the PR when you don't follow it yet.
    pub fn set_pull_request_assignee(
        &self,
        repository_id: RepositoryId,
        number: u64,
        login: &str,
        assigned: bool,
    ) -> Result<AssigneeChange> {
        let repository = self.repository(repository_id)?;
        let repo = RepoRef::new(&repository.owner, &repository.name);
        let verb = if assigned { "assign" } else { "unassign" };
        let action = format!("{verb} {login} on #{number}");
        let failure = |error| github_failure(&action, &error);

        let user = self
            .assignable(repository_id, false)?
            .into_iter()
            .find(|user| user.login.eq_ignore_ascii_case(login))
            .ok_or_else(|| CoreError::InvalidAssignee {
                message: format!(
                    "{login} can't be assigned to {}'s PRs.",
                    repository.full_name
                ),
            })?;
        let mut pull_request_id = self
            .store
            .with(|conn| list_store::node_id(conn, repository_id, number))?;
        if pull_request_id.is_empty() {
            pull_request_id = self
                .github
                .pull_request_details(&repo.pr(number))
                .map_err(failure)?
                .summary
                .id;
        }

        let assignment = {
            let _audit = audit::scope(&repository.full_name, number);
            self.github
                .set_assigned(&SetAssigned {
                    pull_request_id,
                    user_id: user.id.clone(),
                    login: user.login.clone(),
                    assigned,
                })
                .map_err(failure)?
        };
        let assignees: Vec<PrAssignee> = assignment
            .assignees
            .into_iter()
            .map(|a| PrAssignee {
                login: a.login,
                name: a.name,
                avatar_url: a.avatar_url,
            })
            .collect();
        self.store
            .with(|conn| list_store::set_assignees(conn, repository_id, number, &assignees))?;

        let yourself = self
            .viewer_login()?
            .is_some_and(|me| me.eq_ignore_ascii_case(&user.login));
        let followed = if assigned && yourself && !self.is_followed(repository_id, number)? {
            Some(self.follow_pull_request(repository_id, number)?)
        } else {
            None
        };
        Ok(AssigneeChange {
            assignees,
            followed,
        })
    }

    /// R12 for the repository, from this session's cache when it was loaded already (also used
    /// for `@` suggestions, `mentions.rs`).
    pub(crate) fn assignable(
        &self,
        repository_id: RepositoryId,
        refresh: bool,
    ) -> Result<Vec<AssignableUser>> {
        if !refresh && let Some(users) = self.assignables.get(repository_id) {
            return Ok(users);
        }
        let repository = self.repository(repository_id)?;
        let repo = RepoRef::new(&repository.owner, &repository.name);
        let action = format!("load who can be assigned in {}", repository.full_name);
        let users = self
            .github
            .assignable_users(&repo)
            .map_err(|error| github_failure(&action, &error))?;
        self.assignables.put(repository_id, users.clone());
        Ok(users)
    }

    fn is_followed(&self, repository_id: RepositoryId, number: u64) -> Result<bool> {
        self.store.with(|conn| {
            Ok(crate::follow::followed_numbers(conn, repository_id)?.contains(&number))
        })
    }
}
