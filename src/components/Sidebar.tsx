import clsx from "clsx";
import { useRef } from "react";
import type { KeyboardEvent, MouseEvent, ReactNode } from "react";
import {
  showRepositoryMenu,
  type FollowedPr,
  type GitHubStatus,
  type Repository,
  type RepositoryId,
  type SyncProgress,
} from "../lib/core";
import { DraftsFooterButton } from "./drafts/DraftsButtons";
import { FollowedPrsSection, type PrKey } from "./prs/FollowedPrsSection";
import { SyncFooter } from "./prs/sync";
import { GearIcon, PlusIcon, RepoIcon } from "./icons";
import { IconButton, Kbd, focusRing } from "./ui";

export function Sidebar({
  repositories,
  selectedId,
  settingsOpen,
  usageOpen = false,
  adding,
  onSelect,
  onAdd,
  onRemove,
  onOpenSettings,
  onOpenUsage,
  onError,
  followed,
  selectedPr,
  onSelectPr,
  onFollowPr,
  sync,
  githubStatus,
  onSyncNow,
}: {
  repositories: Repository[] | null;
  selectedId: RepositoryId | null;
  settingsOpen: boolean;
  usageOpen?: boolean;
  adding: boolean;
  onSelect: (id: RepositoryId) => void;
  onAdd: () => void;
  onRemove: (repository: Repository) => void;
  onOpenSettings: () => void;
  onOpenUsage?: () => void;
  onError: (error: unknown) => void;
  followed: FollowedPr[] | null;
  selectedPr: PrKey | null;
  onSelectPr: (pr: PrKey) => void;
  onFollowPr?: (pr: PrKey) => Promise<void>;
  /** The background sync of followed PRs, shown in the footer. */
  sync: SyncProgress | null;
  githubStatus: GitHubStatus | null;
  onSyncNow: () => void;
}) {
  return (
    <aside className="flex h-full w-64 shrink-0 flex-col border-r border-separator bg-sidebar">
      {/* Room for the traffic lights; drags the window. */}
      <div data-tauri-drag-region className="h-11 shrink-0" />

      <nav className="flex-1 overflow-y-auto px-2 pb-3" aria-label="Sidebar">
        <SidebarSection
          title="Repositories"
          action={
            <IconButton label="Add Repository… (⌘O)" onClick={onAdd} disabled={adding}>
              <PlusIcon width={14} height={14} />
            </IconButton>
          }
        >
          {repositories === null ? (
            <Hint>Loading…</Hint>
          ) : repositories.length === 0 ? (
            <Hint>No repositories yet.</Hint>
          ) : (
            <RepositoryList
              repositories={repositories}
              selectedId={settingsOpen || usageOpen ? null : selectedId}
              onSelect={onSelect}
              onRemove={onRemove}
              onError={onError}
            />
          )}
        </SidebarSection>

        <SidebarSection title="Followed PRs">
          <FollowedPrsSection
            followed={followed}
            repositories={repositories}
            selected={settingsOpen || usageOpen ? null : selectedPr}
            onSelect={onSelectPr}
            onFollow={onFollowPr}
          />
        </SidebarSection>
      </nav>

      <div className="border-t border-separator p-2">
        <SyncFooter progress={sync} githubStatus={githubStatus} onSyncNow={onSyncNow} />
        <DraftsFooterButton followed={followed} />
        {onOpenUsage && (
          <button
            type="button"
            onClick={onOpenUsage}
            aria-current={usageOpen ? "page" : undefined}
            className={clsx(
              "flex h-7 w-full items-center gap-2 rounded-md px-2 text-left",
              usageOpen ? "bg-accent/15" : "hover:bg-fg/[0.05]",
              focusRing,
            )}
          >
            <span aria-hidden className="w-4 text-center text-muted">
              $
            </span>
            <span className="flex-1">Usage</span>
          </button>
        )}
        <button
          type="button"
          onClick={onOpenSettings}
          aria-current={settingsOpen ? "page" : undefined}
          className={clsx(
            "flex h-7 w-full items-center gap-2 rounded-md px-2 text-left",
            settingsOpen ? "bg-accent/15" : "hover:bg-fg/[0.05]",
            focusRing,
          )}
        >
          <GearIcon className="text-muted" />
          <span className="flex-1">Settings</span>
          <Kbd>⌘,</Kbd>
        </button>
      </div>
    </aside>
  );
}

function SidebarSection({
  title,
  action,
  children,
}: {
  title: string;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="mt-4 first:mt-0">
      <div className="flex h-6 items-center justify-between pl-2 pr-1">
        <h2 className="text-xs font-semibold text-subtle">{title}</h2>
        {action}
      </div>
      <div className="mt-0.5">{children}</div>
    </section>
  );
}

