//! The PR list of a repository (spec: user stories 4–7; catalog operations R1, R3, R4, R11).
//!
//! Each repository has one list per [`PrFilter`]. Refreshing loads it from GitHub and stores it,
//! so the last loaded list (with the time it was loaded) stays visible offline. Stacked PRs come
//! back as trees: a PR whose base branch is another open PR's head branch nests under it.
//!
//! A refresh also tells which followed PRs GitHub shows at a newer head than Reviewer has
//! recorded ([`PullRequestList::followed_moved`], story 204), so the app syncs them at once.
//!
//! The repository screen shows the [`PrFilter::AllOpen`] list in two sections: every open PR,
//! and yours ([`PullRequestList::mine`]), split off here by author against your GitHub login, so
//! one R3 load serves both. The login is the one R1 last reported, stored so it works offline.

pub(crate) mod store;

use std::collections::{HashMap, HashSet};

use reviewer_github::{
    CiRollup, Mergeable, PullRequestSummary, RepoRef, RequestedReviewer, ReviewState, ReviewStatus,
    SearchFilter, StackMember, StackNode, StackTree, build_stack_trees, stack_path,
};
use serde::{Deserialize, Serialize};

use crate::Core;
use crate::error::Result;
use crate::github::github_failure;
use crate::registry::RepositoryId;

/// Which open PRs the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PrFilter {
    /// Your review was requested, directly or from one of your teams (R4).
    ReviewRequested,
    /// You opened them (R4).
    Mine,
    /// You authored, were requested, are assigned, were mentioned or commented (R4).
    InvolvesMe,
    /// Every open PR (R3).
    AllOpen,
}

impl PrFilter {
    pub const ALL: [PrFilter; 4] = [
        PrFilter::ReviewRequested,
        PrFilter::Mine,
        PrFilter::InvolvesMe,
        PrFilter::AllOpen,
    ];

    /// How the filter is stored.
    fn key(self) -> &'static str {
        match self {
            PrFilter::ReviewRequested => "reviewRequested",
            PrFilter::Mine => "mine",
            PrFilter::InvolvesMe => "involvesMe",
            PrFilter::AllOpen => "allOpen",
        }
    }

    /// The R4 search behind the filter; `None` for every open PR (R3).
    fn search(self) -> Option<SearchFilter> {
        match self {
            PrFilter::ReviewRequested => Some(SearchFilter::ReviewRequested),
            PrFilter::Mine => Some(SearchFilter::Mine),
            PrFilter::InvolvesMe => Some(SearchFilter::InvolvesMe),
            PrFilter::AllOpen => None,
        }
    }
}

/// A repository's PR list for one filter, as last loaded from GitHub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestList {
    pub repository_id: RepositoryId,
    pub filter: PrFilter,
    /// When the list was loaded from GitHub (UTC, RFC 3339). `None` if it never was.
    pub loaded_at: Option<String>,
    /// Every listed PR, most recently updated first.
    pub pull_requests: Vec<PullRequestRow>,
    /// The same PRs as stack trees (`main ← #1960 ← #1961 ← …`), in the same order. A lone PR
    /// is a tree of one.
    pub stacks: Vec<PrStack>,
    /// Your GitHub login (R1) as last seen. `None` until GitHub was reached once.
    pub viewer_login: Option<String>,
    /// Your PRs (rows with [`PullRequestRow::by_viewer`]) as stack trees, with the PRs they're
    /// stacked on so each stack still reads down to its base branch; the same order as
    /// [`Self::stacks`]. Empty while your login isn't known.
    pub mine: Vec<PrStack>,
    /// Set by a refresh when the list loaded but part of it didn't (CI status).
    pub warning: Option<String>,
    /// Followed PRs this refresh saw at another head commit or base branch than their newest
    /// recorded revision: GitHub has a revision Reviewer hasn't fetched yet, which the next sync
    /// ([`Core::sync_followed_pull_requests`]) records, so the app syncs now rather than wait for
    /// the background sync. Always empty from [`Core::pull_request_list`] (a cached list may be
    /// older than the revisions).
    pub followed_moved: Vec<u64>,
}

