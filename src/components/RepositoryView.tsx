import clsx from "clsx";
import { SearchIcon } from "@primer/octicons-react";
import { useRef, useState, type ReactNode } from "react";
import { core, type FollowedPr, type Repository } from "../lib/core";
import { showRepositoryMenu } from "./repositoryMenu";
import { displayPath } from "../lib/format";
import {
  BranchIcon,
  ChevronDownIcon,
  FolderIcon,
  OpenIcon,
  PlusIcon,
  RepoIcon,
} from "./icons";
import type { FollowMany } from "./prs/followStack";
import { RepositorySettings } from "./repo/RepositorySettings";
import { PullRequestList } from "./prs/PullRequestList";
import { useRowNavigation } from "./prs/rowNavigation";
import { useSymbolSearch } from "./symbols/SymbolSearch";
import { useScrollAnchor } from "./scrollAnchor";
import { Badge, Button, Kbd, focusRing } from "./ui";

/** The repository's tabs. */
const TABS = [
  { id: "pullRequests", label: "Pull requests" },
  { id: "worktrees", label: "Worktrees" },
  { id: "info", label: "Info" },
  { id: "settings", label: "Settings" },
] as const;

type TabId = (typeof TABS)[number]["id"];

/**
 * Main area for the selected repository: header, then its tabs (pull requests, info). ⌘O and ⌘⇧O
 * find a symbol, text or file in the code the main clone has checked out, and show it in the
 * viewer, with no PR followed (story 201; `symbols/SymbolSearch.tsx`).
 */
export function RepositoryView({
  repository,
  banner,
  onRemove,
  onError,
  followedNumbers,
  onFollow,
  onFollowMany,
  onOpenPr,
  onListLoaded,
  onFollowedByAssignment,
  onUnfollow,
  onClearReview,
  active = true,
}: {
  repository: Repository;
  banner?: ReactNode;
  /** On screen and taking keys: false while it only shows under a PR being swiped away. */
  active?: boolean;
  onRemove: () => void;
  onError: (error: unknown) => void;
  /** PRs of this repository that are followed. */
  followedNumbers: ReadonlySet<number>;
  /** Resolves to whether it followed. */
  onFollow: (number: number) => Promise<boolean>;
  onFollowMany: FollowMany;
  onOpenPr: (number: number) => void;
  onListLoaded?: () => void;
  /** Assigning yourself followed a PR. */
  onFollowedByAssignment: (pr: FollowedPr) => void;
  /** Unfollows a PR (asks first). */
  onUnfollow?: (number: number) => void;
  /** Clears what you did while reviewing a PR (asks first). */
  onClearReview?: (number: number) => void;
}) {
  // Kept while switching repositories, so you stay on the tab you use.
  const [tab, setTab] = useState<TabId>("pullRequests");
  // The list refreshing above what you're reading doesn't move it.
  const scroller = useRef<HTMLDivElement>(null);
  const listPanel = useRef<HTMLDivElement>(null);
  useScrollAnchor(scroller, listPanel);
  // Mounted while it shows (App), and under a PR the back swipe slides away (inactive then).
  const search = useSymbolSearch({ type: "mainClone", repository }, active);
  // ↑↓ through the PRs, ↵ opens one.
  useRowNavigation(
    listPanel,
    `repository:${repository.id}`,
    active && tab === "pullRequests" && !search.open,
  );
  return (
    <div className="flex h-full flex-col">
      {search.element}
      <header
        data-tauri-drag-region
        className="flex h-11 shrink-0 items-center gap-2 border-b border-separator px-4"
      >
        <h1 className="truncate text-base font-semibold">{repository.fullName}</h1>
        <Badge>
          <BranchIcon width={12} height={12} />
          {repository.defaultBranch}
        </Badge>
        <div className="ml-auto flex items-center gap-2">
          <Button
            onClick={() => search.show("symbols")}
            title="Find a symbol, text or file in the main clone's checkout (⌘O, files ⌘⇧O)"
          >
            <SearchIcon size={14} />
            Code
            <Kbd>⌘O</Kbd>
          </Button>
          <Button
            aria-haspopup="menu"
            title="Open in Finder, your terminal or your editor"
            onClick={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              void showRepositoryMenu(
                repository,
                { x: rect.left, y: rect.bottom + 4 },
                { onError },
              ).catch(onError);
            }}
          >
            Open
            <ChevronDownIcon width={12} height={12} className="-mr-0.5 text-muted" />
          </Button>
          <Button variant="danger" onClick={onRemove} title="Remove repository (⌘⌫)">
            Remove…
          </Button>
        </div>
      </header>
      {banner}

      <div
        role="tablist"
        aria-label={`${repository.fullName} views`}
        className="flex shrink-0 items-end gap-4 border-b border-separator px-4"
      >
        {TABS.map(({ id, label }) => (
          <button
            key={id}
            type="button"
            role="tab"
            id={`repository-tab-${id}`}
            aria-selected={tab === id}
            aria-controls={`repository-panel-${id}`}
            onClick={() => setTab(id)}
            className={clsx(
              "-mb-px inline-flex h-9 items-center gap-1.5 border-b-2 px-0.5 text-sm",
              tab === id
                ? "border-accent font-medium text-fg"
                : "border-transparent text-muted hover:text-fg",
              focusRing,
            )}
          >
            {label}
            {id === "pullRequests" && repository.openPullRequestCount !== null && (
              <span className="rounded-full bg-fg/[0.06] px-1.5 text-xs tabular-nums text-muted">
                {repository.openPullRequestCount}
              </span>
            )}
          </button>
        ))}
      </div>

      <div ref={scroller} className="page-scroll flex-1">
        {/* The PR list stays mounted on other tabs, so coming back doesn't reload it. */}
        <div
          ref={listPanel}
          role="tabpanel"
          id="repository-panel-pullRequests"
          aria-labelledby="repository-tab-pullRequests"
          hidden={tab !== "pullRequests"}
          className="mx-auto max-w-4xl px-6 py-5"
        >
          <PullRequestList
            repository={repository}
            active={active && tab === "pullRequests" && !search.open}
            followedNumbers={followedNumbers}
            onFollow={onFollow}
            onFollowMany={onFollowMany}
            onOpen={onOpenPr}
            onLoaded={onListLoaded}
            onError={onError}
            onFollowedByAssignment={onFollowedByAssignment}
            onUnfollow={onUnfollow}
            onClearReview={onClearReview}
          />
        </div>
        {tab === "worktrees" && (
          <div
            role="tabpanel"
            id="repository-panel-worktrees"
            aria-labelledby="repository-tab-worktrees"
            className="mx-auto max-w-4xl px-6 py-5"
          >
            <RepositoryWorktrees repository={repository} onError={onError} />
          </div>
        )}
        {tab === "info" && (
          <div
            role="tabpanel"
            id="repository-panel-info"
            aria-labelledby="repository-tab-info"
            className="mx-auto max-w-4xl px-6 py-5"
          >
            <RepositoryInfo repository={repository} onError={onError} />
          </div>
        )}
        {tab === "settings" && (
          <div
            role="tabpanel"
            id="repository-panel-settings"
            aria-labelledby="repository-tab-settings"
            className="mx-auto max-w-4xl px-6 py-5"
          >
            <RepositorySettings repository={repository} onError={onError} />
          </div>
        )}
      </div>
    </div>
  );
}

