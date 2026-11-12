/**
 * The PR list's assignees (spec: user story 161; catalog operations R12, W9): the avatar stack
 * is a button opening a quick menu of everyone who can be assigned, you first. Picking someone
 * assigns or unassigns them on GitHub; assigning yourself also follows the PR (the core does
 * that, and says so in its answer).
 */
import { CheckIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { useEffect, useMemo, useState } from "react";
import {
  core,
  errorMessage,
  type Assignable,
  type AssigneeChange,
  type PrAssignee,
  type RepositoryId,
} from "../../lib/core";
import { Avatar, AvatarStack } from "../avatar/Avatar";
import { AnchoredPopover } from "../popover";
import { focusRing } from "../ui";

/** GitHub allows at most this many assignees on a PR. */
const MAX_ASSIGNEES = 10;
/** Longer lists get a search box. */
const SEARCH_FROM = 8;

export function AssigneeButton({
  repositoryId,
  number,
  assignees,
  onChanged,
  onError,
}: {
  repositoryId: RepositoryId;
  number: number;
  assignees: PrAssignee[];
  /** After each successful assign or unassign. */
  onChanged: (change: AssigneeChange) => void;
  onError: (error: unknown) => void;
}) {
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const logins = assignees.map((a) => a.login);
  return (
    <>
      <button
        type="button"
        aria-haspopup="dialog"
        aria-expanded={!!anchor}
        title={
          logins.length > 0
            ? `Assigned to ${listOf(logins)}. Click to change.`
            : "Assign someone"
        }
        className={clsx(
          // Flex, not the default inline box: an inline avatar sits on the text baseline, which
          // makes the button (and its ring) taller than the circle and pushes it off-centre.
          "inline-flex shrink-0 items-center rounded-full leading-none transition-shadow hover:ring-2 hover:ring-accent/40",
          anchor && "ring-2 ring-accent/60",
          focusRing,
        )}
        onClick={(event) => {
          event.stopPropagation();
          setAnchor(anchor ? null : event.currentTarget);
        }}
      >
        <AvatarStack people={assignees} size={20} emptyLabel="" />
      </button>
      {anchor && (
        <AnchoredPopover
          anchor={anchor}
          align="end"
          label={`Assignees of #${number}`}
          onDismiss={() => setAnchor(null)}
          className="w-72 overflow-hidden"
        >
          <AssigneeList
            repositoryId={repositoryId}
            number={number}
            assignees={assignees}
            onChanged={onChanged}
            onError={onError}
          />
        </AnchoredPopover>
      )}
    </>
  );
}

function AssigneeList({
  repositoryId,
  number,
  assignees,
  onChanged,
  onError,
}: {
  repositoryId: RepositoryId;
  number: number;
  assignees: PrAssignee[];
  onChanged: (change: AssigneeChange) => void;
  onError: (error: unknown) => void;
}) {
  const [people, setPeople] = useState<Assignable[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const assigned = useMemo(
    () => new Set(assignees.map((a) => a.login.toLowerCase())),
    [assignees],
  );

  useEffect(() => {
    let cancelled = false;
    core.assignableUsers(repositoryId).then(
      (loaded) => !cancelled && setPeople(loaded),
      (error) => !cancelled && setProblem(errorMessage(error)),
    );
    return () => {
      cancelled = true;
    };
  }, [repositoryId]);

  const shown = useMemo(() => {
    if (!people) return [];
    const needle = query.trim().toLowerCase();
    return needle
      ? people.filter(
          (p) =>
            p.login.toLowerCase().includes(needle) ||
            (p.name ?? "").toLowerCase().includes(needle),
        )
      : people;
  }, [people, query]);

  const toggle = async (person: Assignable) => {
    const isAssigned = assigned.has(person.login.toLowerCase());
    setBusy(person.login);
    try {
      onChanged(
        await core.setPullRequestAssignee(repositoryId, number, person.login, !isAssigned),
      );
    } catch (error) {
      onError(error);
    } finally {
      setBusy(null);
    }
  };

  return (
    // Clicks inside the menu must not reach the row (which opens the PR): the portal still
    // bubbles React events through it.
    <div onClick={(event) => event.stopPropagation()} className="text-sm">
      <div className="border-b border-separator px-3 py-2 text-xs font-semibold text-muted">
        Assign to #{number}
      </div>
      {problem ? (
        <p className="selectable px-3 py-2 text-xs text-danger">{problem}</p>
      ) : people === null ? (
        <p className="px-3 py-2 text-xs text-subtle">Loading people…</p>
      ) : (
        <>
          {people.length >= SEARCH_FROM && (
            <div className="border-b border-separator p-1.5">
              <input
                autoFocus
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                placeholder="Filter people"
                aria-label="Filter people"
                spellCheck={false}
                className={clsx(
                  "h-7 w-full rounded-md border border-separator bg-raised px-2 text-sm",
                  focusRing,
                )}
              />
            </div>
          )}
          <ul className="max-h-72 overflow-y-auto py-1">
            {shown.length === 0 && (
              <li className="px-3 py-1.5 text-xs text-subtle">Nobody matches.</li>
            )}
            {shown.map((person) => {
              const isAssigned = assigned.has(person.login.toLowerCase());
              const full = !isAssigned && assignees.length >= MAX_ASSIGNEES;
              return (
                <li key={person.login}>
                  <button
                    type="button"
                    disabled={busy !== null || full}
                    title={
                      full
                        ? "A PR can have at most 10 assignees"
                        : person.isViewer && !isAssigned
                          ? "Assign yourself and follow the PR"
                          : isAssigned
                            ? `Unassign ${person.login}`
                            : `Assign ${person.login}`
                    }
                    onClick={() => void toggle(person)}
                    className={clsx(
                      "flex w-full items-center gap-2 px-3 py-1 text-left hover:bg-fg/[0.05] disabled:opacity-50",
                      focusRing,
                    )}
                  >
                    <Avatar
                      login={person.login}
                      avatarUrl={person.avatarUrl}
                      size={18}
                      title=""
                    />
                    {/* The login stays whole; the full name gives way. */}
                    <span className="max-w-[70%] shrink-0 truncate">
                      {person.login}
                      {person.isViewer && <span className="text-muted"> (you)</span>}
                    </span>
                    <span className="ml-auto min-w-0 truncate text-xs text-muted">
                      {person.name}
                    </span>
                    {/* Check or spinner on the right, so an unassigned list has no empty gutter. */}
                    <span className="flex w-3.5 shrink-0 justify-center">
                      {busy === person.login ? (
                        <span className="inline-block h-3 w-3 animate-spin rounded-full border-[1.5px] border-current border-r-transparent text-muted" />
                      ) : (
                        isAssigned && <CheckIcon size={14} className="text-accent" />
                      )}
                    </span>
                  </button>
                </li>
              );
            })}
          </ul>
          <p className="border-t border-separator px-3 py-1.5 text-2xs text-subtle">
            Assigning yourself also follows the PR.
          </p>
        </>
      )}
    </div>
  );
}

function listOf(names: string[]): string {
  if (names.length <= 1) return names.join("");
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}