/// One PR in the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestRow {
    /// The PR's node id (what W9 assigns on). Empty in lists cached before it was kept.
    #[serde(default)]
    pub node_id: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    /// `None` for a deleted account.
    pub author: Option<PrAuthor>,
    /// The author's avatar on GitHub (see [`Core::download_avatars`]).
    #[serde(default)]
    pub author_avatar_url: Option<String>,
    pub is_draft: bool,
    pub base_ref_name: String,
    pub head_ref_name: String,
    pub head_ref_oid: String,
    /// The head branch lives in a fork.
    pub is_cross_repository: bool,
    pub head_repository_owner: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// Pending review requests: logins, and `org/team` for teams.
    pub requested_reviewers: Vec<String>,
    /// Up to 10 assignees, in GitHub's order. Missing from lists cached before assignees were
    /// loaded; the next refresh fills them in.
    #[serde(default)]
    pub assignees: Vec<PrAssignee>,
    /// CI on the head commit (R11). `None` when it has no checks or statuses, or CI couldn't be
    /// loaded.
    pub ci: Option<CiSummary>,
    /// Where it stands with its reviewers. `None` in lists cached before it was loaded; the
    /// next refresh fills it in.
    #[serde(default)]
    pub review_status: Option<ReviewStatus>,
    /// GitHub still requires a review before it can be merged (another approval, a code owner's,
    /// or one after the latest push), approved or not (story 221). False in lists cached before.
    #[serde(default)]
    pub review_required: bool,
    /// Each reviewer's latest approval or change request (story 205's hover card). Empty in
    /// lists cached before they were loaded.
    #[serde(default)]
    pub latest_reviews: Vec<PrVerdict>,
    /// Lines added and deleted, and files changed. `None` in lists cached before it was loaded.
    #[serde(default)]
    pub size: Option<PrSize>,
    /// Whether its branch conflicts with its base; `None` while GitHub hasn't worked it out (it
    /// does after a push), and in lists cached before it was loaded.
    #[serde(default)]
    pub has_conflicts: Option<bool>,
    /// `false` for a PR that doesn't match the filter itself but is listed because a matching PR
    /// is stacked on it, so stacks still read down to their base branch.
    pub matches_filter: bool,
    /// Whether you follow this PR. Always current: read from the followed PRs, not the cache.
    #[serde(skip_deserializing)]
    pub followed: bool,
    /// You opened it: its author is your GitHub login ([`PullRequestList::viewer_login`]).
    #[serde(skip_deserializing)]
    pub by_viewer: bool,
    /// Your review is requested on it, by name. Requests to your teams aren't marked: team
    /// membership isn't part of the operation catalog (R4's search knows it, but the list is
    /// built from R3 alone).
    #[serde(skip_deserializing)]
    pub review_requested: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrAuthor {
    pub login: String,
    pub is_bot: bool,
    /// Their profile name, when they have one.
    #[serde(default)]
    pub name: Option<String>,
}

/// Someone assigned to a PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrAssignee {
    pub login: String,
    /// Their profile name, when they have one. Missing from lists cached before names were
    /// loaded.
    #[serde(default)]
    pub name: Option<String>,
    /// Their avatar on GitHub (see [`Core::download_avatars`]).
    pub avatar_url: Option<String>,
}

/// A reviewer's latest approval or change request on a PR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrVerdict {
    pub login: String,
    /// Their profile name, when they have one.
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    /// Approved; else changes requested.
    pub approved: bool,
}

/// The size of a PR's diff, as GitHub counts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrSize {
    pub additions: u64,
    pub deletions: u64,
    pub changed_files: u64,
}

/// CI status of a PR's head commit (R11): check runs and commit statuses, bucketed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CiSummary {
    pub state: CiState,
    pub total: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub pending: u64,
    /// Neutral, skipped or stale outcomes.
    pub neutral: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CiState {
    Success,
    Failure,
    Error,
    Pending,
    Expected,
}

