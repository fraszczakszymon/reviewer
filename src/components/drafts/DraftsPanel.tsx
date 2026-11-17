/**
 * The drafts panel (spec: user story 56): every pending draft on every followed PR, grouped by
 * PR, to read, edit, delete, or jump to in its diff. It opens beside the main view from a PR's
 * header ("Drafts (N)"), the sidebar footer, or `⌘⇧D` (which also closes it, as does `Esc`).
 */
import { useWindowWidth } from "../useWidth";
import clsx from "clsx";
import { useEffect, useRef, useState } from "react";
import type { FollowedPr, PullRequestDrafts, RepositoryId } from "../../lib/core";
import { OutboxSection } from "../outbox/OutboxList";
import { openDraftTriage } from "../triage/store";
import { IconButton, Kbd } from "../ui";
import { CurrentPr } from "../pr/currentPr";
import { Composer } from "./Composer";
import { DraftCard } from "./DraftRow";
import { draftLocation, shortHead } from "./format";
import {
  closeDraftsPanel,
  draftActions,
  requestDraftReveal,
  toggleDraftsPanel,
  useAllDrafts,
  useDraftsPanel,
} from "./store";

interface PrKey {
  repositoryId: RepositoryId;
  number: number;
}

/**
 * Always mounted: installs `⌘⇧D` and `Esc`, and shows the panel while it's open. `followed`
 * reloads the list when PRs are unfollowed (their drafts go with them).
 */
export function DraftsPanelHost({
  followed,
  onOpenPr,
}: {
  followed: FollowedPr[] | null;
  onOpenPr: (pr: PrKey) => void;
}) {
  const { open, focus } = useDraftsPanel();
  // In a narrow window the panel lies over the content instead of squeezing it.
  const overlay = useWindowWidth() < OVERLAY_BELOW;

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      const commandShift = event.metaKey && event.shiftKey && !event.ctrlKey && !event.altKey;
      if (commandShift && event.key.toLowerCase() === "d") {
        event.preventDefault();
        toggleDraftsPanel();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  // Esc closes the panel. In the capture phase, so it runs before the app's Esc (which would
  // leave the PR) and before a diff's (which would drop its line selection).
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || isEditable(event.target)) return;
      event.preventDefault();
      closeDraftsPanel();
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [open]);

  return open ? (
    <DraftsPanel followed={followed} focus={focus} onOpenPr={onOpenPr} overlay={overlay} />
  ) : null;
}

/** Below this window width the drafts panel lies over the content. */
const OVERLAY_BELOW = 1360;

