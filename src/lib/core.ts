/**
 * The UI's only door to the core service API.
 *
 * Every Tauri command has exactly one typed wrapper here; components never call `invoke`
 * directly. The types mirror the serde shapes in `crates/reviewer-core` (camelCase fields), so
 * keep them in sync when a command changes. A failed command rejects with a `CoreError` whose
 * `message` is written for the user.
 */
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";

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

/** Where "Open" sends a repository's folder. */
export type OpenTarget = "finder" | "terminal" | "editor";

export interface TerminalApp {
  /** `terminal`, `iterm`, `ghostty`, `warp`, `wezterm`, `kitty`, `alacritty`. */
  id: string;
  name: string;
  lastUsed: string | null;
}

export interface Terminals {
  installed: TerminalApp[];
  /** What "Automatic" resolves to: a third-party terminal if one is installed, else Terminal. */
  automatic: string;
}

/** A code editor: `cursor`, `vscode`, `zed`, `pycharm`, `webstorm`, `intellij` (and CE ids). */
export type EditorApp = TerminalApp;

export interface Editors {
  installed: EditorApp[];
  /** The most recently used installed editor; null when none is installed. */
  automatic: string | null;
}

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
  /** Their profile name, when they have one. */
  name?: string | null;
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

/** Someone assigned to a PR. */
export interface PrAssignee {
  login: string;
  /** Their profile name, when they have one. */
  name?: string | null;
  /** Their avatar on GitHub; see `core.downloadAvatars`. */
  avatarUrl: string | null;
}

/** A reviewer's latest approval or change request on a PR. */
export interface PrVerdict {
  login: string;
  name: string | null;
  avatarUrl: string | null;
  /** Approved; else changes requested. */
  approved: boolean;
}

export interface PrSize {
  additions: number;
  deletions: number;
  changedFiles: number;
}

export interface PullRequestRow {
  number: number;
  title: string;
  url: string;
  /** Null for a deleted account. */
  author: PrAuthor | null;
  authorAvatarUrl: string | null;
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
  /** Up to 10, in GitHub's order. */
  assignees: PrAssignee[];
  /** Null when the head commit has no checks, or CI couldn't be loaded. */
  ci: CiSummary | null;
  /** Where it stands with its reviewers; null in a list cached before it was loaded. */
  reviewStatus: ReviewStatus | null;
  /** GitHub still requires a review before it can be merged (another approval, a code owner's,
   * or one after the latest push), approved or not. */
  reviewRequired?: boolean;
  /** Each reviewer's latest approval or change request. */
  latestReviews: PrVerdict[];
  /** Null in a list cached before it was loaded. */
  size: PrSize | null;
  /** Null while GitHub hasn't worked it out (after a push), or in an older cached list. */
  hasConflicts: boolean | null;
  /** False for a PR listed only because a matching PR is stacked on it. */
  matchesFilter: boolean;
  followed: boolean;
  /** You opened it (its author is `PullRequestList.viewerLogin`). */
  byViewer: boolean;
  /** Your review is requested by name (requests to your teams aren't known). */
  reviewRequested: boolean;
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
  /** Your GitHub login as last seen; null until GitHub was reached once. */
  viewerLogin: string | null;
  /** Your PRs (`byViewer`) as stack trees, with the PRs they're stacked on. */
  mine: PrStack[];
  /** Set by a refresh when part of the list (CI) couldn't be loaded. */
  warning: string | null;
  /**
   * Followed PRs a refresh saw at a newer head (or another base branch) than Reviewer recorded.
   * The app syncs them right away; the sync's events then reload the followed PRs.
   */
  followedMoved: number[];
}

// Avatars (cached on this machine, served as data URLs).

/** Where a login's avatar can be downloaded from. */
export interface AvatarSource {
  login: string;
  url: string | null;
}

/** Settings → System → Storage (`core.diskUsage`). */
export interface DiskUsage {
  dataDir: string;
  /** The database with its write-ahead log. */
  databaseBytes: number;
  /** Free space inside the database that compacting gives back. */
  databaseReclaimableBytes: number;
  /** Everything else in the data folder (downloaded avatars and attachments). */
  cacheBytes: number;
  repositories: RepositoryDiskUsage[];
}

export interface RepositoryDiskUsage {
  repositoryId: RepositoryId;
  fullName: string;
  followed: number;
  /** Refs under `refs/reviewer/` in the clone. */
  refs: number;
  /** Disk size of the objects only those refs reach. */
  bytes: number;
  /** The clone couldn't be read. */
  error: string | null;
}

export interface Avatar {
  login: string;
  /** `data:image/png;base64,…`. */
  dataUrl: string;
}

// Attachments (images and videos in comments, downloaded by the sync, R13).

export type AttachmentKind = "image" | "video";

/** `tooLarge`: never downloaded (images over 10 MB, videos over 50 MB); `failed`: tried again a
 * day later. */
export type AttachmentStatus = "stored" | "tooLarge" | "failed";

/**
 * An image or video put into a comment box (story 194): kept on this Mac, linked as
 * `https://attachments.reviewer.invalid/<key>` until publishing (or Send now) uploads it (W11).
 */
export interface AttachedFile {
  /** Its key in the attachment cache. */
  key: string;
  kind: AttachmentKind;
  /** `![name](link)` for an image; the link on its own for a video. */
  markdown: string;
}

/** What this Mac has of one attachment, by key (the asset's uuid, lower-cased). */
export interface CachedAttachment {
  key: string;
  status: AttachmentStatus;
  /** Null when GitHub never gave a link for it. */
  kind: AttachmentKind | null;
  /** Stored: `image/png`, `video/mp4`, … */
  contentType: string | null;
  /** Stored: the file, as an absolute path; show it with `localFileUrl`. */
  path: string | null;
  /** Stored: the file's size. Too large: its size, when the host said. */
  bytes: number | null;
  /** When it was downloaded or last tried (RFC 3339 UTC). */
  fetchedAt: string;
}

// Conversation (the panel over a followed PR).

export type ConversationItemKind = "description" | "review" | "comment";

/** GitHub's reactions. */
export type ReactionContent =
  | "THUMBS_UP"
  | "THUMBS_DOWN"
  | "LAUGH"
  | "HOORAY"
  | "CONFUSED"
  | "HEART"
  | "ROCKET"
  | "EYES";

/** One kind of reaction on a comment: how many left it, and whether you did. */
export interface Reaction {
  content: ReactionContent;
  count: number;
  viewerReacted: boolean;
  /** Your part of it waits in the outbox (added, or taken back): not on GitHub yet. */
  pending: boolean;
}

export interface ConversationItem {
  kind: ConversationItemKind;
  id: string;
  /** Null for a deleted account. */
  author: string | null;
  isBot: boolean;
  /** Reviews only. */
  state: "COMMENTED" | "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED" | null;
  /** GitHub-flavoured markdown, with the HTML bots embed. */
  body: string;
  /** Created (description, comments) or submitted (reviews) time. */
  at: string;
  url: string;
  /** Reactions people left (none on the description). */
  reactions: Reaction[];
}

export interface Conversation {
  /** Oldest first; the description comes first. */
  items: ConversationItem[];
  /** When the conversation was last fetched from GitHub; null if never. */
  fetchedAt: string | null;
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
  /** The newest recorded revision (the pinned one until a newer revision is fetched). */
  latest: RevisionInfo;
  /** A newer revision than the pinned one was fetched (the "new revision" badge). */
  hasNewRevision: boolean;
  /** When Reviewer deleted the PR's refs, 14 days after it was merged or closed; data is kept. */
  refsDeletedAt: string | null;
  /** Review thread comments that arrived since you last opened the PR, not counting yours. */
  newReplies: number;
  /** Unpublished drafts on the PR. */
  drafts: number;
  /** Drafts waiting for triage after a revision move ("Resume triage (N)"). */
  draftsNeedingTriage: number;
  /** Merged or closed with unpublished drafts: warn in the list and the PR header. */
  unpublishedDraftsWarning: boolean;
  /** Where it stands with its reviewers; null until a sync reads it. */
  reviewStatus: ReviewStatus | null;
}

/** A PR's review status: GitHub's review decision, else each reviewer's latest approval or
 * change request. */
export type ReviewStatus = "waiting" | "changesRequested" | "approved";

// Sync (ticket 10).

/** `online`: GitHub answered; `idle`: nothing to poll, so GitHub wasn't asked. */
export type SyncStatus = "online" | "offline" | "failed" | "idle";

export interface FollowedPrId {
  repositoryId: RepositoryId;
  number: number;
}

export interface SyncedPr extends FollowedPrId {
  state: PrState;
  /** The revision this sync recorded, when the head or base moved. */
  newRevision: number | null;
}

export interface SyncProblem extends FollowedPrId {
  message: string;
}

/** What Reviewer recorded while you reviewed a PR (reviewer-core `review_data`). */
export interface ReviewData {
  /** Blocks marked viewed in the PR (other PRs sharing them count them as viewed too). */
  viewed: number;
  /** Blocks of a followed PR's pinned revision that show as viewed only through another PR
   * ("viewed in #4"): clearing marks them unviewed here, and that PR keeps them. */
  inherited: number;
  /** Blocks that reopened when the review moved to another revision. */
  reopened: number;
  drafts: number;
  /** Queued replies, resolve actions and comments. */
  outbox: number;
}