/// One stack: a root PR and everything stacked on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrStack {
    /// The root's base branch: usually the default branch, otherwise a branch with no open PR
    /// (for example, its PR was merged or closed).
    pub base_ref_name: String,
    pub root: PrStackNode,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrStackNode {
    pub number: u64,
    pub children: Vec<PrStackNode>,
}

impl Core {
    /// The last loaded list, from this machine only (works offline). A list that was never
    /// loaded is empty, with no `loaded_at`.
    pub fn pull_request_list(
        &self,
        repository_id: RepositoryId,
        filter: PrFilter,
    ) -> Result<PullRequestList> {
        let (loaded_at, mut rows, followed, viewer_login) = self.store.with(|conn| {
            let (loaded_at, rows) = store::load(conn, repository_id, filter)?;
            let followed = crate::follow::followed_numbers(conn, repository_id)?;
            let viewer_login = store::viewer_login(conn)?;
            Ok((loaded_at, rows, followed, viewer_login))
        })?;
        let is_viewer = |login: &str| {
            viewer_login
                .as_deref()
                .is_some_and(|me| me.eq_ignore_ascii_case(login))
        };
        for row in &mut rows {
            row.followed = followed.contains(&row.number);
            row.by_viewer = row.author.as_ref().is_some_and(|a| is_viewer(&a.login));
            row.review_requested = row.requested_reviewers.iter().any(|r| is_viewer(r));
        }
        let stacks = stacks_by_activity(&rows);
        let mine = mine(&rows);
        Ok(PullRequestList {
            repository_id,
            filter,
            loaded_at,
            pull_requests: rows,
            stacks,
            viewer_login,
            mine,
            warning: None,
            followed_moved: Vec::new(),
        })
    }

    /// Your GitHub login as R1 last reported it, if it ever did.
    pub(crate) fn viewer_login(&self) -> Result<Option<String>> {
        self.store.with(|conn| store::viewer_login(conn))
    }

    /// Remembers your GitHub login (from R1), so the list can tell your PRs apart offline.
    pub(crate) fn remember_viewer_login(&self, login: &str) -> Result<()> {
        self.store
            .with(|conn| store::save_viewer_login(conn, login))
    }

    /// Loads the list from GitHub (R3 or R4, then R11 for CI) and stores it as the last loaded
    /// one. When GitHub can't be reached this fails with [`crate::CoreError::Offline`], and the
    /// last loaded list stays available through [`Core::pull_request_list`].
    pub fn refresh_pull_request_list(
        &self,
        repository_id: RepositoryId,
        filter: PrFilter,
    ) -> Result<PullRequestList> {
        let repository = self.repository(repository_id)?;
        let repo = RepoRef::new(&repository.owner, &repository.name);
        let action = format!("load the PRs of {}", repository.full_name);
        let failure = |error| github_failure(&action, &error);

        let open = self.github.open_pull_requests(&repo).map_err(failure)?;
        let open_count = open.len();
        // Your login tells your PRs apart. It's asked for (R1) only while it isn't known: the app
        // refreshes it on launch through `github_status`. Without it the list still loads.
        if self.store.with(|conn| store::viewer_login(conn))?.is_none()
            && let Ok(viewer) = self.github.viewer()
        {
            self.remember_viewer_login(&viewer.login)?;
        }
        let listed = match filter.search() {
            None => open.into_iter().map(|pr| (pr, true)).collect(),
            Some(search) => {
                let matching = self
                    .github
                    .search_pull_requests(&repo, search)
                    .map_err(failure)?;
                with_stack_context(open, matching)
            }
        };

        // CI is a nice-to-have: the list is still useful without it.
        let prs: Vec<_> = listed.iter().map(|(pr, _)| repo.pr(pr.number)).collect();
        let (ci, warning) = if prs.is_empty() {
            (HashMap::new(), None)
        } else {
            match self.github.ci_status(&prs) {
                Ok(statuses) => (
                    statuses
                        .into_iter()
                        .filter_map(|status| Some((status.pr.number, status.rollup?)))
                        .collect(),
                    None,
                ),
                Err(error) => (
                    HashMap::new(),
                    Some(format!("CI status couldn't be loaded: {error}.")),
                ),
            }
        };

        let mut rows: Vec<PullRequestRow> = listed
            .into_iter()
            .map(|(pr, matches)| {
                let ci = ci.get(&pr.number).map(CiSummary::from);
                PullRequestRow::new(pr, ci, matches)
            })
            .collect();
        rows.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then(b.number.cmp(&a.number))
        });

        let latest = self.store.with(|conn| {
            store::save(conn, repository_id, filter, &rows, open_count)?;
            crate::sync::latest_heads(conn, repository_id)
        })?;
        let mut list = self.pull_request_list(repository_id, filter)?;
        list.warning = warning;
        list.followed_moved = rows
            .iter()
            .filter(|row| {
                latest.get(&row.number).is_some_and(|(head, base)| {
                    *head != row.head_ref_oid || *base != row.base_ref_name
                })
            })
            .map(|row| row.number)
            .collect();
        Ok(list)
    }
}

