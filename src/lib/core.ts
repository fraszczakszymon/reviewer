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
}

export interface DiffView {
  commits: DiffCommits;
  files: DiffFile[];
  additions: number;
  deletions: number;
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
  /** Three-dot diff of `headRef` against `baseRef`, both resolved locally (`git rev-parse`). */
  diffBetween: (repository: RepositoryId, baseRef: string, headRef: string) =>
    call<DiffView>("diff_between", { repository, baseRef, headRef }),
  /** Three-dot diff of a revision (a followed PR's pinned revision). */
  diffRevision: (repository: RepositoryId, commits: DiffCommits) =>
    call<DiffView>("diff_revision", { repository, commits }),
  /** One file of a revision's diff with all its hunks (noise files included). */
  diffFile: (repository: RepositoryId, commits: DiffCommits, path: string) =>
    call<DiffFile>("diff_file", { repository, commits, path }),
  /** Unchanged lines around hunks, read from the object store. */
  diffContext: (repository: RepositoryId, request: ContextRequest) =>
    call<DiffLine[]>("diff_context", { repository, request }),
  /** The lines of every gap of a file, one entry per requested gap. */
  diffFullFile: (repository: RepositoryId, request: FullFileRequest) =>
    call<DiffLine[][]>("diff_full_file", { repository, request }),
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
    `${repository.fullName} disappears from Reviewer's list. Nothing on disk is deleted: your clone, worktrees and branches stay exactly as they are, and you can add it again any time.`,
    {
      title: `Remove ${repository.fullName} from Reviewer?`,
      kind: "warning",
      okLabel: "Remove from list",
      cancelLabel: "Cancel",
    },
  );
}