export interface SyncReport {
  status: SyncStatus;
  /** Why GitHub couldn't be asked (offline / failed), for the user. */
  message: string | null;
  ranAt: string;
  /** The most recent time any followed PR was synced; kept while offline. */
  lastSyncedAt: string | null;
  checked: number;
  updated: SyncedPr[];
  /** PRs that couldn't be synced this time; retried on the next sync. */
  problems: SyncProblem[];
  /**
   * PRs unfollowed because they were merged or closed over a day ago, with no unpublished drafts
   * or outbox items holding them.
   */
  unfollowed: FollowedPrId[];
  refsDeleted: FollowedPrId[];
}

/** The background sync, as the `sync-progress` event and `syncProgress()` report it. */
export interface SyncProgress {
  syncing: boolean;
  /** The last finished sync; null until the first one finishes. */
  last: SyncReport | null;
  /** The last sync couldn't run at all (not being offline: that's in `last`). */
  error: { code: string; message: string } | null;
}

/** The "new revision" banner of a followed PR. */
export interface NewerRevision {
  pinned: number;
  latest: number;
  changedFiles: number;
  /** Blocks of the newest revision the pinned one doesn't have (new or changed). */
  changedBlocks: number;
  /** Blocks of the pinned revision the newest one no longer has. */
  removedBlocks: number;
}

// ─── Diff viewer (mirror reviewer-core `diff`) ──────────────────────────────

/** The commits a diff compares: GitHub's three-dot diff runs from `mergeBase` to `head`. */
export interface DiffCommits {
  head: string;
  base: string;
  mergeBase: string;
}

export type DiffFileStatus =
  | "added"
  | "deleted"
  | "modified"
  | "renamed"
  | "copied"
  | "typeChanged";

export type DiffLineKind = "context" | "removed" | "added";

export interface DiffLine {
  kind: DiffLineKind;
  /** Old (merge-base) side; null for added lines. */
  oldLine: number | null;
  /** New (head) side; null for removed lines. */
  newLine: number | null;
  text: string;
  /** The file ends after this line without a newline. */
  noNewline: boolean;
  /** Index of the file's change block this removed or added line belongs to. */
  block: number | null;
}

/** A display hunk: a context-padded grouping of change blocks. */
export interface DiffHunk {
  oldStart: number;
  oldLines: number;
  newStart: number;
  newLines: number;
  /** `@@ -a,b +c,d @@`. */
  header: string;
  /** Function context after the header (cosmetic). */
  section: string;
  lines: DiffLine[];
  /** Indexes of the file's change blocks shown in this hunk. */
  blocks: number[];
}

/** Unchanged lines around hunks, collapsed by default. */
export interface DiffGap {
  oldStart: number;
  newStart: number;
  lines: number;
}

/** A change block's identity: what applied state is keyed on. */
export interface BlockId {
  /** The file's path (new path; old path for a deletion). */
  path: string;
  /** Hex SHA-256 of the normalized block. */
  hash: string;
  /** Index among identical blocks (same path and hash) of the file. */
  occurrence: number;
}

export type DiffBlockKind = "text" | "binary" | "pureRename" | "metadata" | "noise";

/** One change block: the unit of applied state. */
export interface DiffBlock {
  id: BlockId;
  kind: DiffBlockKind;
}

export interface DiffFile {
  /** New path, or the old one for a deletion. */
  path: string;
  oldPath: string | null;
  newPath: string | null;
  status: DiffFileStatus;
  oldMode: string | null;
  newMode: string | null;
  similarity: number | null;
  binary: boolean;
  pureRename: boolean;
  noise: boolean;
  additions: number;
  deletions: number;
  hunks: DiffHunk[];
  /** Hunks left out of the payload (noise files); `core.diffFile` loads them. */
  hunksOmitted: boolean;
  /** `hunks.length + 1` gaps (gap i precedes hunk i) when context can be expanded; else empty. */
  gaps: DiffGap[];
  newLineCount: number | null;
  /**
   * Change blocks in diff order (`DiffHunk.blocks` and `DiffLine.block` index into it). A file
   * shown as a single item (binary, pure rename, noise…) has exactly one.
   */
  blocks: DiffBlock[];
}

/**
 * How a diff is computed. `ignoreWhitespace` is "Hide whitespace" (`git diff -w`): hunks show only
 * real changes, while every file keeps the normal diff's change blocks; a shown line's `block`
 * is the normal block changing that line, or null when the two diffs aligned it differently.
 */
export interface DiffOptions {
  ignoreWhitespace: boolean;
}

export interface DiffView {
  commits: DiffCommits;
  /** The options the view was computed with; pass them on to `core.diffFile`. */
  options: DiffOptions;
  files: DiffFile[];
  additions: number;
  deletions: number;
}

/** One commit of a revision (a followed PR's Commits tab). */
export interface RevisionCommit {
  oid: string;
  /** More than one for a merge commit. */
  parents: string[];
  authorName: string;
  authorEmail: string;
  /** ISO 8601. */
  authoredAt: string;
  committedAt: string;
  /** The message's first line. */
  subject: string;
  /** The rest of the message; empty when there is none. */
  body: string;
}

export interface ContextRequest {
  /** The diff's head commit. */
  commit: string;
  /** The file's new path. */
  path: string;
  oldStart: number;
  newStart: number;
  count: number;
}

export interface FullFileRequest {
  commit: string;
  path: string;
  gaps: DiffGap[];
}

// ─── Symbol search (mirror reviewer-core `symbols`) ─────────────────────────
//
// `number` names where the code is read: a followed PR's pinned head, or `null` for the commit the
// main clone has checked out (a repository's view, no PR followed; story 201).

export type DefinitionKind =
  | "class"
  | "function"
  | "method"
  | "component"
  | "hook"
  | "variable"
  | "field"
  | "interface"
  | "type"
  | "enum"
  | "namespace";

export interface SymbolIndexStatus {
  /** The commit indexed. */
  head: string;
  files: number;
  symbols: number;
  /** Files read this time. */
  parsed: number;
}

export interface SymbolMatch {
  name: string;
  /** The dotted name within its file (`Shift.length`). */
  qualified: string;
  kind: DefinitionKind;
  path: string;
  /** 1-based, inclusive. */
  startLine: number;
  endLine: number;
  /** Indexes of `name`'s characters that matched. */
  matched: number[];
}

export interface SymbolSearch {
  symbols: SymbolMatch[];
  /** How many matched (more than `symbols` when cut). */
  total: number;
  index: SymbolIndexStatus;
}

export interface TextMatch {
  path: string;
  line: number;
  text: string;
}

export interface TextSearch {
  matches: TextMatch[];
  truncated: boolean;
  ignoreCase: boolean;
}

export interface FileMatch {
  path: string;
  /** Indexes of `path`'s characters that matched. */
  matched: number[];
  /** A noise file (the repository's noise rules); ranked after the others. */
  noise: boolean;
}

export interface FileSearch {
  files: FileMatch[];
  /** How many matched (more than `files` when cut). */
  total: number;
  /** Files at the commit. */
  searched: number;
  /** The commit searched. */
  head: string;
  /** The line the query ends with (`views.py:120`), 1-based. */
  line: number | null;
}

export interface SymbolFile {
  path: string;
  head: string;
  lines: string[];
  binary: boolean;
}

// ─── Review state (mirror reviewer-core `review_state`) ─────────────────────

/** A display hunk's or file's state, derived from its change blocks. */
export type AppliedState = "unapplied" | "partiallyApplied" | "applied";

/**
 * Where a block's applied state came from ("applied in #4 · a1b2c3d": revisions are named by
 * their short head commit, never by number).
 */
export interface AppliedSource {
  /** The PR it was applied in. */
  number: number;
  /** That PR's pinned revision then: its number (internal only) and head commit. */
  revision: number;
  headOid: string;
  appliedAt: string;
  /** The PR's title (current while followed, else as it was when applied); null if unknown. */
  title: string | null;
}

export interface AppliedBlock {
  id: BlockId;
  source: AppliedSource;
}

export interface FileProgress {
  path: string;
  state: AppliedState;
  /** Per display hunk; empty for a file shown as a single item. */
  hunks: AppliedState[];
  /** A file shown as a single item counts as one hunk. */
  appliedHunks: number;
  totalHunks: number;
  appliedBlocks: number;
  totalBlocks: number;
}

export interface ReviewProgress {
  files: FileProgress[];
  appliedFiles: number;
  totalFiles: number;
  appliedHunks: number;
  totalHunks: number;
  appliedBlocks: number;
  totalBlocks: number;
}

/** The applied state of one revision of a followed PR. Local only, never sent to GitHub. */
export interface ReviewState {
  repositoryId: RepositoryId;
  number: number;
  commits: DiffCommits;
  /** The revision's applied blocks, in diff order. */
  applied: AppliedBlock[];
  /** Blocks that changed since they were applied (after a revision move), in diff order. */
  reopened: ReopenedBlock[];
  progress: ReviewProgress;
}

// ─── Drafts (mirror reviewer-core `drafts`) ─────────────────────────────────

/** LEFT is the old file (merge-base), RIGHT the new one (head), as on GitHub. */
export type DiffSide = "LEFT" | "RIGHT";

/** What a new draft comments on: a whole file, or lines of one side (never both). */
export type DraftTarget =
  | { kind: "file" }
  | { kind: "lines"; side: DiffSide; start: number; end: number };