/// Stack trees of `rows` (most recently updated first), the stack with the most recently updated
/// PR first: a push to the top of a stack brings the whole stack up.
fn stacks_by_activity(rows: &[PullRequestRow]) -> Vec<PrStack> {
    let updated: HashMap<u64, &str> = rows
        .iter()
        .map(|row| (row.number, row.updated_at.as_str()))
        .collect();
    fn latest<'a>(node: &StackNode, updated: &HashMap<u64, &'a str>) -> &'a str {
        node.children
            .iter()
            .map(|child| latest(child, updated))
            .chain(updated.get(&node.number).copied())
            .max()
            .unwrap_or_default()
    }
    let mut trees = build_stack_trees(rows);
    // Stable, so stacks updated at the same time keep the list order.
    trees.sort_by(|a, b| latest(&b.root, &updated).cmp(latest(&a.root, &updated)));
    trees.into_iter().map(PrStack::from).collect()
}

/// Your PRs as stack trees: the stacks of `rows` cut down to your PRs and the PRs below them.
/// PRs stacked on top of yours by someone else are left out.
fn mine(rows: &[PullRequestRow]) -> Vec<PrStack> {
    let trees = build_stack_trees(rows);
    let mut wanted = HashSet::new();
    for row in rows.iter().filter(|row| row.by_viewer) {
        wanted.extend(stack_path(&trees, row.number).unwrap_or_else(|| vec![row.number]));
    }
    let kept: Vec<PullRequestRow> = rows
        .iter()
        .filter(|row| wanted.contains(&row.number))
        .cloned()
        .collect();
    stacks_by_activity(&kept)
}

/// The PRs matching a search, plus the open PRs they're stacked on (marked as not matching), so
/// a matching PR high up a stack still shows the stack below it.
fn with_stack_context(
    open: Vec<PullRequestSummary>,
    matching: Vec<PullRequestSummary>,
) -> Vec<(PullRequestSummary, bool)> {
    let matching_numbers: HashSet<u64> = matching.iter().map(|pr| pr.number).collect();
    let trees = build_stack_trees(&open);
    let mut wanted = matching_numbers.clone();
    for number in &matching_numbers {
        wanted.extend(stack_path(&trees, *number).unwrap_or_default());
    }

    let mut listed: Vec<(PullRequestSummary, bool)> = open
        .into_iter()
        .filter(|pr| wanted.contains(&pr.number))
        .map(|pr| {
            let matches = matching_numbers.contains(&pr.number);
            (pr, matches)
        })
        .collect();
    // Search results the open list doesn't have yet (opened in between) are kept as they are.
    let present: HashSet<u64> = listed.iter().map(|(pr, _)| pr.number).collect();
    listed.extend(
        matching
            .into_iter()
            .filter(|pr| pr.state == reviewer_github::PrState::Open)
            .filter(|pr| !present.contains(&pr.number))
            .map(|pr| (pr, true)),
    );
    listed
}