/** What Reviewer knows about the repository: GitHub, the remote and the clone. */
function RepositoryInfo({
  repository,
  onError,
}: {
  repository: Repository;
  onError: (error: unknown) => void;
}) {
  const githubUrl = `https://github.com/${repository.fullName}`;
  const resolved = repository.githubNodeId !== null;
  return (
    <div className="space-y-6">
      <section aria-labelledby="repository-info">
        <SectionTitle id="repository-info">Repository</SectionTitle>
        <dl className="mt-2 grid grid-cols-[max-content_1fr] gap-x-6 gap-y-1.5 rounded-lg border border-separator px-3 py-2.5 text-sm">
          <Term>Name</Term>
          <dd className="flex min-w-0 items-center gap-2">
            <span className="selectable truncate font-medium">{repository.fullName}</span>
            {resolved && (
              <button
                type="button"
                onClick={() => void core.openUrl(githubUrl).catch(onError)}
                title={`Open ${githubUrl}`}
                className={clsx(
                  "inline-flex items-center gap-1 rounded text-xs text-accent hover:underline",
                  focusRing,
                )}
              >
                GitHub
                <OpenIcon width={12} height={12} />
              </button>
            )}
          </dd>
          <Term>Default branch</Term>
          <dd className="flex items-center gap-1 font-mono">
            <BranchIcon width={12} height={12} className="text-muted" />
            <span className="selectable">{repository.defaultBranch}</span>
          </dd>
          <Term>Your permission</Term>
          <dd>
            {repository.viewerPermission ? (
              capitalize(repository.viewerPermission)
            ) : (
              <span className="text-muted">Not known yet</span>
            )}
          </dd>
          <Term>GitHub node</Term>
          <dd className="min-w-0">
            {repository.githubNodeId ? (
              <span className="selectable break-all font-mono text-xs">
                {repository.githubNodeId}
              </span>
            ) : (
              <span className="text-muted">
                Not resolved on GitHub yet; filled in once GitHub can be reached.
              </span>
            )}
          </dd>
          <Term>Remote</Term>
          <dd className="min-w-0">
            <span className="font-medium">{repository.remoteName}</span>{" "}
            <span className="selectable break-all font-mono text-xs text-muted">
              {repository.remoteUrl}
            </span>
          </dd>
          <Term>Git directory</Term>
          <dd className="min-w-0">
            <span
              className="selectable break-all font-mono text-xs"
              title={repository.commonGitDir}
            >
              {displayPath(repository.commonGitDir)}
            </span>
          </dd>
        </dl>
      </section>

    </div>
  );
}