export interface NewDraft {
  /** The file's `DiffFile.path`. */
  path: string;
  target: DraftTarget;
  /** Markdown, as it will be published. */
  body: string;
}

/** A ```suggestion block in a line or range draft makes it a suggestion. */
export type DraftKind = "line" | "range" | "suggestion" | "file";

/** An unpublished comment, anchored to a revision of a followed PR. Local only. */
export interface Draft {
  id: number;
  repositoryId: RepositoryId;
  number: number;
  kind: DraftKind;
  body: string;
  /** The file's path in the diff. */
  path: string;
  /** Null for a file-level draft. */
  side: DiffSide | null;
  startLine: number | null;
  endLine: number | null;
  /** The lines are outside the diff: it will post as a file comment, with a quote and link. */
  outsideDiff: boolean;
  /** The commented lines as they read when the draft was written. */
  quote: string[];
  /** The revision it was written on: number (internal) and head commit (what the UI shows). */
  revision: number;
  headOid: string;
  /**
   * The review moved and re-anchoring couldn't carry it over: it still sits where it was written
   * and is never published until triaged (ticket 16).
   */
  needsTriage: boolean;
  /** Turned into a general PR comment in triage: no position; published in the summary. */
  general: boolean;
  /**
   * Imported from your pending review on github.com (ticket 19), which the next published review
   * replaces. Cleared once that pending review is gone from GitHub.
   */
  imported: boolean;
  createdAt: string;
  updatedAt: string;
}

/** One followed PR's drafts, for the drafts panel. */
export interface PullRequestDrafts {
  repositoryId: RepositoryId;
  /** `owner/repo`. */
  repository: string;
  number: number;
  title: string;
  state: PrState;
  pinnedHeadOid: string;
  /** File order, file-level drafts first, then by line. */
  drafts: Draft[];
}

// ─── Draft triage (mirror reviewer-core `drafts::triage`, ticket 16) ────────

/** What re-anchoring a PR's drafts did when the review moved. */
export interface DraftsReanchored {
  /** Moved to the new revision without asking. */
  carried: number;
  /** Found nearby: a suggested place waits for confirmation. */
  probable: number;
  /** No place found. */
  orphaned: number;
  /** Need triage now (probable, orphaned, and any re-anchoring couldn't reach). */
  needsTriage: number;
}

/** A few lines of one side of a file at one revision. */
export interface CodeExcerpt {
  path: string;
  side: DiffSide;
  /** Head commit of the revision the lines are from. */
  headOid: string;
  lines: { number: number; text: string; commented: boolean }[];
}

/** Where a probable draft would go on the pinned revision. */
export interface SuggestedPlace {
  path: string;
  /** Null for a file-level place. */
  side: DiffSide | null;
  startLine: number | null;
  endLine: number | null;
  /** It would post as a file comment. */
  outsideDiff: boolean;
  code: CodeExcerpt | null;
}

export type TriageOutcome =
  | { kind: "probable"; confidence: number; suggestion: SuggestedPlace }
  | { kind: "orphaned" };

/** One draft waiting for triage. */
export interface TriageDraft {
  /** Still where it was written (`headOid` names that revision). */
  draft: Draft;
  outcome: TriageOutcome;
  /** Why it wasn't carried over, for the reviewer. */
  reason: string;
  /** The commented lines and their surroundings, where the draft was written; null for a file. */
  oldCode: CodeExcerpt | null;
}

/** A followed PR's drafts that need triage. */
export interface DraftTriage {
  repositoryId: RepositoryId;
  number: number;
  /** The pinned revision drafts are re-anchored onto. */
  revision: number;
  headOid: string;
  /** The revision the last move left, when drafts were re-anchored by a move. */
  fromHeadOid: string | null;
  summary: { carried: number; probable: number; orphaned: number };
  /** In file and line order. */
  drafts: TriageDraft[];
}

/** How a draft is resolved in triage. */
export type TriageAction =
  /** Take the suggested place (probable drafts only). */
  | { action: "confirm" }
  /** Put it on lines (or the whole file) of the pinned revision. */
  | { action: "moveTo"; path: string; target: DraftTarget }
  /** Delete it. */
  | { action: "dismiss" }
  /** Keep it as a general PR comment, published in the summary (orphaned drafts only). */
  | { action: "convertToPrComment" };

// ─── Review threads (mirror reviewer-core `threads`) ────────────────────────

/** Why a placed thread is only probable (the "moved" hint). */
export type MovedReason =
  | "partiallyFound"
  | "linesEdited"
  | "whitespaceChanged"
  | "ambiguous"
  | "blockChanged"
  | "contextChanged";

/** Why a thread can't be shown inline (it's listed in the Outdated section). */
export type OutdatedReason =
  | "fileDeleted"
  | "fileNotFound"
  | "linesNotFound"
  | "textUnavailable"
  | "positionUnknown"
  | "fileNotInDiff";

/** How well a placed thread fits: its lines carried over exactly, or found nearby. */
export type ThreadFit =
  | { kind: "carried" }
  | { kind: "probable"; confidence: number; reason: MovedReason };

/** Where a thread shows on the pinned revision. */
export type ThreadPosition =
  | {
      kind: "placed";
      /** The file's `DiffFile.path`. */
      path: string;
      /** Null for a file-level thread. */
      side: DiffSide | null;
      startLine: number | null;
      endLine: number | null;
      fit: ThreadFit;
    }
  | { kind: "outdated"; reason: OutdatedReason };

/** Where a thread was written, as GitHub reports it. */
export interface ThreadOrigin {
  path: string;
  /** Null for a file-level thread. */
  side: DiffSide | null;
  startLine: number | null;
  endLine: number | null;
  /** The commit it was written on. */
  commit: string | null;
}

export interface ThreadComment {
  id: string;
  /** Null for a deleted account. */
  author: string | null;
  isBot: boolean;
  avatarUrl: string | null;
  /** GitHub-flavoured markdown, with the HTML bots embed. */
  body: string;
  createdAt: string;
  updatedAt: string;
  url: string;
  /** Hidden on GitHub. */
  isMinimized: boolean;
  /** Arrived after you last opened the PR, and not yours. */
  isNew: boolean;
  /** The review it was submitted with (Discussions groups a thread under its first comment's). */
  reviewId: string | null;
  /** Reactions people left. */
  reactions: Reaction[];
}

/** An existing GitHub review thread. */
export interface Thread {
  /** Node id (replies and resolves address it). */
  id: string;
  origin: ThreadOrigin;
  position: ThreadPosition;
  isResolved: boolean;
  resolvedBy: string | null;
  /** GitHub's flag: the commented lines changed since it was written. */
  isOutdated: boolean;
  viewerCanReply: boolean;
  viewerCanResolve: boolean;
  viewerCanUnresolve: boolean;
  /** Oldest first; never empty. */
  comments: ThreadComment[];
  /** The diff lines GitHub shows above the thread, ending at its line; empty for a file-level
   * thread. */
  diffHunk: string;
}

/** A followed PR's review threads, placed on its pinned revision. */
export interface PullRequestThreads {
  repositoryId: RepositoryId;
  number: number;
  /** The revision they're placed on (the pinned one). */
  revision: number;
  headOid: string;
  /** Shown inline: by path, then line (file-level first). */
  placed: Thread[];
  /** The Outdated section: by original path and line. */
  outdated: Thread[];
  /** When the threads were last fetched from GitHub; null if never. */
  fetchedAt: string | null;
}

// ─── Publishing (mirror reviewer-core `publisher` and `audit`) ──────────────

/** What a review says overall. */
export type ReviewEvent = "comment" | "approve" | "requestChanges";

export interface PublishRequest {
  /** The summary (markdown; may be empty). */
  body: string;
  event: ReviewEvent;
}

/** How a draft is sent: a line thread, a file-level thread, or inside the review summary. */
export type PreviewPlacement = "line" | "file" | "summary";

/** One draft exactly as it will be sent. */
export interface PreviewComment {
  draftId: number;
  kind: DraftKind;
  placement: PreviewPlacement;
  path: string;
  /** The draft's lines (null for a file-level draft); a line thread is sent on exactly these. */
  side: DiffSide | null;
  startLine: number | null;
  endLine: number | null;
  /** Outside the diff: posted as a file comment with a quote and a permalink. */
  outsideDiff: boolean;
  /** Turned into a general PR comment in triage: it goes into the summary. */
  general: boolean;
  /** The markdown sent, quote and permalink included. */
  body: string;
}

/** Where a PR is on GitHub after it moved away from the pinned revision. */
export interface MovedTo {
  headOid: string;
  baseOid: string;
  baseRefName: string;
  /** The head moved (otherwise the base did). */
  headMoved: boolean;
  /** `f00ba12`, or `f00ba12 · base 9f8e7d6` when only the base moved. */
  name: string;
  /** The recorded revision to move to; null until a sync fetches it. */
  revision: number | null;
}

/** Why a publish didn't happen (or didn't finish). `message` is for the user. */
export interface PublishFailure {
  /** `revision_moved`, `drafts_need_triage`, `own_pull_request`, `empty_review`,
   * `pending_review_changed`, `offline`, `publish_failed`, `rollback_failed`,
   * `publish_unconfirmed`, or a core error code. */
  code: string;
  message: string;
  movedTo: MovedTo | null;
  /** A pending review may be left on GitHub (invisible to others). */
  pendingReviewLeft: boolean;
}

