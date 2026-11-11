import clsx from "clsx";
import { useRef } from "react";
import type { KeyboardEvent, ReactNode } from "react";
import type { FollowedPr, Repository, RepositoryId } from "../lib/core";
import { basename } from "../lib/format";
import { FollowedPrsSection, type PrKey } from "./prs/FollowedPrsSection";
import { BranchIcon, FolderIcon, GearIcon, PlusIcon, RepoIcon, TrashIcon } from "./icons";
import { IconButton, Kbd, focusRing } from "./ui";

export function Sidebar({
  repositories,
  selectedId,
  settingsOpen,
  adding,
  onSelect,
  onAdd,
  onRemove,
  onOpenSettings,
  followed,
  selectedPr,
  onSelectPr,
}: {
  repositories: Repository[] | null;
  selectedId: RepositoryId | null;
  settingsOpen: boolean;
  adding: boolean;
  onSelect: (id: RepositoryId) => void;
  onAdd: () => void;
  onRemove: (repository: Repository) => void;
  onOpenSettings: () => void;
  followed: FollowedPr[] | null;
  selectedPr: PrKey | null;
  onSelectPr: (pr: PrKey) => void;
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
              selectedId={settingsOpen ? null : selectedId}
              onSelect={onSelect}
              onRemove={onRemove}
            />
          )}
        </SidebarSection>

        <SidebarSection title="Followed PRs">
          <FollowedPrsSection
            followed={followed}
            repositories={repositories}
            selected={settingsOpen ? null : selectedPr}
            onSelect={onSelectPr}
          />
        </SidebarSection>
      </nav>

      <div className="border-t border-separator p-2">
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
}: {
  repositories: Repository[];
  selectedId: RepositoryId | null;
  onSelect: (id: RepositoryId) => void;
  onRemove: (repository: Repository) => void;
}) {
  const rows = useRef(new Map<RepositoryId, HTMLButtonElement>());

  // ↑/↓/Home/End move the selection and focus between rows.
  const onKeyDown = (event: KeyboardEvent<HTMLUListElement>) => {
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

  return (
    <ul className="space-y-px" onKeyDown={onKeyDown}>
      {repositories.map((repository) => {
        const selected = repository.id === selectedId;
        return (
          <li key={repository.id} className="group relative">
            <button
              type="button"
              ref={(element) => {
                if (element) rows.current.set(repository.id, element);
                else rows.current.delete(repository.id);
              }}
              onClick={() => onSelect(repository.id)}
              aria-current={selected ? "true" : undefined}
              className={clsx(
                "block w-full rounded-md px-2 py-1.5 text-left",
                selected ? "bg-accent/15" : "hover:bg-fg/[0.05]",
                focusRing,
              )}
            >
              <span className="flex items-center gap-1.5 pr-6">
                <RepoIcon className="shrink-0 text-muted" />
                <span className="truncate font-medium">{repository.fullName}</span>
              </span>
              <span className="mt-0.5 flex items-center gap-1 pl-[22px] text-xs text-muted">
                <BranchIcon width={12} height={12} className="shrink-0" />
                <span className="truncate">{repository.defaultBranch}</span>
              </span>
              <span
                title={repository.folders.map((folder) => folder.path).join("\n")}
                className="mt-px flex items-center gap-1 pl-[22px] text-xs text-subtle"
              >
                <FolderIcon width={12} height={12} className="shrink-0" />
                <span className="truncate">{describeFolders(repository)}</span>
              </span>
            </button>
            <IconButton
              label={`Remove ${repository.fullName} from list…`}
              onClick={() => onRemove(repository)}
              className="absolute right-1 top-1 opacity-0 focus-visible:opacity-100 group-hover:opacity-100"
            >
              <TrashIcon width={14} height={14} />
            </IconButton>
          </li>
        );
      })}
    </ul>
  );
}

function describeFolders(repository: Repository): string {
  const main = repository.folders.find((folder) => folder.isMain);
  const worktrees = repository.folders.filter((folder) => !folder.isMain).length;
  if (repository.folders.length === 0) return "clone not found";
  const name = main ? basename(main.path) : "clone";
  return worktrees === 0
    ? name
    : `${name} + ${worktrees} ${worktrees === 1 ? "worktree" : "worktrees"}`;
}
