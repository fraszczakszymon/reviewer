import type { ReactNode } from "react";
import { showRepositoryMenu, type Repository } from "../lib/core";
import { displayPath } from "../lib/format";
import {
  BranchIcon,
  ChevronDownIcon,
  FolderIcon,
  PlusIcon,
  RepoIcon,
} from "./icons";
import type { FollowMany } from "./prs/followStack";
import { PullRequestList } from "./prs/PullRequestList";
import { Badge, Button, Kbd } from "./ui";

/** Main area for the selected repository: its PR list, local folders and remote. */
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
}: {
  repository: Repository;
  banner?: ReactNode;
  onRemove: () => void;
  onError: (error: unknown) => void;
  /** PRs of this repository that are followed. */
  followedNumbers: ReadonlySet<number>;
  onFollow: (number: number) => Promise<void>;
  onFollowMany: FollowMany;
  onOpenPr: (number: number) => void;
  onListLoaded?: () => void;
}) {
  return (
    <div className="flex h-full flex-col">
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

      <div className="flex-1 overflow-y-auto">
        <div className="mx-auto max-w-4xl space-y-6 px-6 py-5">
          <PullRequestList
            repository={repository}
            followedNumbers={followedNumbers}
            onFollow={onFollow}
            onFollowMany={onFollowMany}
            onOpen={onOpenPr}
            onLoaded={onListLoaded}
          />

          <section aria-labelledby="local-folders">
            <SectionTitle id="local-folders">Local folders</SectionTitle>
            <ul className="mt-2 divide-y divide-separator rounded-lg border border-separator">
              {repository.folders.map((folder) => (
                <li key={folder.path} className="flex items-center gap-2 px-3 py-2">
                  <FolderIcon className="shrink-0 text-muted" />
                  <span className="selectable truncate font-mono text-sm" title={folder.path}>
                    {displayPath(folder.path)}
                  </span>
                  {folder.isMain && <Badge>clone</Badge>}
                  <span className="ml-auto flex shrink-0 items-center gap-1 text-xs text-muted">
                    <BranchIcon width={12} height={12} />
                    {folder.branch ?? "detached"}
                  </span>
                </li>
              ))}
            </ul>
            <p className="mt-2 text-sm text-subtle">
              Worktrees are read from git, so new ones appear here on their own.
            </p>
          </section>

          <section aria-labelledby="remote">
            <SectionTitle id="remote">Remote</SectionTitle>
            <p className="mt-2 text-sm">
              <span className="font-medium">{repository.remoteName}</span>{" "}
              <span className="selectable font-mono text-muted">{repository.remoteUrl}</span>
            </p>
          </section>
        </div>
      </div>
    </div>
  );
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