/** Exactly what publishing would send now (from this machine; works offline). */
export interface PublishPreview {
  repositoryId: RepositoryId;
  number: number;
  event: ReviewEvent;
  /** The pinned head: where the review is started. */
  commitOid: string;
  /** The summary as sent: yours, then drafts that can only be general comments. */
  body: string;
  /** In send order: threads, then those in the summary. */
  comments: PreviewComment[];
  /** Your PR: Approve and Request changes aren't offered. */
  ownPullRequest: boolean;
  /** Why publishing would be refused, as far as this machine can tell. */
  blocked: PublishFailure | null;
  /** A review is started and submitted; false when only queued resolves, comments and reactions
   * go out. */
  startsReview: boolean;
  /** Queued replies, sent inside the review after its threads (W3). */
  replies: OutboxItem[];
  /** Queued resolve and unresolve actions, applied once the review is submitted (W7). */
  resolutions: PreviewResolution[];
  /** Queued top-level comments, posted once the review is submitted (W8). */
  topLevelComments: OutboxItem[];
  /** Queued reactions, sent once the review is submitted (W10). */
  reactions: OutboxItem[];
  /** Your pending review on github.com, adopted: publishing replaces it (W5 before W1). */
  adoptedReview: AdoptedReview | null;
}

// ─── Adopting a pending review (mirror reviewer-core `adopt`, ticket 19) ─────

/** Your pending review on github.com, adopted on a followed PR. */
export interface AdoptedReview {
  repositoryId: RepositoryId;
  number: number;
  /** Its node id on GitHub. */
  reviewId: string;
  /** The commit it was started at. */
  commitOid: string | null;
  /** Its summary as written on github.com (usually empty). */
  body: string;
  /** How many comments it holds on GitHub, as of the last check. */
  comments: number;
  /** Drafts imported from it that are still here. */
  drafts: number;
  /** Queued replies imported from it that are still here. */
  replies: number;
  adoptedAt: string;
  checkedAt: string;
}

/** What one check for your pending review on github.com did. */
export interface PendingReviewCheck {
  /** The adopted review after the check; null when GitHub has none of yours. */
  adopted: AdoptedReview | null;
  importedDrafts: number;
  importedReplies: number;
  /** Imported drafts waiting for triage (written on another revision). */
  needsTriage: number;
  /** The review adopted before is gone from GitHub: its drafts and replies are ordinary now. */
  released: boolean;
  /** It was submitted on github.com: copies of its comments not edited here were removed. */
  removed: number;
}

/** A queued resolve or unresolve as a publish applies it. */
export interface PreviewResolution {
  itemId: number;
  threadId: string;
  action: ThreadAction;
  /** Follows a queued reply ("Resolve thread" in the reply box). */
  followsReply: boolean;
  thread: OutboxThread | null;
}

export interface PublishedReview {
  repositoryId: RepositoryId;
  number: number;
  /** Null when only queued resolves and comments went out (no review). */
  reviewId: string | null;
  url: string | null;
  event: ReviewEvent;
  threads: number;
  draftsDeleted: number;
  /** Published drafts still here (edited while publishing). */
  draftsKept: number;
  /** Queued replies sent inside the review. */
  replies: number;
  /** Queued resolve actions applied and top-level comments posted after it. */
  resolutions: number;
  topLevelComments: number;
  reactions: number;
  /** Outbox items sent (and gone from the outbox). */
  outboxSent: number;
  /** What failed after the review was submitted; those items stay in the outbox. */
  partial: string | null;
}

export type PublishProgress =
  | { step: "checking" }
  | { step: "uploading" }
  | { step: "replacing" }
  | { step: "starting" }
  | { step: "posting"; index: number; total: number }
  | { step: "replying"; index: number; total: number }
  | { step: "submitting" }
  | { step: "resolving"; index: number; total: number }
  | { step: "commenting"; index: number; total: number }
  | { step: "reacting"; index: number; total: number }
  | { step: "rollingBack" };

export interface PublishProgressEvent {
  repositoryId: RepositoryId;
  number: number;
  progress: PublishProgress;
}

// ─── Outbox (mirror reviewer-core `outbox`) ─────────────────────────────────

/** What an outbox item sends: a reply (W3/W6), a resolve action (W7), a PR comment (W8), a
 * reaction (W10). */
export type OutboxKind = "reply" | "resolveAction" | "comment" | "reaction";

export type ThreadAction = "resolve" | "unresolve";

/** The thread an item is about, as last synced. */
export interface OutboxThread {
  origin: ThreadOrigin;
  isResolved: boolean;
  /** The first comment's author (null for a deleted account) and markdown. */
  author: string | null;
  body: string;
}

/** The comment or review a reaction is queued on, as last synced. */
export interface ReactionSubject {
  kind: "review" | "comment" | "threadComment";
  /** Null for a deleted account. */
  author: string | null;
  body: string;
  /** A thread comment's thread. */
  thread: OutboxThread | null;
}

/** A queued reply, resolve action, top-level comment or reaction. */
export interface OutboxItem {
  id: number;
  repositoryId: RepositoryId;
  number: number;
  kind: OutboxKind;
  /** Replies and resolve actions. */
  threadId: string | null;
  /** Replies and comments (markdown, as sent). */
  body: string | null;
  /** A resolve action's action, or the one following a reply. */
  action: ThreadAction | null;
  /** Null for comments and reactions, and for a thread the last sync didn't find. */
  thread: OutboxThread | null;
  /** A reaction's comment or review, its emoji, and whether it adds yours (false: takes it
   * back). */
  subjectId: string | null;
  reaction: ReactionContent | null;
  reacted: boolean | null;
  /** What a reaction is on; null otherwise, and for a comment the last sync didn't find. */
  subject: ReactionSubject | null;
  createdAt: string;
  updatedAt: string;
}

/** One followed PR's queued items, oldest first. */
export interface PullRequestOutbox {
  repositoryId: RepositoryId;
  /** `owner/repo`. */
  repository: string;
  number: number;
  title: string;
  state: PrState;
  items: OutboxItem[];
}

/** An item to queue or send now. */
export type NewOutboxItem =
  | { kind: "reply"; threadId: string; body: string; action: ThreadAction | null }
  | { kind: "resolveAction"; threadId: string; action: ThreadAction }
  | { kind: "comment"; body: string }
  | { kind: "reaction"; subjectId: string; content: ReactionContent; reacted: boolean };

/** A change to a queued item: a reply takes both (null action drops it). */
export interface OutboxEdit {
  body: string | null;
  action: ThreadAction | null;
}

/** What "Send now" did. */
export interface SentNow {
  repositoryId: RepositoryId;
  number: number;
  /** The reply or comment on GitHub. */
  url: string | null;
  /** The thread's state after a resolve action. */
  resolved: boolean | null;
  /** The comment's reactions after a reaction went out. */
  reactions: Reaction[] | null;
  /** The reply went out but its resolve failed (it stays queued). */
  partial: string | null;
  queued: OutboxItem | null;
}

/** One write the app attempted on GitHub (Settings › GitHub access). */
export interface AuditEntry {
  id: number;
  at: string;
  /** `W1`…`W8`. */
  operation: string;
  repository: string | null;
  number: number | null;
  /** What was sent, in short. */
  summary: string;
  succeeded: boolean;
  /** The node id GitHub created or changed, or why it failed. */
  result: string;
}

// ─── Repository settings ────────────────────────────────────────────────────

/** A repository's noise settings. Both lists are empty until you change them. */
export interface NoiseSettings {
  /** Extra globs that make a file noise, on top of the defaults. */
  patterns: string[];
  /** Globs that force a file not to be noise. */
  optOuts: string[];
  /** The built-in patterns (read-only; ignored when saving). */
  defaultPatterns: string[];
}

export type NoiseSource =
  | { kind: "generated" }
  | { kind: "diffDisabled" }
  | { kind: "defaultPattern"; pattern: string }
  | { kind: "yourPattern"; pattern: string }
  | { kind: "migration" }
  | { kind: "optedOut"; pattern: string };

export interface NoiseFile {
  path: string;
  /** Why the file is noise; null when it is reviewed normally. */
  noise: NoiseSource | null;
  /** Why a file that would be noise isn't: a migration, or one of your opt-outs. */
  neverNoise: NoiseSource | null;
}

/** Someone who can be assigned to a repository's PRs. */
export interface Assignable {
  login: string;
  name: string | null;
  avatarUrl: string | null;
  /** It's you (listed first). */
  isViewer: boolean;
}

/** What assigning or unassigning did. */
export interface AssigneeChange {
  assignees: PrAssignee[];
  /** The PR, when assigning yourself just followed it. */
  followed: FollowedPr | null;
}

/** A repository's extra test-file globs, on top of the built-in ones. */
export interface TestSettings {
  globs: string[];
  /** The built-in globs, for display. */
  defaultGlobs: string[];
}

/** How a line of a reopened block relates the version you viewed to the version now. */
export type SinceChange = "unchanged" | "removed" | "added";

/** A line of code of a reopened block: as you viewed it (removed), as it is now (added), or both. */
export interface SinceLine {
  change: SinceChange;
  text: string;
  /** Its number in the file now; null for a line only in the version you viewed. */
  newLine: number | null;
}

/**
 * A block that reopened when the review moved revisions: it reworks a block applied before and
 * stays unapplied until applied again.
 */