/** The clone and its worktrees, each with its branch and an Open menu. */
function RepositoryWorktrees({
  repository,
  onError,
}: {
  repository: Repository;
  onError: (error: unknown) => void;
}) {
  return (
    <div className="space-y-6">
      <section aria-labelledby="worktrees">
        <SectionTitle id="worktrees">Worktrees</SectionTitle>
        {repository.folders.length === 0 ? (
          <p className="mt-2 rounded-lg border border-separator px-3 py-2.5 text-sm text-muted">
            The clone can't be read right now. Was it moved or deleted?
          </p>
        ) : (
          <ul className="mt-2 divide-y divide-separator rounded-lg border border-separator">
            {repository.folders.map((folder) => (
              <li key={folder.path} className="flex items-center gap-2 px-3 py-2">
                <FolderIcon className="shrink-0 text-muted" />
                <span className="selectable truncate font-mono text-sm" title={folder.path}>
                  {displayPath(folder.path)}
                </span>
                {folder.isMain && <Badge>main clone</Badge>}
                <span className="ml-auto flex shrink-0 items-center gap-1 text-xs text-muted">
                  <BranchIcon width={12} height={12} />
                  {folder.branch ?? "detached"}
                </span>
                <button
                  type="button"
                  aria-haspopup="menu"
                  aria-label={`Open ${displayPath(folder.path)}`}
                  title="Open in Finder, your terminal or your editor"
                  className={clsx(
                    "inline-flex h-6 shrink-0 items-center gap-px rounded px-1 text-muted hover:bg-fg/10 hover:text-fg",
                    focusRing,
                  )}
                  onClick={(event) => {
                    const rect = event.currentTarget.getBoundingClientRect();
                    void showRepositoryMenu(
                      repository,
                      { x: rect.left, y: rect.bottom + 4 },
                      { onError, folder: folder.path },
                    ).catch(onError);
                  }}
                >
                  <OpenIcon width={14} height={14} />
                  <ChevronDownIcon width={10} height={10} />
                </button>
              </li>
            ))}
          </ul>
        )}
        <p className="mt-2 text-sm text-subtle">
          Worktrees are read from git, so new ones appear here on their own.
        </p>
      </section>
    </div>
  );
}

function capitalize(word: string): string {
  return word.charAt(0).toUpperCase() + word.slice(1).toLowerCase();
}

function Term({ children }: { children: ReactNode }) {
  return <dt className="text-muted">{children}</dt>;
}

/** Shown when no repository is registered yet. */
export function WelcomeView({
  banner,
  adding,
  onAdd,
}: {
  banner?: ReactNode;
  adding: boolean;
  onAdd: () => void;
}) {
  return (
    <div className="flex h-full flex-col">
      <div data-tauri-drag-region className="h-11 shrink-0" />
      {banner}
      <div className="flex flex-1 items-center justify-center p-8">
        <div className="max-w-sm text-center">
          <RepoIcon width={32} height={32} className="mx-auto text-subtle" />
          <h1 className="mt-3 text-lg font-semibold">Add a repository</h1>
          <p className="mt-1 text-muted">
            Pick the folder of a local clone or any of its worktrees. Worktrees of one clone count
            as a single repository.
          </p>
          <Button variant="primary" className="mt-4" onClick={onAdd} disabled={adding}>
            <PlusIcon width={14} height={14} />
            Add Repository…
          </Button>
          <p className="mt-2 text-xs text-subtle">
            or press <Kbd>⌘O</Kbd>
          </p>
        </div>
      </div>
    </div>
  );
}

function SectionTitle({ id, children }: { id: string; children: ReactNode }) {
  return (
    <h2 id={id} className="text-sm font-semibold text-muted">
      {children}
    </h2>
  );
}