function DraftsPanel({
  followed,
  focus,
  onOpenPr,
  overlay,
}: {
  followed: FollowedPr[] | null;
  focus: PrKey | null;
  onOpenPr: (pr: PrKey) => void;
  overlay: boolean;
}) {
  const panel = useRef<HTMLElement>(null);
  // Over the content, a press outside it closes it (the header's Drafts button toggles it).
  useEffect(() => {
    if (!overlay) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Element | null;
      if (panel.current?.contains(target) || target?.closest?.("[data-drafts-toggle]")) return;
      // Menus, dialogs and tooltips live in portals: a press there isn't "outside".
      if (target?.closest?.("[role='menu'], [role='dialog'], [role='alertdialog'], [role='listbox']")) return;
      closeDraftsPanel();
    };
    window.addEventListener("pointerdown", onPointerDown, true);
    return () => window.removeEventListener("pointerdown", onPointerDown, true);
  }, [overlay]);
  const { groups, count, error } = useAllDrafts(followed);
  const [editing, setEditing] = useState<number | null>(null);
  const texts = useRef(new Map<string, string>()).current;
  const groupRefs = useRef(new Map<string, HTMLElement>());

  // Opened from a PR's header: bring that PR's drafts into view.
  const focusKey = focus ? `${focus.repositoryId}#${focus.number}` : null;
  useEffect(() => {
    if (!focusKey || !groups) return;
    groupRefs.current.get(focusKey)?.scrollIntoView({ block: "start" });
  }, [focusKey, groups]);

  return (
    <aside
      ref={panel}
      className={clsx(
        "flex h-full w-[26rem] max-w-[calc(100vw-5rem)] shrink-0 flex-col border-l border-separator bg-window",
        overlay
          ? "absolute right-0 top-0 z-40 shadow-[-12px_0_32px_rgb(0_0_0/0.25)]"
          : "relative z-20",
      )}
      aria-label="Drafts"
    >
      <header
        data-tauri-drag-region
        className="flex h-11 shrink-0 items-center gap-2 border-b border-separator px-4"
      >
        <h2 className="text-base font-semibold">Drafts</h2>
        {groups && <span className="text-sm tabular-nums text-muted">{count}</span>}
        <span className="ml-auto flex items-center gap-1 text-2xs text-subtle">
          <Kbd>⌘⇧D</Kbd>
        </span>
        <IconButton label="Close (Esc)" onClick={closeDraftsPanel}>
          <svg width={12} height={12} viewBox="0 0 12 12" aria-hidden="true">
            <path d="M2.5 2.5l7 7M9.5 2.5l-7 7" stroke="currentColor" strokeWidth={1.4} />
          </svg>
        </IconButton>
      </header>
      <p className="shrink-0 border-b border-separator px-4 py-2 text-xs text-muted">
        Unpublished comments on your followed PRs. They stay on this Mac until you publish them.
      </p>
      <div className="min-h-0 flex-1 overflow-y-auto">
        {/* Queued replies, resolves and comments (ticket 18). */}
        <OutboxSection followed={followed} onOpenPr={onOpenPr} />
        {error && <p className="selectable px-4 py-3 text-sm text-danger">{error}</p>}
        {groups === null ? (
          !error && <p className="px-4 py-3 text-sm text-subtle">Loading…</p>
        ) : groups.length === 0 ? (
          <p className="px-4 py-6 text-center text-sm text-subtle">
            No drafts. In a PR's Changes tab, hover a line and click +, or press <Kbd>c</Kbd>.
          </p>
        ) : (
          groups.map((group) => {
            const key = `${group.repositoryId}#${group.number}`;
            return (
              <section
                key={key}
                ref={(element) => {
                  if (element) groupRefs.current.set(key, element);
                  else groupRefs.current.delete(key);
                }}
                className="border-b border-separator px-3 py-3"
              >
                <GroupHeader
                  group={group}
                  focused={key === focusKey}
                  onOpen={() =>
                    onOpenPr({ repositoryId: group.repositoryId, number: group.number })
                  }
                />
                {/* Outside the PR's view: its comment boxes still say which PR (attachments). */}
                <CurrentPr.Provider
                  value={{ repositoryId: group.repositoryId, number: group.number }}
                >
                  <ul className="mt-2 space-y-2">
                    {group.drafts.map((draft) => (
                      <li key={draft.id}>
                        <p
                          className="mb-1 truncate font-mono text-xs text-muted"
                          title={`${draft.path} · ${draftLocation(draft)}`}
                        >
                          {draft.path}
                        </p>
                        {editing === draft.id ? (
                          <Composer
                            title={`Edit draft · ${draftLocation(draft)}`}
                            textKey={`edit:${draft.id}`}
                            texts={texts}
                            initial={draft.body}
                            outsideDiff={draft.outsideDiff}
                            saveLabel="Update draft"
                            onSave={async (body) => {
                              await draftActions.update(draft.id, body);
                              texts.delete(`edit:${draft.id}`);
                              setEditing(null);
                            }}
                            onCancel={() => {
                              texts.delete(`edit:${draft.id}`);
                              setEditing(null);
                            }}
                          />
                        ) : (
                          <DraftCard
                            draft={draft}
                            compact
                            stale={draft.headOid !== group.pinnedHeadOid && !draft.general}
                            onEdit={() => setEditing(draft.id)}
                            onDelete={() => draftActions.remove(draft.id)}
                            extra={
                              <button
                                type="button"
                                className="h-6 rounded px-1.5 text-xs font-medium text-accent hover:bg-accent/10"
                                title="Show it in the PR's diff"
                                onClick={() => {
                                  onOpenPr({ repositoryId: draft.repositoryId, number: draft.number });
                                  requestDraftReveal(draft);
                                }}
                              >
                                Show
                              </button>
                            }
                          />
                        )}
                      </li>
                    ))}
                  </ul>
                </CurrentPr.Provider>
              </section>
            );
          })
        )}
      </div>
    </aside>
  );
}

function GroupHeader({
  group,
  focused,
  onOpen,
}: {
  group: PullRequestDrafts;
  focused: boolean;
  onOpen: () => void;
}) {
  const count = group.drafts.length;
  const waiting = group.drafts.filter((draft) => draft.needsTriage).length;
  return (
    <div className="flex items-baseline gap-2">
      <button
        type="button"
        onClick={onOpen}
        className={clsx(
          "min-w-0 flex-1 truncate text-left text-sm font-semibold hover:underline",
          focused && "text-accent",
        )}
        title={`Open #${group.number} · ${group.title}`}
      >
        {group.title} <span className="font-normal text-muted">#{group.number}</span>
      </button>
      {group.state !== "open" && (
        <span
          className="shrink-0 rounded bg-warning/15 px-1.5 py-px text-2xs font-medium text-warning"
          title={`This PR was ${group.state}, and these drafts aren't published: publish them, or they stay on this Mac only.`}
        >
          {group.state === "merged" ? "Merged" : "Closed"} · unpublished
        </span>
      )}
      {waiting > 0 && (
        <button
          type="button"
          onClick={() => {
            onOpen();
            openDraftTriage(group);
          }}
          className="shrink-0 rounded bg-warning/15 px-1.5 py-px text-2xs font-medium text-warning hover:bg-warning/25"
          title="These drafts couldn't be carried over to the revision you're reviewing: triage them"
        >
          Triage {waiting}
        </button>
      )}
      <span
        className="shrink-0 text-xs text-subtle"
        title={`${group.repository} · reviewing revision ${shortHead(group.pinnedHeadOid)}`}
      >
        {count} {count === 1 ? "draft" : "drafts"} · {shortHead(group.pinnedHeadOid)}
      </span>
    </div>
  );
}

function isEditable(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
  );
}