export interface ReopenedBlock {
  id: BlockId;
  /** The normalized text that was applied (removed then added lines). */
  previous: string;
  /** The block's normalized text now. */
  current: string;
  /** What changed since it was applied, as code (story 210; `components/diff/since.ts`). */
  since: SinceLine[];
  /** Where `previous` had been applied. */
  source: AppliedSource;
}

/** Which applied records count in a repository's PRs (a per-repository setting). */
export type MatchScope = "repository" | "samePr";

/** What moving a review to another revision did. */
export interface MoveReport {
  from: RevisionInfo;
  to: RevisionInfo;
  /** Blocks of `to` that are applied. */
  carried: number;
  /** Blocks of `to` that reworked an applied block and need another look. */
  reopened: number;
  /** Blocks of `to` that `from` didn't have and nothing applied. */
  new: number;
  total: number;
  /** What re-anchoring the PR's drafts onto `to` did. */
  drafts: DraftsReanchored;
  /** The PR as it is now, pinned to `to`. */
  pullRequest: FollowedPr;
}

// ─── Guided view (structure) ─────────────────────────────────────────
// `Structure` and everything in it are `reviewer-structure`'s serde shapes, passed through the
// core as is: their fields and values are snake_case.

/** Which way the Guided view reads each thread: foundations first, or its entry point first. */
export type ReadingDirection = "dependencies_first" | "entry_points_first";

export type NodeKind = "function" | "method" | "class" | "component" | "hook" | "module" | "file";

export interface LineSpan {
  /** `old` for deleted symbols. */
  side: "old" | "new";
  start: number;
  end: number;
}

/** A section of the flow in reading order ("also in Thread 3"). */
export interface SectionRef {
  /** 1-based position in reading order. */
  number: number;
  name: string;
}

export interface Hop {
  path: string;
  symbol: string;
}

/** What a dependency is: a reference, a member and its class, or an override/implementation. */
export type LinkKind = "reference" | "member" | "inherits";

export interface NodeLink {
  node: string;
  /** Unchanged symbols the dependency passes through (at most 2). */
  via: Hop[];
  kind: LinkKind;
  /** It existed on the base revision and points at deleted code. */
  removed: boolean;
}

/** A changed or deleted symbol, a file's module-level code, or a whole file. */
export interface StructureNode {
  /** `<path>#<kind>:<symbol>`, `<path>#module` or `<path>#file`. */
  id: string;
  kind: NodeKind;
  symbol: string | null;
  path: string;
  span: LineSpan | null;
  /** Keys into `PrStructure.blocks`. */
  blocks: string[];
  depends_on: NodeLink[];
  used_by: NodeLink[];
  cycle: number | null;
  /** In a test file. */
  test: boolean;
  also_in: SectionRef[];
}

export interface StructureFile {
  path: string;
  nodes: StructureNode[];
  /** Other sections holding nodes of this file. */
  also_in: SectionRef[];
}

export interface StructureModule {
  name: string;
  files: StructureFile[];
}

/** What a section of the Guided flow holds; sections come in this order. */
export type SectionKind =
  | "intro"
  | "concepts"
  | "thread"
  | "adoption"
  | "removal"
  | "composition"
  | "resources"
  | "file_level"
  | "tests"
  | "noise";

export interface StructureSection {
  /** 1-based position in reading order. */
  number: number;
  /** Stable for the input: `thread:<entry node id>`, `adoption:<path>#<symbol>`, … */
  id: string;
  kind: SectionKind;
  /** The thread's entry point, the adopted target, the removed symbol, or the kind's name. */
  name: string;
  modules: StructureModule[];
}

/** Sections → modules → files → nodes, in reading order (only sections holding nodes). */
export interface Structure {
  direction: ReadingDirection;
  sections: StructureSection[];
}

/** Where a node's change block is in the revision's diff. */
export interface StructureBlock {
  id: BlockId;
  /** Index into `DiffView.files`. */
  file: number;
  /** Index into the file's `blocks`. */
  block: number;
  /** The normal diff's display hunk; null for whole-file blocks. */
  hunk: number | null;
}

export interface PrStructure {
  /** The revision it was built for. */
  commits: DiffCommits;
  structure: Structure;
  /** Every node block id → where it is in the diff. */
  blocks: Record<string, StructureBlock>;
}

// ─── Editor launcher (mirror reviewer-core `editor`) ────────────────────────

/** `yours`: your clone or worktree at exactly the pinned head; `managed`: Reviewer's own. */
export type WorktreeKind = "yours" | "managed";

export interface EditorLocation {
  kind: WorktreeKind;
  /** The worktree's folder, opened as the editor's workspace. */
  folder: string;
  /** The file's absolute path inside `folder`. */
  file: string;
  /** 1-based; null opens the file at its top. */
  line: number | null;
  /** The pinned head `folder` is at. */
  headOid: string;
}

export interface OpenedInEditor {
  /** The editor's name. */
  editor: string;
  location: EditorLocation;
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

/** A refused or failed publish, with the details the review dialog acts on. */
export class PublishError extends CoreError {
  readonly failure: PublishFailure;