impl PullRequestRow {
    fn new(pr: PullRequestSummary, ci: Option<CiSummary>, matches_filter: bool) -> Self {
        PullRequestRow {
            node_id: pr.id,
            number: pr.number,
            title: pr.title,
            url: pr.url,
            author: pr.author.map(|author| PrAuthor {
                login: author.login,
                is_bot: author.is_bot,
                name: pr.author_name,
            }),
            author_avatar_url: pr.author_avatar_url,
            is_draft: pr.is_draft,
            base_ref_name: pr.base_ref_name,
            head_ref_name: pr.head_ref_name,
            head_ref_oid: pr.head_ref_oid,
            is_cross_repository: pr.is_cross_repository,
            head_repository_owner: pr.head_repository_owner,
            created_at: pr.created_at,
            updated_at: pr.updated_at,
            requested_reviewers: pr
                .review_requests
                .into_iter()
                .map(|request| match request {
                    RequestedReviewer::User { login } | RequestedReviewer::Bot { login } => login,
                    RequestedReviewer::Team { organization, slug } => {
                        format!("{organization}/{slug}")
                    }
                })
                .collect(),
            assignees: pr
                .assignees
                .into_iter()
                .map(|assignee| PrAssignee {
                    login: assignee.login,
                    name: assignee.name,
                    avatar_url: assignee.avatar_url,
                })
                .collect(),
            ci,
            review_status: Some(pr.review_status),
            review_required: pr.review_required,
            latest_reviews: pr
                .latest_reviews
                .into_iter()
                .filter(|review| {
                    matches!(
                        review.state,
                        ReviewState::Approved | ReviewState::ChangesRequested
                    )
                })
                .map(|review| PrVerdict {
                    approved: review.state == ReviewState::Approved,
                    login: review.login,
                    name: review.name,
                    avatar_url: review.avatar_url,
                })
                .collect(),
            size: Some(PrSize {
                additions: pr.additions,
                deletions: pr.deletions,
                changed_files: pr.changed_files,
            }),
            has_conflicts: match pr.mergeable {
                Mergeable::Mergeable => Some(false),
                Mergeable::Conflicting => Some(true),
                Mergeable::Unknown => None,
            },
            matches_filter,
            followed: false,
            by_viewer: false,
            review_requested: false,
        }
    }
}

impl StackMember for PullRequestRow {
    fn number(&self) -> u64 {
        self.number
    }
    fn base_ref_name(&self) -> &str {
        &self.base_ref_name
    }
    fn head_ref_name(&self) -> &str {
        &self.head_ref_name
    }
    fn is_cross_repository(&self) -> bool {
        self.is_cross_repository
    }
}

impl From<&CiRollup> for CiSummary {
    fn from(rollup: &CiRollup) -> Self {
        use reviewer_github::CiState as GitHubCiState;
        CiSummary {
            state: match rollup.state {
                GitHubCiState::Success => CiState::Success,
                GitHubCiState::Failure => CiState::Failure,
                GitHubCiState::Error => CiState::Error,
                GitHubCiState::Pending => CiState::Pending,
                GitHubCiState::Expected => CiState::Expected,
            },
            total: rollup.counts.total,
            succeeded: rollup.counts.succeeded,
            failed: rollup.counts.failed,
            pending: rollup.counts.pending,
            neutral: rollup.counts.neutral,
        }
    }
}

impl From<StackTree> for PrStack {
    fn from(tree: StackTree) -> Self {
        PrStack {
            base_ref_name: tree.base_ref_name,
            root: tree.root.into(),
        }
    }
}

impl From<StackNode> for PrStackNode {
    fn from(node: StackNode) -> Self {
        PrStackNode {
            number: node.number,
            children: node.children.into_iter().map(Into::into).collect(),
        }
    }
}
