/**
 * The sidebar: repositories, followed PRs (as stack trees), and the footer (sync, drafts, usage,
 * settings). Its width is dragged at its right edge and remembered on this Mac (double-click the
 * edge for the default). It collapses (its button, or ⌃⌘S) to a rail of the footer's icons, to
 * leave the review more room; that's remembered too.
 */
import clsx from "clsx";
import { useEffect, useRef, useState } from "react";
import type { KeyboardEvent, MouseEvent, PointerEvent, ReactNode } from "react";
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
import { SyncFooter, SyncRailButton } from "./prs/sync";
import { HomeIcon } from "@primer/octicons-react";
import { SidebarIcon } from "./diff/icons";
import { usePreference } from "./diff/preferences";
import { GearIcon, PlusIcon, RepoIcon } from "./icons";
import { IconButton, Kbd, focusRing } from "./ui";

export function Sidebar({
  repositories,
  selectedId,
  homeOpen,
  onOpenHome,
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
  /** The home screen is showing. */
  homeOpen: boolean;
  onOpenHome: () => void;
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
  const [collapsed, setCollapsed] = usePreference(SIDEBAR_COLLAPSED, false);
  const [savedWidth, setSavedWidth] = usePreference(SIDEBAR_WIDTH, DEFAULT_WIDTH);
  /** While dragging the edge: the width shown, saved on release. */
  const [dragWidth, setDragWidth] = useState<number | null>(null);
  const width = clampWidth(dragWidth ?? savedWidth);

  // ⌃⌘S: show or hide the sidebar (the macOS shortcut for it).
  useEffect(() => {
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.metaKey && event.ctrlKey && !event.altKey && event.key.toLowerCase() === "s") {
        event.preventDefault();
        setCollapsed(!collapsed);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [collapsed, setCollapsed]);

  if (collapsed) {
    return (
      <aside className="flex h-full w-[76px] shrink-0 flex-col items-center border-r border-separator bg-sidebar">
        {/* Room for the traffic lights; drags the window. */}
        <div data-tauri-drag-region className="h-11 w-full shrink-0" />
        <div className="flex flex-col items-center gap-1">
          <RailButton label="Home" current={homeOpen} onClick={onOpenHome}>
            <HomeIcon size={16} />
          </RailButton>
          <IconButton
            label="Show sidebar (⌃⌘S)"
            onClick={() => setCollapsed(false)}
            className="h-8 w-8"
          >
            <SidebarIcon width={16} height={16} />
          </IconButton>
        </div>
        <div data-tauri-drag-region className="w-full flex-1" />
        <div className="flex flex-col items-center gap-1 pb-3">
          <SyncRailButton progress={sync} githubStatus={githubStatus} onSyncNow={onSyncNow} />
          <DraftsFooterButton followed={followed} compact />
          {onOpenUsage && (
            <RailButton label="Usage" current={usageOpen} onClick={onOpenUsage}>
              <span aria-hidden className="text-sm">
                $
              </span>
            </RailButton>
          )}
          <RailButton label="Settings (⌘,)" current={settingsOpen} onClick={onOpenSettings}>
            <GearIcon width={16} height={16} />
          </RailButton>
        </div>
      </aside>
    );
  }

  return (
    <aside
      className="relative flex h-full shrink-0 flex-col border-r border-separator bg-sidebar"
      style={{ width }}
    >
      {/* Room for the traffic lights; drags the window. */}
      <div data-tauri-drag-region className="flex h-11 shrink-0 items-center justify-end gap-1 pr-2">
        <IconButton
          label="Home: every open PR"
          aria-current={homeOpen ? "page" : undefined}
          onClick={onOpenHome}
          className={clsx(homeOpen && "bg-accent/15 !text-accent")}
        >
          <HomeIcon size={14} />
        </IconButton>
        <IconButton label="Hide sidebar (⌃⌘S)" onClick={() => setCollapsed(true)}>
          <SidebarIcon />
        </IconButton>
      </div>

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
              selectedId={settingsOpen || usageOpen || homeOpen ? null : selectedId}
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
            selected={settingsOpen || usageOpen || homeOpen ? null : selectedPr}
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
      <ResizeEdge
        width={width}
        onDrag={setDragWidth}
        onDone={(final) => {
          setSavedWidth(clampWidth(final));
          setDragWidth(null);
        }}
      />
    </aside>
  );
}

const SIDEBAR_COLLAPSED = "sidebar.collapsed";
const SIDEBAR_WIDTH = "sidebar.width";
const DEFAULT_WIDTH = 256;
const MIN_WIDTH = 200;
const MAX_WIDTH = 560;

function clampWidth(width: number): number {
  return Math.round(Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, width)));
}

/** The sidebar's right edge: drag to resize, double-click for the default width. */
function ResizeEdge({
  width,
  onDrag,
  onDone,
}: {
  width: number;
  onDrag: (width: number) => void;
  onDone: (width: number) => void;
}) {
  const start = useRef<{ x: number; width: number } | null>(null);
  const last = useRef(width);
  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    start.current = { x: event.clientX, width };
    last.current = width;
  };
  const onPointerMove = (event: PointerEvent<HTMLDivElement>) => {
    if (!start.current) return;
    last.current = clampWidth(start.current.width + event.clientX - start.current.x);
    onDrag(last.current);
  };
  const end = () => {
    if (!start.current) return;
    start.current = null;
    onDone(last.current);
  };
  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label="Resize the sidebar"
      title="Drag to resize; double-click for the default width"
      className="absolute -right-[3px] top-0 z-10 h-full w-[6px] cursor-col-resize transition-colors hover:bg-accent/30"
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={end}
      onPointerCancel={end}
      onDoubleClick={() => onDone(DEFAULT_WIDTH)}
    />
  );
}

/** An icon button of the collapsed sidebar's rail. */
function RailButton({
  label,
  current,
  onClick,
  children,
}: {
  label: string;
  current: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <IconButton
      label={label}
      aria-current={current ? "page" : undefined}
      onClick={onClick}
      className={clsx("h-8 w-8", current && "bg-accent/15 text-fg")}
    >
      {children}
    </IconButton>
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
