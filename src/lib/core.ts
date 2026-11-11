/**
 * The UI's only door to the core service API.
 *
 * Every Tauri command has exactly one typed wrapper here; components never call `invoke`
 * directly. The types mirror the serde shapes in `crates/reviewer-core` (camelCase fields), so
 * keep them in sync when a command changes. A failed command rejects with a `CoreError` whose
 * `message` is written for the user.
 */
import { invoke } from "@tauri-apps/api/core";
import { LogicalPosition } from "@tauri-apps/api/dpi";
import { Menu, PredefinedMenuItem } from "@tauri-apps/api/menu";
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

/** Where "Open" sends a repository's folder. */
export type OpenTarget = "finder" | "terminal";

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
  openRepository: (id: RepositoryId, target: OpenTarget, terminal?: string | null) =>
    call<void>("open_repository", { id, target, terminal: terminal ?? null }),
  listTerminals: () => call<Terminals>("list_terminals"),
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

// ─── Native menus ───────────────────────────────────────────────────────────

/** Where a native menu pops up, in window coordinates (CSS pixels). */
export interface MenuAnchor {
  x: number;
  y: number;
}

/**
 * The "Open" menu of a repository (and, with `onRemove`, its full context menu), as a native
 * macOS menu. Errors from the chosen action go to `onError`.
 */
export async function showRepositoryMenu(
  repository: Repository,
  at: MenuAnchor,
  { onRemove, onError }: { onRemove?: () => void; onError: (error: unknown) => void },
): Promise<void> {
  const prefix = onRemove ? "Open in " : "In ";
  const terminal = await resolvedTerminal().catch(() => null);
  const items = [
    {
      id: "open-finder",
      text: `${prefix}Finder`,
      action: () => core.openRepository(repository.id, "finder").catch(onError),
    },
    {
      id: "open-terminal",
      text: `${prefix}${terminal?.name ?? "Terminal"}`,
      action: () =>
        core.openRepository(repository.id, "terminal", preferredTerminal()).catch(onError),
    },
    { id: "open-ide", text: `${prefix}IDE (soon)`, enabled: false },
  ];
  const menu = await Menu.new({
    items: onRemove
      ? [
          ...items,
          await PredefinedMenuItem.new({ item: "Separator" }),
          { id: "remove", text: "Remove from List…", action: onRemove },
        ]
      : items,
  });
  await menu.popup(new LogicalPosition(at.x, at.y));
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
