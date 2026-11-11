/**
 * The UI's only door to the core service API.
 *
 * Every Tauri command has exactly one typed wrapper here; components never call `invoke`
 * directly. The types mirror the serde shapes in `crates/reviewer-core` (camelCase fields), so
 * keep them in sync when a command changes. A failed command rejects with a `CoreError` whose
 * `message` is written for the user.
 */
import { invoke } from "@tauri-apps/api/core";
import { ask, open } from "@tauri-apps/plugin-dialog";

// ─── Types (mirror reviewer-core) ───────────────────────────────────────────

export type RepositoryId = number;

export interface RepositoryFolder {
  path: string;
  /** Checked-out branch; null on a detached HEAD. */
  branch: string | null;
  /** The main clone, as opposed to a linked worktree. */
  isMain: boolean;
}

export interface Repository {
  id: RepositoryId;
  owner: string;
  name: string;
  /** `owner/repo`. */
  fullName: string;
  defaultBranch: string;
  remoteName: string;
  remoteUrl: string;
  commonGitDir: string;
  /** The main clone first, then its worktrees, read live from git on every load. */
  folders: RepositoryFolder[];
  /** Resolved on GitHub (R2); null until then. */
  githubNodeId: string | null;
  viewerPermission: string | null;
  /** Open PRs as of the most recently loaded PR list (any filter); null until one was loaded. */
  openPullRequestCount: number | null;
}

export type RegistrationOutcome = "added" | "alreadyRegistered";

export interface Registration {
  repository: Repository;
  outcome: RegistrationOutcome;
  /** Set when it was registered but GitHub couldn't be checked; details are filled in later. */
  githubWarning: string | null;
}

/** Whether the app can talk to GitHub through `gh` (R1), and as whom. */
export type GitHubStatus =
  | { state: "signedIn"; login: string }
  | { state: "ghMissing" | "notAuthenticated" | "offline" | "error"; message: string };

export type Access = "read" | "write";

export interface CatalogOperation {
  /** `R1`…`R11`, `W1`…`W8`. */
  id: string;
  access: Access;
  name: string;
  when: string;
  api: string;
  patPermission: string;
}

export interface ToolStatus {
  name: string;
  /** Absolute path, or null when the tool isn't installed. */
  path: string | null;
  /** How to fix it, when missing. */
  missingHint: string | null;
}

export interface Environment {
  git: ToolStatus;
  gh: ToolStatus;
  searchPath: string;
  databasePath: string;
}

// PR list (R3, R4, R11).

export type PrFilter = "reviewRequested" | "mine" | "involvesMe" | "allOpen";

export interface PrAuthor {
  login: string;
  isBot: boolean;
}

export type CiState = "success" | "failure" | "error" | "pending" | "expected";

export interface CiSummary {
  state: CiState;
  total: number;
  succeeded: number;
  failed: number;
  pending: number;
  neutral: number;
}

export interface PullRequestRow {
  number: number;
  title: string;
  url: string;
  /** Null for a deleted account. */
  author: PrAuthor | null;
  isDraft: boolean;
  baseRefName: string;
  headRefName: string;
  headRefOid: string;
  /** The head branch lives in a fork. */
  isCrossRepository: boolean;
  headRepositoryOwner: string | null;
  createdAt: string;
  updatedAt: string;
  /** Logins, and `org/team` for teams. */
  requestedReviewers: string[];
  /** Null when the head commit has no checks, or CI couldn't be loaded. */
  ci: CiSummary | null;
  /** False for a PR listed only because a matching PR is stacked on it. */
  matchesFilter: boolean;
  followed: boolean;
}

export interface PrStackNode {
  number: number;
  children: PrStackNode[];
}

export interface PrStack {
  /** The root's base branch. */
  baseRefName: string;
  root: PrStackNode;
}

export interface PullRequestList {
  repositoryId: RepositoryId;
  filter: PrFilter;
  /** When the list was loaded from GitHub; null if it never was. */
  loadedAt: string | null;
  /** Most recently updated first. */
  pullRequests: PullRequestRow[];
  /** The same PRs as stack trees, in display order. */
  stacks: PrStack[];
  /** Set by a refresh when part of the list (CI) couldn't be loaded. */
  warning: string | null;
}

// Followed PRs.

export type PrState = "open" | "closed" | "merged";

export interface PrLabel {
  name: string;
  /** Hex colour without `#`. */
  color: string;
}

/** One observed (head, base, merge-base) state of a followed PR. */
export interface RevisionInfo {
  number: number;
  headOid: string;
  baseOid: string;
  mergeBaseOid: string;
  baseRefName: string;
  fetchedAt: string;
}

