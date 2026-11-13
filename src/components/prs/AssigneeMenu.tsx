/**
 * The PR list's assignees (spec: user story 161; catalog operations R12, W9): the avatar stack
 * is a button opening a quick menu of everyone who can be assigned, you first. Picking someone
 * assigns or unassigns them on GitHub; assigning yourself also follows the PR (the core does
 * that, and says so in its answer). While a change runs, the avatars show a spinner, menu open or
 * not, and assigning yourself tells the row (`onSelfAssign`), which shows "Following…".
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

export function AssigneeButton({
  repositoryId,
  number,
  assignees,
  onChanged,
  onError,
  onSelfAssign,
}: {
  repositoryId: RepositoryId;
  number: number;
  assignees: PrAssignee[];
  /** After each successful assign or unassign. */
  onChanged: (change: AssigneeChange) => void;
  onError: (error: unknown) => void;
  /** Assigning yourself (which follows the PR) started (true) or ended (false). */
  onSelfAssign?: (running: boolean) => void;
}) {
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  /** The login being assigned or unassigned, kept here so it outlives the menu. */
  const [busy, setBusy] = useState<string | null>(null);
  const logins = assignees.map((a) => a.login);
  return (
    <>
      <button
        type="button"
        aria-haspopup="dialog"
        aria-expanded={!!anchor}
        aria-busy={busy !== null}
        title={
          busy !== null
            ? `Updating the assignees of #${number}…`
            : logins.length > 0
              ? `Assigned to ${listOf(logins)}. Click to change.`
              : "Assign someone"
        }
        className={clsx(
          // Flex, not the default inline box: an inline avatar sits on the text baseline, which
          // makes the button (and its ring) taller than the circle and pushes it off-centre.
          "relative inline-flex shrink-0 items-center rounded-full leading-none transition-shadow hover:ring-2 hover:ring-accent/40",
          anchor && "ring-2 ring-accent/60",
          focusRing,
        )}
        onClick={(event) => {
          event.stopPropagation();
          setAnchor(anchor ? null : event.currentTarget);
        }}
      >
        <span className={clsx("inline-flex transition-opacity", busy !== null && "opacity-40")}>
          {/* An empty stack still needs room for the spinner. */}
          {assignees.length > 0 || busy === null ? (
            <AvatarStack people={assignees} size={20} emptyLabel="" />
          ) : (
            <span className="h-5 w-5" />
          )}
        </span>
        {busy !== null && (
          <span className="absolute inset-0 flex items-center justify-end">
            <span className="mr-[3px] inline-block h-3.5 w-3.5 animate-spin rounded-full border-2 border-accent border-r-transparent" />
          </span>
        )}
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
            busy={busy}
            setBusy={setBusy}
            onSelfAssign={onSelfAssign}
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
  busy,
  setBusy,
  onSelfAssign,
}: {
  repositoryId: RepositoryId;
  number: number;
  assignees: PrAssignee[];
  onChanged: (change: AssigneeChange) => void;
  onError: (error: unknown) => void;
  busy: string | null;
  setBusy: (login: string | null) => void;
  onSelfAssign?: (running: boolean) => void;
}) {
  const [people, setPeople] = useState<Assignable[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [query, setQuery] = useState("");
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
    const follows = person.isViewer && !isAssigned;
    setBusy(person.login);
    if (follows) onSelfAssign?.(true);
    try {
      onChanged(
        await core.setPullRequestAssignee(repositoryId, number, person.login, !isAssigned),
      );
    } catch (error) {
      onError(error);
    } finally {
      setBusy(null);
      if (follows) onSelfAssign?.(false);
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
          {people.length > 0 && (
            <div className="border-b border-separator p-1.5">
              <input
                autoFocus
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                onKeyDown={(event) => {
                  // ↵ assigns (or unassigns) the first person the filter leaves.
                  if (event.key !== "Enter" || busy !== null) return;
                  const first = shown.find(
                    (person) =>
                      assigned.has(person.login.toLowerCase()) ||
                      assignees.length < MAX_ASSIGNEES,
                  );
                  if (!first) return;
                  event.preventDefault();
                  void toggle(first);
                }}
                placeholder="Filter people · ↵ picks the first"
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
                    {/* Check or spinner only where there is one: no reserved gutter. */}
                    {busy === person.login ? (
                      <span className="inline-block h-3 w-3 shrink-0 animate-spin rounded-full border-[1.5px] border-current border-r-transparent text-muted" />
                    ) : (
                      isAssigned && <CheckIcon size={14} className="shrink-0 text-accent" />
                    )}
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