function Hint({ children }: { children: ReactNode }) {
  return <p className="px-2 py-1 text-sm text-subtle">{children}</p>;
}

function RepositoryList({
  repositories,
  selectedId,
  onSelect,
  onRemove,
  onError,
}: {
  repositories: Repository[];
  selectedId: RepositoryId | null;
  onSelect: (id: RepositoryId) => void;
  onRemove: (repository: Repository) => void;
  onError: (error: unknown) => void;
}) {
  const rows = useRef(new Map<RepositoryId, HTMLButtonElement>());

  // ↑/↓/Home/End move the selection and focus between rows.
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const keys = ["ArrowDown", "ArrowUp", "Home", "End"];
    if (!keys.includes(event.key) || event.metaKey || event.altKey) return;
    const focused = repositories.findIndex(
      (repository) => rows.current.get(repository.id) === document.activeElement,
    );
    const current = focused >= 0 ? focused : repositories.findIndex((r) => r.id === selectedId);
    const last = repositories.length - 1;
    const next =
      event.key === "Home"
        ? 0
        : event.key === "End"
          ? last
          : event.key === "ArrowDown"
            ? Math.min(last, current + 1)
            : Math.max(0, current - 1);
    const target = repositories[next];
    if (!target) return;
    event.preventDefault();
    onSelect(target.id);
    rows.current.get(target.id)?.focus();
  };

  // Right-click: Open in Finder / IDE and Remove, as a native menu at the pointer.
  const openContextMenu = (repository: Repository, event: MouseEvent<HTMLElement>) => {
    event.preventDefault();
    void showRepositoryMenu(
      repository,
      { x: event.clientX, y: event.clientY },
      { onRemove: () => onRemove(repository), onError },
    ).catch(onError);
  };

  // Keyboard order (↑/↓) follows `repositories`, which the core sorts by owner, then name — the
  // same order the groups render in.
  return (
    <div className="space-y-2" onKeyDown={onKeyDown}>
      {groupByOwner(repositories).map(({ owner, members }) => (
        <section key={owner} aria-label={owner}>
          <h3 className="truncate px-2 pb-0.5 pt-1 text-xs font-medium text-muted" title={owner}>
            {owner}
          </h3>
          <ul className="space-y-px">
            {members.map((repository) => {
              const selected = repository.id === selectedId;
              return (
                <li
                  key={repository.id}
                  onContextMenu={(event) => openContextMenu(repository, event)}
                >
                  <button
                    type="button"
                    ref={(element) => {
                      if (element) rows.current.set(repository.id, element);
                      else rows.current.delete(repository.id);
                    }}
                    onClick={() => onSelect(repository.id)}
                    aria-current={selected ? "true" : undefined}
                    title={repository.fullName}
                    className={clsx(
                      "block w-full rounded-md px-2 py-1.5 text-left",
                      selected ? "bg-accent/15" : "hover:bg-fg/[0.05]",
                      focusRing,
                    )}
                  >
                    <span className="flex items-center gap-2">
                      <RepoIcon width={20} height={20} className="shrink-0 text-muted" />
                      <span className="min-w-0">
                        <span className="block truncate font-medium">{repository.name}</span>
                        <span
                          title={repository.folders.map((folder) => folder.path).join("\n")}
                          className={clsx(
                            "block truncate text-xs",
                            repository.folders.length === 0 ? "text-warning" : "text-subtle",
                          )}
                        >
                          {describeRepository(repository)}
                        </span>
                      </span>
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
        </section>
      ))}
    </div>
  );
}

/** Consecutive repositories with the same owner (organization or user), in list order. */
function groupByOwner(repositories: Repository[]): { owner: string; members: Repository[] }[] {
  const groups: { owner: string; members: Repository[] }[] = [];
  for (const repository of repositories) {
    const last = groups.at(-1);
    if (last && last.owner.toLowerCase() === repository.owner.toLowerCase()) {
      last.members.push(repository);
    } else {
      groups.push({ owner: repository.owner, members: [repository] });
    }
  }
  return groups;
}

/** "12 open PRs · 3 worktrees". The PR count appears once the PR list has been loaded. */
function describeRepository(repository: Repository): string {
  if (repository.folders.length === 0) return "Clone not found";
  const worktrees = repository.folders.filter((folder) => !folder.isMain).length;
  const parts = [worktrees === 0 ? "no worktrees" : plural(worktrees, "worktree")];
  if (repository.openPullRequestCount != null) {
    parts.unshift(plural(repository.openPullRequestCount, "open PR"));
  }
  const text = parts.join(" · ");
  return text.charAt(0).toUpperCase() + text.slice(1);
}

function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? "" : "s"}`;
}