export interface FollowedPr {
  repositoryId: RepositoryId;
  number: number;
  title: string;
  body: string;
  url: string;
  author: PrAuthor | null;
  state: PrState;
  isDraft: boolean;
  baseRefName: string;
  headRefName: string;
  isCrossRepository: boolean;
  /** `owner/name` of the head repository (the fork); null when the fork was deleted. */
  headRepository: string | null;
  headRepositoryUrl: string | null;
  labels: PrLabel[];
  createdAt: string;
  updatedAt: string;
  mergedAt: string | null;
  closedAt: string | null;
  followedAt: string;
  lastSyncedAt: string;
  /** The revision the review is pinned to. */
  pinnedRevision: RevisionInfo;
  latestRevision: number;
}

// ─── Errors ─────────────────────────────────────────────────────────────────

export class CoreError extends Error {
  /** Stable kind (`not_a_git_repository`, `no_github_remote`, …). */
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.name = "CoreError";
    this.code = code;
  }
}

function toCoreError(error: unknown): CoreError {
  if (error instanceof CoreError) return error;
  if (typeof error === "object" && error !== null && "message" in error) {
    const { code, message } = error as { code?: unknown; message?: unknown };
    if (typeof message === "string") {
      return new CoreError(typeof code === "string" ? code : "unknown", message);
    }
  }
  if (typeof error === "string") return new CoreError("unknown", error);
  return new CoreError("unknown", "Something went wrong.");
}

/** The user-facing message of anything thrown by this module. */
export function errorMessage(error: unknown): string {
  return toCoreError(error).message;
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    throw toCoreError(error);
  }
}

// ─── Commands ───────────────────────────────────────────────────────────────

export const core = {
  environment: () => call<Environment>("environment"),
  githubStatus: () => call<GitHubStatus>("github_status"),
  refreshRepositoryDetails: () => call<Repository[]>("refresh_repository_details"),
  operationCatalog: () => call<CatalogOperation[]>("operation_catalog"),
  listRepositories: () => call<Repository[]>("list_repositories"),
  registerRepository: (path: string) => call<Registration>("register_repository", { path }),
  removeRepository: (id: RepositoryId) => call<void>("remove_repository", { id }),
  /** The last loaded list, from this machine (works offline). */
  pullRequestList: (repositoryId: RepositoryId, filter: PrFilter) =>
    call<PullRequestList>("pull_request_list", { repositoryId, filter }),
  /** Loads the list from GitHub; rejects with code `offline` when GitHub can't be reached. */
  refreshPullRequestList: (repositoryId: RepositoryId, filter: PrFilter) =>
    call<PullRequestList>("refresh_pull_request_list", { repositoryId, filter }),
  followPullRequest: (repositoryId: RepositoryId, number: number) =>
    call<FollowedPr>("follow_pull_request", { repositoryId, number }),
  unfollowPullRequest: (repositoryId: RepositoryId, number: number) =>
    call<void>("unfollow_pull_request", { repositoryId, number }),
  listFollowedPullRequests: () => call<FollowedPr[]>("list_followed_pull_requests"),
  followedPullRequest: (repositoryId: RepositoryId, number: number) =>
    call<FollowedPr>("followed_pull_request", { repositoryId, number }),
};

// ─── Native dialogs ─────────────────────────────────────────────────────────

/** The macOS folder picker. Resolves to null when cancelled. */
export async function pickRepositoryFolder(): Promise<string | null> {
  try {
    const picked = await open({
      directory: true,
      multiple: false,
      title: "Add a repository",
    });
    return typeof picked === "string" ? picked : null;
  } catch (error) {
    throw toCoreError(error);
  }
}

export async function confirmRemoveRepository(repository: Repository): Promise<boolean> {
  return ask(
    `${repository.fullName} disappears from Reviewer's list and its followed PRs are unfollowed. Your clone, worktrees and branches stay exactly as they are, and you can add it again any time.`,
    {
      title: `Remove ${repository.fullName} from Reviewer?`,
      kind: "warning",
      okLabel: "Remove from list",
      cancelLabel: "Cancel",
    },
  );
}

export async function confirmUnfollowPullRequest(pr: FollowedPr): Promise<boolean> {
  return ask(
    `Reviewer deletes the commits it fetched for #${pr.number} and everything it stored about it. Your branches and worktrees aren't touched, and you can follow it again any time.`,
    {
      title: `Unfollow #${pr.number}?`,
      kind: "warning",
      okLabel: "Unfollow",
      cancelLabel: "Cancel",
    },
  );
}