  constructor(failure: PublishFailure) {
    super(failure.code, failure.message);
    this.name = "PublishError";
    this.failure = failure;
  }
}

function toPublishError(error: unknown): PublishError {
  if (typeof error === "object" && error !== null && "message" in error) {
    const raw = error as Partial<PublishFailure>;
    if (typeof raw.message === "string") {
      return new PublishError({
        code: typeof raw.code === "string" ? raw.code : "unknown",
        message: raw.message,
        movedTo: raw.movedTo ?? null,
        pendingReviewLeft: raw.pendingReviewLeft === true,
      });
    }
  }
  const { code, message } = toCoreError(error);
  return new PublishError({ code, message, movedTo: null, pendingReviewLeft: false });
}

async function publishReview(
  repositoryId: RepositoryId,
  number: number,
  request: PublishRequest,
): Promise<PublishedReview> {
  try {
    return await invoke<PublishedReview>("publish_review", { repositoryId, number, request });
  } catch (error) {
    throw toPublishError(error);
  }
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
  /** The access mode (`gh` or token), read-only state and the token's last four characters. */
  githubAccessStatus: () => call<GitHubAccessStatus>("github_access_status"),
  /** Switches the core's GitHub client; token mode needs a saved token. */
  setGithubAccessMode: (mode: GitHubAccessMode) =>
    call<GitHubAccessStatus>("set_github_access_mode", { mode }),
  /** Saves the token in the Keychain (never anywhere else) and clears read-only mode. */
  saveGithubToken: (token: string) => call<GitHubAccessStatus>("save_github_token", { token }),
  deleteGithubToken: () => call<GitHubAccessStatus>("delete_github_token"),
  setGithubReadOnly: (readOnly: boolean) =>
    call<GitHubAccessStatus>("set_github_read_only", { readOnly }),
  /** Runs every read operation (R1-R13) against one PR. Never writes. */
  testGithubConnection: (repositoryId: RepositoryId, number: number) =>
    call<ConnectionTest>("test_github_connection", { repositoryId, number }),
  refreshRepositoryDetails: () => call<Repository[]>("refresh_repository_details"),
  operationCatalog: () => call<CatalogOperation[]>("operation_catalog"),
  listRepositories: () => call<Repository[]>("list_repositories"),
  registerRepository: (path: string) => call<Registration>("register_repository", { path }),
  removeRepository: (id: RepositoryId) => call<void>("remove_repository", { id }),
  /** Opens the main clone, or `folder` when given (one of the repository's worktrees). */
  openRepository: (
    id: RepositoryId,
    target: OpenTarget,
    choice?: string | null,
    folder?: string | null,
  ) => call<void>("open_repository", { id, target, choice: choice ?? null, folder: folder ?? null }),
  listTerminals: () => call<Terminals>("list_terminals"),
  listEditors: () => call<Editors>("list_editors"),
  /** The last loaded list, from this machine (works offline). */
  pullRequestList: (repositoryId: RepositoryId, filter: PrFilter) =>
    call<PullRequestList>("pull_request_list", { repositoryId, filter }),
  /** Loads the list from GitHub; rejects with code `offline` when GitHub can't be reached. */
  refreshPullRequestList: (repositoryId: RepositoryId, filter: PrFilter) =>
    call<PullRequestList>("refresh_pull_request_list", { repositoryId, filter }),
  /** Cached avatars of these logins, however old (works offline); logins without one are left out. */
  cachedAvatars: (logins: string[]) => call<Avatar[]>("cached_avatars", { logins }),
  /** Downloads missing or day-old avatars, then returns every cached one of them. */
  downloadAvatars: (sources: AvatarSource[]) => call<Avatar[]>("download_avatars", { sources }),
  /** What Reviewer keeps on this Mac: the data folder and its share of each clone. */
  diskUsage: () => call<DiskUsage>("disk_usage"),
  /** Rewrites the database without its free space; then measures again. */
  compactDatabase: () => call<DiskUsage>("compact_database"),
  /**
   * Keeps an image or video put into a comment box on PR `number` on this Mac, until the comment
   * is published (works offline). The file's bytes go as the request's raw body (a video would be
   * too big as JSON), its name and the PR as headers.
   */
  attachFile: async (repositoryId: RepositoryId, number: number, name: string, file: Blob) => {
    const bytes = new Uint8Array(await file.arrayBuffer());
    try {
      return await invoke<AttachedFile>("attach_file", bytes, {
        headers: {
          "x-repository-id": String(repositoryId),
          "x-pr-number": String(number),
          "x-file-name": encodeURIComponent(name),
        },
      });
    } catch (error) {
      throw toCoreError(error);
    }
  },
  /** What this Mac has of these attachments (works offline); keys never seen are left out. */
  cachedAttachments: (keys: string[]) =>
    call<CachedAttachment[]>("cached_attachments", { keys }),
  followPullRequest: (repositoryId: RepositoryId, number: number) =>
    call<FollowedPr>("follow_pull_request", { repositoryId, number }),
  unfollowPullRequest: (repositoryId: RepositoryId, number: number) =>
    call<void>("unfollow_pull_request", { repositoryId, number }),
  /** What Reviewer recorded while you reviewed a PR (followed or not). */
  reviewData: (repositoryId: RepositoryId, number: number) =>
    call<ReviewData>("review_data", { repositoryId, number }),
  /** Deletes it (never the PR, nor what came from GitHub); returns what it was. */
  clearReviewData: (repositoryId: RepositoryId, number: number) =>
    call<ReviewData>("clear_review_data", { repositoryId, number }),
  listFollowedPullRequests: () => call<FollowedPr[]>("list_followed_pull_requests"),
  followedPullRequest: (repositoryId: RepositoryId, number: number) =>
    call<FollowedPr>("followed_pull_request", { repositoryId, number }),
  /** The cached conversation of a followed PR (works offline). */
  conversation: (repositoryId: RepositoryId, number: number) =>
    call<Conversation>("conversation", { repositoryId, number }),
  /** Opens a web link in the default browser. */
  openUrl: (url: string) => call<void>("open_url", { url }),
  /** Three-dot diff of `headRef` against `baseRef`, both resolved locally (`git rev-parse`). */
  diffBetween: (
    repository: RepositoryId,
    baseRef: string,
    headRef: string,
    options?: DiffOptions,
  ) => call<DiffView>("diff_between", { repository, baseRef, headRef, options: options ?? null }),
  /** Three-dot diff of a revision (a followed PR's pinned revision). */
  diffRevision: (repository: RepositoryId, commits: DiffCommits, options?: DiffOptions) =>
    call<DiffView>("diff_revision", { repository, commits, options: options ?? null }),
  /** One file of a revision's diff with all its hunks (noise files included). */
  diffFile: (
    repository: RepositoryId,
    commits: DiffCommits,
    path: string,
    options?: DiffOptions,
  ) => call<DiffFile>("diff_file", { repository, commits, path, options: options ?? null }),
  /** The commits of a revision (`git log mergeBase..head`), oldest first. Works offline. */
  revisionCommits: (repository: RepositoryId, commits: DiffCommits) =>
    call<RevisionCommit[]>("revision_commits", { repository, commits }),
  /** Unchanged lines around hunks, read from the object store. */
  diffContext: (repository: RepositoryId, request: ContextRequest) =>
    call<DiffLine[]>("diff_context", { repository, request }),
  /** The lines of every gap of a file, one entry per requested gap. */
  diffFullFile: (repository: RepositoryId, request: FullFileRequest) =>
    call<DiffLine[][]>("diff_full_file", { repository, request }),
  /** Wakes the background sync and returns at once; results arrive via `onSyncProgress`. */
  syncNow: () => call<SyncProgress>("sync_now"),
  /**
   * Queues a reaction to a comment or review of a PR in the outbox (sent with the next review or
   * Send now: W10), or taking yours back; toggling back a queued one drops it. Works offline.
   * Returns the comment's reactions as they show now (queued ones marked pending).
   */
  queueReaction: (
    repositoryId: RepositoryId,
    number: number,
    subjectId: string,
    content: ReactionContent,
    reacted: boolean,
  ) =>
    call<Reaction[]>("queue_reaction", { repositoryId, number, subjectId, content, reacted }),
  /** Brings one followed PR up to date now (after publishing a review). */
  syncFollowedPullRequest: (repositoryId: RepositoryId, number: number) =>
    call<SyncReport>("sync_followed_pull_request", { repositoryId, number }),
  syncProgress: () => call<SyncProgress>("sync_progress"),
  /** Null when the PR is on its newest revision. Works offline. */
  newerRevision: (repositoryId: RepositoryId, number: number) =>
    call<NewerRevision | null>("newer_revision", { repositoryId, number }),
  /** Applied blocks and progress of a followed PR's pinned revision. */
  reviewState: (repositoryId: RepositoryId, number: number) =>
    call<ReviewState>("review_state", { repositoryId, number }),
  /** Progress of a followed PR's pinned revision, per file and in total. */
  reviewProgress: (repositoryId: RepositoryId, number: number) =>
    call<ReviewProgress>("review_progress", { repositoryId, number }),
  /** Applies change blocks of the pinned revision (a hunk's, or a file's). */
  applyBlocks: (repositoryId: RepositoryId, number: number, blocks: BlockId[]) =>
    call<ReviewState>("apply_blocks", { repositoryId, number, blocks }),
  /** Un-applies change blocks, in this PR only. */
  unapplyBlocks: (repositoryId: RepositoryId, number: number, blocks: BlockId[]) =>
    call<ReviewState>("unapply_blocks", { repositoryId, number, blocks }),
  /** Writes a draft on a followed PR's pinned revision (works offline). */
  createDraft: (repositoryId: RepositoryId, number: number, draft: NewDraft) =>
    call<Draft>("create_draft", { repositoryId, number, draft }),
  /** Replaces a draft's text; its anchor stays put. */
  updateDraft: (id: number, body: string) => call<Draft>("update_draft", { id, body }),
  /** Deletes a draft (a no-op if it's already gone). */
  deleteDraft: (id: number) => call<void>("delete_draft", { id }),
  /** A followed PR's drafts, in file and line order. */
  pullRequestDrafts: (repositoryId: RepositoryId, number: number) =>
    call<Draft[]>("pull_request_drafts", { repositoryId, number }),
  /** Every draft on every followed PR, grouped by PR. */
  listDrafts: () => call<PullRequestDrafts[]>("list_drafts"),
  /** A followed PR's drafts waiting for triage after a revision move (works offline). */
  draftTriage: (repositoryId: RepositoryId, number: number) =>
    call<DraftTriage>("draft_triage", { repositoryId, number }),
  /** Confirms, moves, dismisses or converts a draft in triage; null once dismissed. */
  resolveDraft: (id: number, action: TriageAction) =>
    call<Draft | null>("resolve_draft", { id, action }),
  /** A followed PR's review threads placed on its pinned revision (works offline). */
  pullRequestThreads: (repositoryId: RepositoryId, number: number) =>
    call<PullRequestThreads>("pull_request_threads", { repositoryId, number }),
  /** You opened the PR: its replies are no longer new (clears the "new replies" badge). */
  markPullRequestOpened: (repositoryId: RepositoryId, number: number) =>
    call<void>("mark_pull_request_opened", { repositoryId, number }),

  /** The repository's noise settings. */
  noiseSettings: (repositoryId: RepositoryId) =>
    call<NoiseSettings>("noise_settings", { repositoryId }),
  /** Saves noise settings; open PRs pick them up when their diff reloads. */
  setNoiseSettings: (repositoryId: RepositoryId, settings: NoiseSettings) =>
    call<NoiseSettings>("set_noise_settings", { repositoryId, settings }),
  /** Back to the defaults. */
  resetNoiseSettings: (repositoryId: RepositoryId) =>
    call<NoiseSettings>("reset_noise_settings", { repositoryId }),
  /** Which files of a followed PR are noise and why, optionally under unsaved settings. */
  noisePreview: (repositoryId: RepositoryId, number: number, settings?: NoiseSettings) =>
    call<NoiseFile[]>("noise_preview", { repositoryId, number, settings: settings ?? null }),
  /** Everyone who can be assigned to the repository's PRs (R12, cached per session), you first. */
  assignableUsers: (repositoryId: RepositoryId, refresh = false) =>
    call<Assignable[]>("assignable_users", { repositoryId, refresh }),
  /** Assigns or unassigns `login` on a PR (W9); assigning yourself also follows it. */
  setPullRequestAssignee: (
    repositoryId: RepositoryId,
    number: number,
    login: string,
    assigned: boolean,
  ) =>
    call<AssigneeChange>("set_pull_request_assignee", { repositoryId, number, login, assigned }),
  /** The repository's extra test-file globs and the built-in ones. */
  testSettings: (repositoryId: RepositoryId) =>
    call<TestSettings>("test_settings", { repositoryId }),
  /** Saves extra test-file globs; an invalid glob is refused with a message naming it. */
  setTestSettings: (repositoryId: RepositoryId, globs: string[]) =>
    call<TestSettings>("set_test_settings", { repositoryId, globs }),
  /** Moves the review to revision `revision` and re-checks applied state. Works offline. */
  moveToRevision: (repositoryId: RepositoryId, number: number, revision: number) =>
    call<MoveReport>("move_to_revision", { repositoryId, number, revision }),
  /** Which applied records count in a repository's PRs. */
  appliedMatchScope: (repositoryId: RepositoryId) =>
    call<MatchScope>("applied_match_scope", { repositoryId }),
  setAppliedMatchScope: (repositoryId: RepositoryId, scope: MatchScope) =>
    call<MatchScope>("set_applied_match_scope", { repositoryId, scope }),

  /** The Guided flow of a followed PR's pinned revision: sections, modules, files, nodes. Offline. */
  prStructure: (repositoryId: RepositoryId, number: number, direction: ReadingDirection) =>
    call<PrStructure>("pr_structure", { repositoryId, number, direction }),

  /**
   * Indexes the definitions at a followed PR's pinned head, or the main clone's checked-out commit
   * (`number` null), reading files not read before. Offline.
   */
  indexSymbols: (repositoryId: RepositoryId, number: number | null) =>
    call<SymbolIndexStatus>("index_symbols", { repositoryId, number }),
  /** Definitions whose name matches `query`, best first (`number` null: the main clone). */
  searchSymbols: (
    repositoryId: RepositoryId,
    number: number | null,
    query: string,
    limit?: number,
  ) => call<SymbolSearch>("search_symbols", { repositoryId, number, query, limit: limit ?? null }),
  /** Lines holding `query` in every file (case matters with a capital; `number` null: the main clone). */
  searchText: (repositoryId: RepositoryId, number: number | null, query: string) =>
    call<TextSearch>("search_text", { repositoryId, number, query }),
  /** Files whose path matches `query` (⌘⇧O; `number` null: the main clone). */
  searchFiles: (
    repositoryId: RepositoryId,
    number: number | null,
    query: string,
    limit?: number,
  ) => call<FileSearch>("search_files", { repositoryId, number, query, limit: limit ?? null }),

  /** A file, for the symbol viewer (`number` null: the main clone). */
  symbolFile: (repositoryId: RepositoryId, number: number | null, path: string) =>
    call<SymbolFile>("symbol_file", { repositoryId, number, path }),

  /**
   * Where a file of a followed PR opens in an editor: your worktree at exactly the pinned head,
   * else Reviewer's managed worktree (created on demand). Works offline.
   */
  editorLocation: (
    repositoryId: RepositoryId,
    number: number,
    path: string,
    line?: number | null,
  ) => call<EditorLocation>("editor_location", { repositoryId, number, path, line: line ?? null }),
  /** Opens a file of a followed PR at `line` in the editor (`choice`, or the automatic one). */
  openInEditor: (
    repositoryId: RepositoryId,
    number: number,
    path: string,
    line: number | null,
    choice?: string | null,
  ) =>
    call<OpenedInEditor>("open_in_editor", {
      repositoryId,
      number,
      path,
      line,
      choice: choice ?? null,
    }),
  /** Exactly what publishing would send. Works offline; nothing reaches GitHub. */
  publishPreview: (repositoryId: RepositoryId, number: number, request: PublishRequest) =>
    call<PublishPreview>("publish_preview", { repositoryId, number, request }),
  /**
   * Publishes the PR's drafts as one review (W1, W2…, queued replies W3…, W4), then queued
   * resolves (W7) and comments (W8); progress via `onPublishProgress`. Rejects with a
   * `PublishError` (refused, failed and rolled back, …); drafts and the outbox are kept then.
   */
  publishReview,
  llmKeyStatus: () => call<LlmKeyStatus>("llm_key_status"),
  /** Saves the Anthropic key in the macOS Keychain. It never comes back, only its last 4. */
  setLlmKey: (key: string) => call<LlmKeyStatus>("set_llm_key", { key }),
  deleteLlmKey: () => call<LlmKeyStatus>("delete_llm_key"),
  /** One token-counting request; only call this from the "Test key" button. */
  testLlmKey: () => call<LlmKeyTest>("test_llm_key"),
  llmSettings: () => call<LlmSettings>("llm_settings"),
  setLlmSettings: (settings: LlmSettings) => call<LlmSettings>("set_llm_settings", { settings }),
  llmPricing: () => call<PricingView>("llm_pricing"),
  /** Edited prices apply to later runs only. */
  setLlmPricing: (table: PricingTable) => call<PricingView>("set_llm_pricing", { table }),
  resetLlmPricing: () => call<PricingView>("reset_llm_pricing"),
  /** What a PR has cost so far, over all its runs. */
  prLlmCost: (repository: string, number: number) =>
    call<UsageTotals>("pr_llm_cost", { repository, number }),
  /** Runs with `fromUnix <= created < toUnix`; days are grouped at `utcOffsetMinutes`. */
  usageReport: (fromUnix: number, toUnix: number, utcOffsetMinutes: number) =>
    call<UsageReport>("usage_report", { fromUnix, toUnix, utcOffsetMinutes }),
  usageRuns: (limit: number, pr?: { repository: string; number: number }) =>
    call<UsageRun[]>("usage_runs", {
      limit,
      repository: pr?.repository ?? null,
      number: pr?.number ?? null,
    }),
  /** The stored ordering for the pinned revision, else the latest one marked stale; no LLM call. */
  ordering: (repositoryId: RepositoryId, number: number) =>
    call<PrOrdering | null>("ordering", { repositoryId, number }),
  /** Token count and estimated cost of an ordering run (token counting: free, but online). */
  estimateOrdering: (repositoryId: RepositoryId, number: number) =>
    call<OrderingCostEstimate>("estimate_ordering", { repositoryId, number }),
  /** Runs an ordering run (spends money): only after the reviewer confirmed the estimate. */
  runOrdering: (repositoryId: RepositoryId, number: number) =>
    call<PrOrdering>("run_ordering", { repositoryId, number }),
  setExplanationDismissed: (
    repositoryId: RepositoryId,
    number: number,
    orderingId: number,
    nodeId: string,
    dismissed: boolean,
  ) =>
    call<void>("set_explanation_dismissed", {
      repositoryId,
      number,
      orderingId,
      nodeId,
      dismissed,
    }),
  /** What a follow-up would cost; higher when the cached conversation has expired. */
  estimateFollowup: (
    repositoryId: RepositoryId,
    number: number,
    target: FollowUpTarget,
    question: string,
  ) => call<FollowUpCostEstimate>("estimate_followup", { repositoryId, number, target, question }),
  /** Asks a follow-up (spends money), continuing the ordering run's cached conversation. */
  askFollowup: (
    repositoryId: RepositoryId,
    number: number,
    target: FollowUpTarget,
    question: string,
  ) => call<FollowUp>("ask_followup", { repositoryId, number, target, question }),
  deleteFollowup: (
    repositoryId: RepositoryId,
    number: number,
    orderingId: number,
    followupId: number,
  ) => call<void>("delete_followup", { repositoryId, number, orderingId, followupId }),
  /** The most recent writes to GitHub, newest first. */
  auditLog: (limit?: number) => call<AuditEntry[]>("audit_log", { limit: limit ?? null }),
  /** Your pending review on github.com adopted on a followed PR (works offline); null if none. */
  adoptedReview: (repositoryId: RepositoryId, number: number) =>
    call<AdoptedReview | null>("adopted_review", { repositoryId, number }),
  /** Asks GitHub for your pending review on a followed PR (R10) and imports what's new in it. */
  checkPendingReview: (repositoryId: RepositoryId, number: number) =>
    call<PendingReviewCheck>("check_pending_review", { repositoryId, number }),

  /** Queues a reply, resolve action or top-level comment (works offline). */
  queueOutboxItem: (repositoryId: RepositoryId, number: number, item: NewOutboxItem) =>
    call<OutboxItem>("queue_outbox_item", { repositoryId, number, item }),
  updateOutboxItem: (id: number, edit: OutboxEdit) =>
    call<OutboxItem>("update_outbox_item", { id, edit }),
  /** Deletes a queued item (a no-op if it's already gone). */
  deleteOutboxItem: (id: number) => call<void>("delete_outbox_item", { id }),
  /** A followed PR's queued items, oldest first. */
  pullRequestOutbox: (repositoryId: RepositoryId, number: number) =>
    call<OutboxItem[]>("pull_request_outbox", { repositoryId, number }),
  /** Every followed PR's queued items, grouped by PR. */
  listOutbox: () => call<PullRequestOutbox[]>("list_outbox"),
  /** Posts right away (W6 then W7, W7, W8); rejects with code `offline` while offline. */
  sendNow: (repositoryId: RepositoryId, number: number, item: NewOutboxItem) =>
    call<SentNow>("send_now", { repositoryId, number, item }),
  /** Sends a queued item right away; it leaves the outbox once it's on GitHub. */
  sendOutboxItemNow: (id: number) => call<SentNow>("send_outbox_item_now", { id }),

  /** ⌘F across a PR: the lines of `paths` at the head commit holding the phrase (git grep). */
  findInRevision: (repository: RepositoryId, request: FindRequest) =>
    call<FindResult>("find_in_revision", { repository, request }),
};

/** A file on this Mac (a cached attachment) as a URL the webview loads: the asset protocol,
 * which only serves the attachments folder (see `tauri.conf.json`) and answers range requests,
 * so videos seek. */
export function localFileUrl(path: string): string {
  return convertFileSrc(path);
}

// ─── Events ─────────────────────────────────────────────────────────────────

/** Called when a background sync starts and when it finishes. Resolves to an unsubscribe. */
export function onSyncProgress(handler: (progress: SyncProgress) => void): Promise<UnlistenFn> {
  return listen<SyncProgress>("sync-progress", (event) => handler(event.payload));
}

/** Called as each step of a publish starts. Resolves to an unsubscribe. */
export function onPublishProgress(
  handler: (event: PublishProgressEvent) => void,
): Promise<UnlistenFn> {
  return listen<PublishProgressEvent>("publish-progress", (event) => handler(event.payload));
}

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

// ─── Terminal preference ────────────────────────────────────────────────────

const TERMINAL_KEY = "reviewer.terminal";

/** The terminal chosen in Settings, or null for automatic. Stored per machine in localStorage. */
export function preferredTerminal(): string | null {
  try {
    return window.localStorage.getItem(TERMINAL_KEY);
  } catch {
    return null;
  }
}

export function setPreferredTerminal(id: string | null): void {
  try {
    if (id) window.localStorage.setItem(TERMINAL_KEY, id);
    else window.localStorage.removeItem(TERMINAL_KEY);
  } catch {
    // Storage unavailable: the choice just won't persist.
  }
}

let terminalsCache: Promise<Terminals> | null = null;

/** Installed terminals, detected once per session (Settings refreshes it). */
export function terminals(refresh = false): Promise<Terminals> {
  if (!terminalsCache || refresh) {
    terminalsCache = core.listTerminals().catch((error) => {
      terminalsCache = null;
      throw error;
    });
  }
  return terminalsCache;
}

/** The terminal "Open in Terminal" will use: the Settings choice if installed, else automatic. */
export async function resolvedTerminal(): Promise<TerminalApp | null> {
  const { installed, automatic } = await terminals();
  const chosen = preferredTerminal();
  return (
    installed.find((app) => app.id === chosen) ??
    installed.find((app) => app.id === automatic) ??
    null
  );
}

// ─── Editor preference ──────────────────────────────────────────────────────

const EDITOR_KEY = "reviewer.editor";

/** The editor chosen in Settings, or null for automatic. Stored per machine in localStorage. */
export function preferredEditor(): string | null {
  try {
    return window.localStorage.getItem(EDITOR_KEY);
  } catch {
    return null;
  }
}

export function setPreferredEditor(id: string | null): void {
  try {
    if (id) window.localStorage.setItem(EDITOR_KEY, id);
    else window.localStorage.removeItem(EDITOR_KEY);
  } catch {
    // Storage unavailable: the choice just won't persist.
  }
}

let editorsCache: Promise<Editors> | null = null;

/** Installed editors, detected once per session (Settings refreshes it). */
export function editors(refresh = false): Promise<Editors> {
  if (!editorsCache || refresh) {
    editorsCache = core.listEditors().catch((error) => {
      editorsCache = null;
      throw error;
    });
  }
  return editorsCache;
}

/** The editor "Open in IDE" will use: the Settings choice if installed, else automatic. */
export async function resolvedEditor(): Promise<EditorApp | null> {
  const { installed, automatic } = await editors();
  const chosen = preferredEditor();
  return (
    installed.find((app) => app.id === chosen) ??
    installed.find((app) => app.id === automatic) ??
    null
  );
}

// ─── LLM settings, pricing and the cost ledger (mirror reviewer-core `llm`) ─────

export type LlmModelId = "claude-opus-5-5" | "claude-sonnet-5-5" | "claude-haiku-5-5";

export type CacheTtl = "FiveMinutes" | "OneHour";

export interface LlmSettings {
  model: LlmModelId;
  cacheTtl: CacheTtl;
}

/** Whether a key is in the Keychain. The key itself never reaches the UI. */
export interface LlmKeyStatus {
  set: boolean;
  last4: string | null;
}

export type LlmKeyTest =
  | { result: "ok" }
  | { result: "invalid" }
  | { result: "offline" }
  | { result: "noKey" }
  | { result: "error"; message: string };

/** Dollars per million tokens. */
export interface PriceRates {
  input: number;
  output: number;
  cache_read: number;
  cache_write_5m: number;
  cache_write_1h: number;
}

export interface ModelPricing {
  rates: PriceRates;
  /** Higher rates for the whole request above a prompt size (Haiku). */
  long_prompt: { threshold_tokens: number; rates: PriceRates } | null;
}

export interface PricingTable {
  as_of: string;
  models: Record<string, ModelPricing>;
}

export interface PricingView {
  table: PricingTable;
  /** The user's edited table is in effect. */
  overridden: boolean;
  bundledAsOf: string;
}

export type UsagePurpose = "ordering" | "follow_up";

/** Sums over ledger rows. Cost is in dollars. */
export interface UsageTotals {
  runs: number;
  inputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
  outputTokens: number;
  durationMs: number;
  cost: number;
}

/** A breakdown row: a day (YYYY-MM-DD), `owner/name#N`, `owner/name` or a purpose. */
export interface UsageGroup extends UsageTotals {
  key: string;
}

export interface UsageReport {
  totals: UsageTotals;
  byDay: UsageGroup[];
  byPr: UsageGroup[];
  byRepository: UsageGroup[];
  byPurpose: UsageGroup[];
}

export interface UsageRun {
  id: number;
  createdUnix: number;
  purpose: UsagePurpose;
  model: string;
  repository: string;
  number: number;
  /** Head OID of the revision the run was for. */
  revision: string;
  durationMs: number;
  inputTokens: number;
  cacheReadTokens: number;
  cacheWrite5mTokens: number;
  cacheWrite1hTokens: number;
  outputTokens: number;
  cost: number;
  pricingDate: string;
}

// ─── GitHub access (ticket 31) ──────────────────────────────────────────────

export type GitHubAccessMode = "gh" | "pat";

export interface GitHubAccessStatus {
  mode: GitHubAccessMode;
  /** The credentials can't write: publish, Send now and top-level comments are refused. */
  readOnly: boolean;
  /** Whether a token is in the Keychain. The token itself never reaches the UI. */
  token: { set: boolean; last4: string | null };
}

export interface ConnectionCheck {
  /** `R1`…`R11`. */
  operation: string;
  name: string;
  passed: boolean;
  message: string | null;
  /** The token permission a refused operation needs. */
  missingPermission: string | null;
}

export interface ConnectionTest {
  repository: string;
  number: number;
  checks: ConnectionCheck[];
  allPassed: boolean;
}

// ─── Ordering runs and follow-ups (mirror reviewer-core `ordering`) ─────────────

/** One LLM call's model, tokens, duration and cost (the cost badge). */
export interface LlmCall {
  model: string;
  createdUnix: number;
  durationMs: number;
  inputTokens: number;
  cacheReadTokens: number;
  cacheWrite5mTokens: number;
  cacheWrite1hTokens: number;
  outputTokens: number;
  /** Dollars, as computed when the call finished. */
  cost: number;
  pricingDate: string;
}

export type OrderingLayerKind = "placed" | "unplaced" | "noise";

export interface OrderingNode {
  /** A node id of the pinned revision's structure. */
  nodeId: string;
  /** Only where the model judged the change non-obvious. */
  explanation: string | null;
  explanationDismissed: boolean;
  /** "Look closely", with its one-line reason. */
  lookClosely: string | null;
  /** Changed or new since the ordering was generated (it's in Unplaced). */
  changed: boolean;
}

export interface OrderingLayer {
  title: string;
  narrative: string;
  /** How it leads into the next layer; null on the last placed layer, Unplaced and noise. */
  transition: string | null;
  kind: OrderingLayerKind;
  nodes: OrderingNode[];
}

/** What a follow-up is about: a node, a layer (by title) or the whole PR. */
export type FollowUpTarget =
  | { kind: "node"; id: string }
  | { kind: "layer"; title: string }
  | { kind: "pr" };

export interface FollowUp {
  id: number;
  target: FollowUpTarget;
  question: string;
  /** Markdown. */
  answer: string;
  call: LlmCall;
}

export interface PrOrdering {
  id: number;
  generatedFor: { headOid: string; mergeBaseOid: string };
  /** Made for another revision: unchanged nodes carried over, changed or new ones in Unplaced. */
  stale: boolean;
  summary: string;
  /** The model's layers, then Unplaced, then noise files; every node is in exactly one. */
  layers: OrderingLayer[];
  /** Nodes in Unplaced because they changed or are new since the ordering was generated. */
  changedNodes: number;
  unknownIds: string[];
  unplacedByModel: string[];
  run: LlmCall;
  followups: FollowUp[];
  /** Until when (unix seconds) the conversation is believed to be cached. */
  cacheWarmUntilUnix: number;
}

export interface OrderingCostEstimate {
  model: string;
  inputTokens: number;
  assumedOutputTokens: number;
  /** Dollars. */
  cost: number;
  pricingDate: string;
  nodes: number;
  noiseFiles: number;
}

export interface FollowUpCostEstimate {
  model: string;
  prefixTokens: number;
  totalInputTokens: number;
  /** False when the cached prefix has probably expired and is written again (costs more). */
  cacheWarm: boolean;
  assumedOutputTokens: number;
  cost: number;
  pricingDate: string;
}

// ─── Find (mirror reviewer-core `find`) ─────────────────────────────────────

/** A phrase to look for in some files of a diff's head commit. */
export interface FindRequest {
  /** The diff's head commit. */
  commit: string;
  /** New paths at `commit`, in the order the viewer shows them. */
  paths: string[];
  phrase: string;
  /** Otherwise ASCII letters fold. */
  caseSensitive: boolean;
  /** Stop once this many files have a match (the core caps it at 100). */
  maxFiles?: number | null;
}

export interface FoundLine {
  /** New-side line number. */
  line: number;
  /** Occurrences of the phrase in the line; at least 1. */
  count: number;
}

export interface FindResult {
  /** Files with a matching line, in the request's order; `path` as requested. */
  files: { path: string; lines: FoundLine[] }[];
  /** A bound cut the search short: more files, or more lines of a file, may match. */
  truncated: boolean;
}
