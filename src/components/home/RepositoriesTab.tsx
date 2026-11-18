/**
 * The registered repositories (the Repositories page, from the sidebar or ⌘0), grouped by owner:
 * open one (a click, or ⌘1–⌘9 by its place in the list, shown while ⌘ is held, goes to the
 * repository's view), open it in Finder, the terminal or the editor, remove it; and
 * "Add Repository…" (⌘O).
 */
import clsx from "clsx";
import type { MouseEvent } from "react";
import { type Repository, type RepositoryId } from "../../lib/core";
import { showRepositoryMenu } from "../repositoryMenu";
import { ChevronDownIcon, PlusIcon, RepoIcon } from "../icons";
import { RepositoryNumber, repositoryNumber } from "../repositoryShortcuts";
import { Button, Kbd, focusRing } from "../ui";

export function RepositoriesTab({
  repositories,
  adding,
  onAdd,
  onOpen,
  onRemove,
  onError,
}: {
  repositories: Repository[];
  adding: boolean;
  onAdd: () => void;
  onOpen: (id: RepositoryId) => void;
  onRemove: (repository: Repository) => void;
  onError: (error: unknown) => void;
}) {
  const menu = (repository: Repository, at: { x: number; y: number }, withRemove: boolean) =>
    void showRepositoryMenu(repository, at, {
      onRemove: withRemove ? () => onRemove(repository) : undefined,
      onError,
    }).catch(onError);

  return (
    <div className="space-y-5">
      <div className="flex items-center gap-3">
        <span className="text-xs tabular-nums text-subtle">
          {plural(repositories.length, "repository", "repositories")}
        </span>
        <Button className="ml-auto" onClick={onAdd} disabled={adding} title="Add Repository… (⌘O)">
          <PlusIcon width={14} height={14} />
          Add Repository…
          <Kbd>⌘O</Kbd>
        </Button>
      </div>
      {groupByOwner(repositories).map(({ owner, members }) => (
        <section key={owner} aria-label={owner}>
          <h2 className="text-sm font-semibold text-muted">{owner}</h2>
          <ul className="mt-2 divide-y divide-separator rounded-lg border border-separator">
            {members.map((repository) => (
              <li
                key={repository.id}
                onContextMenu={(event: MouseEvent<HTMLLIElement>) => {
                  event.preventDefault();
                  menu(repository, { x: event.clientX, y: event.clientY }, true);
                }}
                className="group flex items-center gap-3 px-3 py-2 hover:bg-fg/[0.03]"
              >
                <button
                  type="button"
                  onClick={() => onOpen(repository.id)}
                  title={`Open ${repository.fullName}${shortcutHint(repositoryNumber(repositories, repository.id))}`}
                  className={clsx("flex min-w-0 flex-1 items-center gap-3 rounded text-left", focusRing)}
                >
                  <RepoIcon width={20} height={20} className="shrink-0 text-muted" />
                  <span className="min-w-0">
                    <span className="flex items-center gap-2">
                      <span className="truncate font-medium group-hover:underline">
                        {repository.name}
                      </span>
                      <RepositoryNumber number={repositoryNumber(repositories, repository.id)} />
                    </span>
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
                </button>
                <Button
                  aria-haspopup="menu"
                  title="Open in Finder, your terminal or your editor"
                  onClick={(event) => {
                    const rect = event.currentTarget.getBoundingClientRect();
                    menu(repository, { x: rect.left, y: rect.bottom + 4 }, false);
                  }}
                >
                  Open
                  <ChevronDownIcon width={12} height={12} className="-mr-0.5 text-muted" />
                </Button>
                <Button variant="danger" onClick={() => onRemove(repository)}>
                  Remove…
                </Button>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </div>
  );
}

function shortcutHint(number: number | null): string {
  return number === null ? "" : ` (⌘${number})`;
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

function plural(count: number, noun: string, many = `${noun}s`): string {
  return `${count} ${count === 1 ? noun : many}`;
}
