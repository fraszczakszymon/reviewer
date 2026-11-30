/**
 * `@` suggestions in comment boxes (story 228). Typing `@` at the start of a word opens a list of
 * people under it: the PR's participants first (its author, then whoever reviewed or commented,
 * most recent first), then everyone who can be assigned in the repository, then you
 * (`core.mentionCandidates`). The participants come from what's stored, so they show at once and
 * offline; the assignable users join when GitHub answers (it can take a moment on a large
 * organisation). Typing narrows it by login or name; ↑↓ pick, ↵ or Tab insert `@login `, Esc
 * closes it, and clicking a person inserts them too.
 *
 * A box wires it like `useAttach`: `onKeyDown` on the textarea (it runs before the box's own keys,
 * and keeps ↵ and Esc from saving or cancelling while the list is open), `onSelect` and `onBlur`,
 * and renders `popover`. Without a PR around (`CurrentPr`), it never opens.
 */
import clsx from "clsx";
import {
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { core, type MentionCandidate, type RepositoryId } from "../../lib/core";
import { Avatar } from "../avatar/Avatar";
import { CurrentPr } from "../pr/currentPr";

export interface Mentions {
  /** On the textarea, before the box's own key handling. */
  onKeyDown: (event: ReactKeyboardEvent<HTMLTextAreaElement>) => void;
  /** On the textarea: typing, clicks and caret moves. */
  onSelect: () => void;
  onBlur: () => void;
  /** Rendered anywhere in the box: it goes to the document's body. */
  popover: ReactNode;
}

/** How many people the list shows at most. */
const SHOWN = 8;
/** How long a PR's list is reused before it's asked for again (new participants). */
const FRESH_MS = 5 * 60_000;

/** Per PR: the quick list (what's stored) and the full one (with the assignable users). */
const lists = new Map<
  string,
  { at: number; quick: Promise<MentionCandidate[]>; full: Promise<MentionCandidate[] | null> }
>();

function candidatesFor(repositoryId: RepositoryId, number: number) {
  const key = `${repositoryId}#${number}`;
  const cached = lists.get(key);
  if (cached && Date.now() - cached.at < FRESH_MS) return cached;
  const fresh = {
    at: Date.now(),
    quick: core.mentionCandidates(repositoryId, number, false).catch((): MentionCandidate[] => []),
    full: core.mentionCandidates(repositoryId, number, true).catch(() => null),
  };
  lists.set(key, fresh);
  return fresh;
}

/** Lists open now: the review dialog's window-level Esc leaves them be (`isMentionListOpen`). */
let openLists = 0;

/** Whether an `@` list is open, so a window-level Esc handler can let it close first. */
export function isMentionListOpen(): boolean {
  return openLists > 0;
}

/** The `@word` the caret is at the end of: where its `@` is and what's typed after it. */
function mentionAt(text: string, caret: number): { start: number; query: string } | null {
  const match = /(^|[\s([{"'>])@([A-Za-z0-9-]{0,39})$/.exec(text.slice(0, caret));
  if (!match) return null;
  return { start: caret - match[2].length - 1, query: match[2] };
}

/** Login prefix first, then a word of the name, then anywhere in the login; else in list order. */
function rank(candidates: MentionCandidate[], query: string): MentionCandidate[] {
  const typed = query.toLowerCase();
  const score = (candidate: MentionCandidate) => {
    if (!typed) return 0;
    const login = candidate.login.toLowerCase();
    if (login.startsWith(typed)) return 0;
    const name = (candidate.name ?? "").toLowerCase();
    if (name.split(/\s+/).some((word) => word.startsWith(typed))) return 1;
    return login.includes(typed) ? 2 : -1;
  };
  return candidates
    .map((candidate, index) => ({ candidate, index, score: score(candidate) }))
    .filter((entry) => entry.score >= 0)
    .sort((a, b) => a.score - b.score || a.index - b.index)
    .slice(0, SHOWN)
    .map((entry) => entry.candidate);
}

/** What a mirror of the textarea needs to wrap its text the same way. */
const MIRRORED = [
  "box-sizing",
  "width",
  "border-top-width",
  "border-right-width",
  "border-bottom-width",
  "border-left-width",
  "padding-top",
  "padding-right",
  "padding-bottom",
  "padding-left",
  "font-family",
  "font-size",
  "font-style",
  "font-weight",
  "line-height",
  "letter-spacing",
  "word-spacing",
  "text-indent",
  "text-transform",
  "tab-size",
];

/** Where character `position` of the textarea sits on screen: its left, and its line's top and
 * bottom (a hidden copy of the textarea, wrapped the same way). */
function caretBox(area: HTMLTextAreaElement, position: number) {
  const style = getComputedStyle(area);
  const mirror = document.createElement("div");
  for (const property of MIRRORED) {
    mirror.style.setProperty(property, style.getPropertyValue(property));
  }
  Object.assign(mirror.style, {
    position: "fixed",
    top: "0",
    left: "0",
    visibility: "hidden",
    whiteSpace: "pre-wrap",
    overflowWrap: "break-word",
    overflow: "hidden",
  });
  mirror.textContent = area.value.slice(0, position);
  const marker = document.createElement("span");
  marker.textContent = area.value.slice(position) || ".";
  mirror.appendChild(marker);
  document.body.appendChild(mirror);
  const box = area.getBoundingClientRect();
  const lineHeight = parseFloat(style.lineHeight) || parseFloat(style.fontSize) * 1.3;
  const left = box.left + marker.offsetLeft - area.scrollLeft;
  const top = box.top + marker.offsetTop - area.scrollTop;
  mirror.remove();
  return { left, top, bottom: top + lineHeight };
}

export function useMentions({
  area,
  update,
}: {
  area: RefObject<HTMLTextAreaElement>;
  /** Changes the box's text, from what it is when the change lands. */
  update: (change: (text: string) => string) => void;
}): Mentions {
  const pr = useContext(CurrentPr);
  const [candidates, setCandidates] = useState<MentionCandidate[] | null>(null);
  const [typing, setTyping] = useState<{
    start: number;
    query: string;
    at: { left: number; top: number; bottom: number };
  } | null>(null);
  const [active, setActive] = useState(0);
  const loading = useRef(false);

  const matches = useMemo(
    () => (typing && candidates ? rank(candidates, typing.query) : []),
    [typing, candidates],
  );
  const open = matches.length > 0;

  useEffect(() => {
    if (!open) return;
    openLists += 1;
    return () => {
      openLists -= 1;
    };
  }, [open]);

  const close = () => setTyping(null);

  /** Looks at the word the caret is in: opens, narrows or closes the list. */
  const onSelect = () => {
    const element = area.current;
    if (!element || !pr || element.selectionStart !== element.selectionEnd) {
      close();
      return;
    }
    const found = mentionAt(element.value, element.selectionStart);
    if (!found) {
      close();
      return;
    }
    if (!candidates && !loading.current) {
      loading.current = true;
      const { quick, full } = candidatesFor(pr.repositoryId, pr.number);
      // The stored people at once; everyone else when GitHub answers.
      let complete = false;
      void quick.then((list) => {
        if (!complete) setCandidates(list);
      });
      void full.then((list) => {
        complete = list !== null;
        if (list) setCandidates(list);
      });
    }
    setTyping((current) => {
      if (current && current.start === found.start && current.query === found.query) return current;
      if (current?.query !== found.query) setActive(0);
      return { ...found, at: caretBox(element, found.start) };
    });
  };

  const insert = (candidate: MentionCandidate) => {
    const element = area.current;
    if (!element || !typing) return;
    const { start } = typing;
    const end = element.selectionStart;
    const text = `@${candidate.login} `;
    update((current) => current.slice(0, start) + text + current.slice(end));
    close();
    requestAnimationFrame(() => {
      element.focus();
      element.setSelectionRange(start + text.length, start + text.length);
    });
  };

  const onKeyDown = (event: ReactKeyboardEvent<HTMLTextAreaElement>) => {
    if (!open || event.nativeEvent.isComposing) return;
    const plain = !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey;
    const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (step !== 0 && plain) {
      setActive((at) => (at + step + matches.length) % matches.length);
    } else if ((event.key === "Enter" || event.key === "Tab") && plain) {
      const chosen = matches[active] ?? matches[0];
      if (chosen) insert(chosen);
    } else if (event.key === "Escape") {
      close();
    } else {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
  };

  // A click on a person keeps the focus in the box (the list's mousedown is prevented), so
  // a blur means the box was left.
  const onBlur = () => close();

  const popover =
    open && typing
      ? createPortal(
          <MentionList
            matches={matches}
            active={Math.min(active, matches.length - 1)}
            at={typing.at}
            onHover={setActive}
            onPick={insert}
          />,
          document.body,
        )
      : null;

  return { onKeyDown, onSelect, onBlur, popover };
}

const ROW_HEIGHT = 30;

function MentionList({
  matches,
  active,
  at,
  onHover,
  onPick,
}: {
  matches: MentionCandidate[];
  active: number;
  at: { left: number; top: number; bottom: number };
  onHover: (index: number) => void;
  onPick: (candidate: MentionCandidate) => void;
}) {
  // Under the line typed on; above it when there's no room below.
  const height = matches.length * ROW_HEIGHT + 10;
  const below = at.bottom + 4 + height <= window.innerHeight;
  const top = below ? at.bottom + 4 : Math.max(4, at.top - 4 - height);
  const left = Math.max(4, Math.min(at.left, window.innerWidth - 284));
  return (
    <div
      role="listbox"
      aria-label="People to mention"
      className="menu-card fixed z-[95] w-[17.5rem] rounded-lg border border-separator bg-raised p-1 text-[13px] shadow-[0_10px_30px_rgb(0_0_0/0.25)]"
      style={{ top, left }}
      onMouseDown={(event) => event.preventDefault()}
    >
      {matches.map((candidate, index) => (
        <div
          key={candidate.login}
          role="option"
          aria-selected={index === active}
          onMouseEnter={() => onHover(index)}
          onClick={() => onPick(candidate)}
          className={clsx(
            "flex h-[30px] cursor-pointer items-center gap-2 rounded-md px-2",
            index === active ? "bg-accent text-on-accent" : "text-fg",
          )}
        >
          <Avatar login={candidate.login} avatarUrl={candidate.avatarUrl} size={18} title="" />
          <span className="shrink-0 font-medium">{candidate.login}</span>
          {(candidate.name || candidate.isViewer) && (
            <span
              className={clsx(
                "min-w-0 truncate",
                index === active ? "text-on-accent/80" : "text-muted",
              )}
            >
              {[candidate.name, candidate.isViewer && "(you)"].filter(Boolean).join(" ")}
            </span>
          )}
        </div>
      ))}
    </div>
  );
}
