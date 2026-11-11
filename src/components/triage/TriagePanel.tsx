/**
 * The triage flow (spec: user stories 59–63; ticket 16): after the review moved to another
 * revision, the drafts re-anchoring couldn't carry over, one at a time, in a panel beside the
 * PR's diff. It opens with what was carried over automatically, then shows each draft with the
 * code it was written on and, for a probable draft, the suggested new place with its code and
 * confidence:
 *
 * - **Confirm** (`↵`, probable only) takes the suggested place;
 * - **Move…** (`m`) waits for a place picked in the diff (the `+` beside a line, a drag over
 *   lines, `c`, or a file's comment button for the whole file), or typed in the panel;
 * - **Dismiss** (`d`, twice) deletes the draft;
 * - **Convert to PR comment** (orphaned only) keeps it for the review summary.
 *
 * `→`/`←` step between drafts; `Esc` cancels Move…, else pauses (closes) the flow. What's left
 * keeps waiting, flagged "Needs triage", and is never published; "Resume triage (N)" in the PR
 * header brings the flow back.
 */
import clsx from "clsx";
import { ChevronLeftIcon, ChevronRightIcon, GitCompareIcon } from "@primer/octicons-react";
import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import {
  core,
  errorMessage,
  type CodeExcerpt,
  type DiffSide,
  type DraftTarget,
  type DraftTriage,
  type FollowedPr,
  type TriageAction,
  type TriageDraft,
} from "../../lib/core";
import { Markdown } from "../conversation/Markdown";
import { draftLocation, shortHead } from "../drafts/format";
import { requestDraftReveal, useDraftsChanged } from "../drafts/store";
import { Button, IconButton, Kbd } from "../ui";
import { attentionText, carriedText, parseLines, placeText } from "./format";
import {
  cancelMovePick,
  closeDraftTriage,
  resolveDraft,
  startMovePick,
  useDraftTriage,
  type PrKey,
  type TriageState,
} from "./store";

/**
 * Always mounted (next to the drafts panel): shows the triage flow while one is open, and the
 * PR it is about.
 */
export function TriagePanelHost({
  followed,
  onOpenPr,
}: {
  followed: FollowedPr[] | null;
  onOpenPr: (pr: PrKey) => void;
}) {
  const state = useDraftTriage();
  const serial = state?.serial;
  const latest = useRef({ state, onOpenPr });
  latest.current = { state, onOpenPr };

  // Opening the flow shows its PR.
  useEffect(() => {
    const { state, onOpenPr } = latest.current;
    if (state) onOpenPr(state.pr);
  }, [serial]);

  const pr = state
    ? (followed?.find(
        (candidate) =>
          candidate.repositoryId === state.pr.repositoryId && candidate.number === state.pr.number,
      ) ?? null)
    : null;

  // An unfollowed PR takes its drafts with it.
  const gone = state !== null && followed !== null && pr === null;
  useEffect(() => {
    if (gone) closeDraftTriage("paused");
  }, [gone]);

  return state && !gone ? <TriagePanel key={state.serial} state={state} pr={pr} /> : null;
}

function TriagePanel({ state, pr }: { state: TriageState; pr: FollowedPr | null }) {
  const { repositoryId, number } = state.pr;
  const [triage, setTriage] = useState<DraftTriage | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [generation, setGeneration] = useState(0);
  const reload = useCallback(() => setGeneration((n) => n + 1), []);
  useDraftsChanged(reload);
  const pinned = pr?.pinnedRevision.number ?? null;

  useEffect(() => {
    let cancelled = false;
    core.draftTriage(repositoryId, number).then(
      (value) => {
        if (cancelled) return;
        setTriage(value);
        setLoadError(null);
      },
      (error) => !cancelled && setLoadError(errorMessage(error)),
    );
    return () => {
      cancelled = true;
    };
  }, [repositoryId, number, generation, pinned]);

  // The draft shown, by id; once it's resolved, the one that takes its place in the list.
  const [currentId, setCurrentId] = useState<number | null>(state.draftId);
  const drafts = triage?.drafts ?? [];
  const position = useRef(0);
  let index = drafts.findIndex((waiting) => waiting.draft.id === currentId);
  if (index < 0 && drafts.length > 0) index = Math.min(position.current, drafts.length - 1);
  const current: TriageDraft | null = index >= 0 ? drafts[index] : null;
  const currentDraftId = current?.draft.id ?? null;
  useEffect(() => {
    if (index >= 0) position.current = index;
    if (currentDraftId !== null && currentDraftId !== currentId) setCurrentId(currentDraftId);
  }, [index, currentDraftId, currentId]);

  // Each draft shows in the diff too (where it was written, at the top of its file).
  useEffect(() => {
    if (currentDraftId !== null) requestDraftReveal({ repositoryId, number, id: currentDraftId });
  }, [repositoryId, number, currentDraftId]);

  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [moving, setMoving] = useState(false);
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    setActionError(null);
    setMoving(false);
    setArmed(false);
  }, [currentDraftId]);
  useEffect(() => {
    if (!armed) return;
    const timer = window.setTimeout(() => setArmed(false), 3000);
    return () => window.clearTimeout(timer);
  }, [armed]);

  const act = async (action: TriageAction) => {
    if (!current || busy) return;
    setBusy(true);
    setActionError(null);
    try {
      await resolveDraft(current.draft.id, action);
      setMoving(false);
      setArmed(false);
    } catch (error) {
      setActionError(errorMessage(error));
    } finally {
      setBusy(false);
    }
  };

  // Move…: the diff's comment gestures pick the new place while this waits.
  const actRef = useRef(act);
  actRef.current = act;
  useEffect(() => {
    if (!moving || currentDraftId === null) return;
    startMovePick({
      repositoryId,
      number,
      draftId: currentDraftId,
      onPick: (path, target) => void actRef.current({ action: "moveTo", path, target }),
    });
    return () => cancelMovePick();
  }, [moving, currentDraftId, repositoryId, number]);

  const probable = current?.outcome.kind === "probable";
  const remaining = drafts.length;
  const finished = triage !== null && remaining === 0;
  const close = useCallback(
    () => closeDraftTriage(finished ? "finished" : "paused"),
    [finished],
  );

  const go = (step: number) => {
    if (drafts.length === 0) return;
    const next = Math.max(0, Math.min(drafts.length - 1, (index < 0 ? 0 : index) + step));
    setCurrentId(drafts[next].draft.id);
  };
  const confirm = () => probable && void act({ action: "confirm" });
  const dismiss = () => {
    if (!current) return;
    if (!armed) {
      setArmed(true);
      return;
    }
    void act({ action: "dismiss" });
  };
  const convert = () =>
    current?.outcome.kind === "orphaned" && void act({ action: "convertToPrComment" });

  // The panel takes focus when it opens, so ↵ isn't taken by the button that opened it.
  const panelRef = useRef<HTMLElement>(null);
  useEffect(() => panelRef.current?.focus({ preventScroll: true }), []);

  // Keys: ↵ confirm, m move, d dismiss (twice), → / ← next and previous, Esc cancel or pause.
  const keys = useRef({ confirm, dismiss, go, moving, armed, close, current });
  keys.current = { confirm, dismiss, go, moving, armed, close, current };
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      if (isEditable(event.target) || within(event.target, '[role="tablist"],[role="dialog"]')) {
        return;
      }
      const k = keys.current;
      switch (event.key) {
        case "Enter":
          // A focused button or link takes Enter itself.
          if (within(event.target, "button,a,summary")) return;
          k.confirm();
          break;
        case "m":
          if (!k.current) return;
          setMoving(true);
          break;
        case "d":
          k.dismiss();
          break;
        case "ArrowRight":
          k.go(1);
          break;
        case "ArrowLeft":
          k.go(-1);
          break;
        default:
          return;
      }
      event.preventDefault();
    };
    // Esc runs first (capture), before the app's Esc leaves the PR.
    const onEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
      if (within(event.target, '[role="dialog"]')) return;
      const k = keys.current;
      event.preventDefault();
      if (k.moving) setMoving(false);
      else if (k.armed) setArmed(false);
      else k.close();
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keydown", onEscape, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keydown", onEscape, true);
    };
  }, []);

  return (
    <aside
      ref={panelRef}
      tabIndex={-1}
      className="relative z-20 flex h-full w-[28rem] shrink-0 flex-col border-l border-separator bg-window outline-none"
      aria-label="Draft triage"
    >
      <header
        data-tauri-drag-region
        className="flex h-11 shrink-0 items-center gap-2 border-b border-separator px-4"
      >
        <GitCompareIcon size={14} className="shrink-0 text-warning" />
        <h2 className="min-w-0 truncate text-base font-semibold">
          Triage drafts <span className="font-normal text-muted">#{number}</span>
        </h2>
        {triage && remaining > 0 && (
          <span className="ml-auto flex shrink-0 items-center gap-0.5 text-sm tabular-nums text-muted">
            <IconButton label="Previous draft (←)" onClick={() => go(-1)} disabled={index <= 0}>
              <ChevronLeftIcon size={14} />
            </IconButton>
            {index + 1} of {remaining}
            <IconButton
              label="Next draft (→)"
              onClick={() => go(1)}
              disabled={index >= remaining - 1}
            >
              <ChevronRightIcon size={14} />
            </IconButton>
          </span>
        )}
        <IconButton
          label={finished ? "Close (Esc)" : "Pause: the rest keep waiting (Esc)"}
          onClick={close}
          className={clsx(!(triage && remaining > 0) && "ml-auto")}
        >
          <svg width={12} height={12} viewBox="0 0 12 12" aria-hidden="true">
            <path d="M2.5 2.5l7 7M9.5 2.5l-7 7" stroke="currentColor" strokeWidth={1.4} />
          </svg>
        </IconButton>
      </header>

      {triage && <Summary triage={triage} title={pr?.title ?? null} />}

      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-3">
        {loadError && <p className="selectable mb-2 text-sm text-danger">{loadError}</p>}
        {!triage ? (
          !loadError && <p className="text-sm text-subtle">Loading…</p>
        ) : finished ? (
          <div className="py-6 text-center">
            <p className="text-sm font-medium">Every draft is triaged.</p>
            <p className="mt-1 text-sm text-muted">
              They're all on <span className="font-mono">{shortHead(triage.headOid)}</span> now
              and ready to publish.
            </p>
            <Button variant="primary" className="mt-3" onClick={close}>
              {state.onDone ? "Back to the review" : "Done"}
            </Button>
          </div>
        ) : current ? (
          <DraftCard
            waiting={current}
            pinnedHead={triage.headOid}
            onShow={() =>
              requestDraftReveal({ repositoryId, number, id: current.draft.id })
            }
          />
        ) : null}
        {current && !finished && (
          <>
            {moving && pr && (
              <MovePicker
                key={current.draft.id}
                pr={pr}
                waiting={current}
                busy={busy}
                onMove={(path, target) => void act({ action: "moveTo", path, target })}
                onCancel={() => setMoving(false)}
              />
            )}
            {actionError && (
              <p className="selectable mt-2 text-sm text-danger" role="alert">
                {actionError}
              </p>
            )}
          </>
        )}
      </div>

      {current && !finished && (
        <footer className="flex shrink-0 flex-wrap items-center gap-2 border-t border-separator px-4 py-2.5">
          {probable && (
            <Button
              variant="primary"
              disabled={busy}
              onClick={confirm}
              title="Put the draft at the suggested place (↵)"
            >
              Confirm <Kbd>↵</Kbd>
            </Button>
          )}
          <Button
            disabled={busy}
            aria-pressed={moving}
            className={clsx(moving && "border-accent/60 bg-accent/10")}
            onClick={() => setMoving((value) => !value)}
            title="Pick the new place in the diff (m)"
          >
            Move… <Kbd>m</Kbd>
          </Button>
          {current.outcome.kind === "orphaned" && (
            <Button
              disabled={busy}
              onClick={convert}
              title="Keep it as a general comment in the review summary, quoting where it was written"
            >
              Convert to PR comment
            </Button>
          )}
          <Button
            variant="danger"
            disabled={busy}
            onClick={dismiss}
            className={clsx("ml-auto", armed && "bg-danger/15")}
            title="Delete the draft (d, twice)"
          >
            {armed ? "Dismiss? Press again" : "Dismiss"} <Kbd>d</Kbd>
          </Button>
        </footer>
      )}
    </aside>
  );
}

/** "Moved to `f00ba12`. 5 drafts carried over automatically. 3 need your attention: …" */
function Summary({ triage, title }: { triage: DraftTriage; title: string | null }) {
  const { carried, probable, orphaned } = triage.summary;
  const waiting = probable + orphaned;
  const carriedLine = carriedText(carried);
  const kinds = [
    probable > 0 ? `${probable} with a suggested place` : null,
    orphaned > 0 ? `${orphaned} whose place is gone` : null,
  ].filter(Boolean);
  return (
    <div className="shrink-0 space-y-0.5 border-b border-separator px-4 py-2 text-xs text-muted">
      {title && <p className="truncate font-medium text-fg">{title}</p>}
      <p>
        {triage.fromHeadOid ? (
          <>
            Moved from <span className="font-mono">{shortHead(triage.fromHeadOid)}</span> to{" "}
          </>
        ) : (
          "Reviewing "
        )}
        <span className="font-mono">{shortHead(triage.headOid)}</span>.
        {carriedLine && <> {carriedLine}.</>}
      </p>
      {waiting > 0 && (
        <p className="text-warning">
          {attentionText(waiting)}: {kinds.join(", ")}. They aren't published until you decide.
        </p>
      )}
    </div>
  );
}

/** One draft waiting: what it says, where it was, and where it could go. */
function DraftCard({
  waiting,
  pinnedHead,
  onShow,
}: {
  waiting: TriageDraft;
  pinnedHead: string;
  onShow: () => void;
}) {
  const { draft, outcome, oldCode } = waiting;
  return (
    <article className="space-y-3">
      <div className="rounded-md border border-dashed border-accent/60 bg-accent/[0.04]">
        <header className="flex flex-wrap items-center gap-x-2 gap-y-1 px-2 py-1 text-xs">
          <span className="font-medium text-muted">{draftLocation(draft)}</span>
          <span className="min-w-0 truncate font-mono text-muted" title={draft.path}>
            {draft.path}
          </span>
          {draft.kind === "suggestion" && (
            <span className="rounded bg-success/15 px-1.5 py-px text-2xs font-medium text-success">
              Suggestion
            </span>
          )}
          <button
            type="button"
            onClick={onShow}
            className="ml-auto rounded px-1 text-accent hover:bg-accent/10"
            title="Show the draft in the diff"
          >
            Show
          </button>
        </header>
        <div className="max-h-40 overflow-y-auto px-3 pb-2 text-sm">
          <Markdown>{draft.body}</Markdown>
        </div>
      </div>

      <p className="flex items-start gap-1.5 text-sm">
        <span
          className={clsx(
            "mt-px shrink-0 rounded px-1.5 py-px text-2xs font-semibold uppercase tracking-wide",
            outcome.kind === "probable" ? "bg-accent/15 text-accent" : "bg-warning/15 text-warning",
          )}
        >
          {outcome.kind === "probable" ? `Probable · ${outcome.confidence}%` : "Orphaned"}
        </span>
        <span className="text-muted">{waiting.reason}</span>
      </p>

      {oldCode ? (
        <Code
          excerpt={oldCode}
          tone="old"
          label={
            <>
              Was: {draftLocation(draft).toLowerCase()} on{" "}
              <span className="font-mono">{shortHead(draft.headOid)}</span>
            </>
          }
        />
      ) : (
        <p className="text-xs text-muted">
          Was: the whole file, on <span className="font-mono">{shortHead(draft.headOid)}</span>.
        </p>
      )}

      {outcome.kind === "probable" &&
        (outcome.suggestion.code ? (
          <Code
            excerpt={outcome.suggestion.code}
            tone="new"
            label={
              <>
                Suggested: {placeText(outcome.suggestion).toLowerCase()} on{" "}
                <span className="font-mono">{shortHead(pinnedHead)}</span>
                {outcome.suggestion.path !== draft.path && (
                  <>
                    {" "}
                    in <span className="font-mono">{outcome.suggestion.path}</span>
                  </>
                )}
                {outcome.suggestion.outsideDiff && (
                  <span className="text-warning"> · outside the diff: posts as a file comment</span>
                )}
              </>
            }
          />
        ) : (
          <p className="text-xs text-muted">
            Suggested: the whole file <span className="font-mono">{outcome.suggestion.path}</span>{" "}
            on <span className="font-mono">{shortHead(pinnedHead)}</span>.
          </p>
        ))}
    </article>
  );
}

/** A few numbered lines, the commented (or suggested) ones highlighted. */
function Code({
  excerpt,
  tone,
  label,
}: {
  excerpt: CodeExcerpt;
  tone: "old" | "new";
  label: ReactNode;
}) {
  return (
    <figure>
      <figcaption className="mb-1 text-xs text-muted">
        {label}
        {excerpt.side === "LEFT" && " (old side)"}
      </figcaption>
      <pre className="selectable overflow-x-auto rounded border border-separator bg-surface py-1 font-mono text-[11px] leading-4">
        {excerpt.lines.map((line) => (
          <div
            key={line.number}
            className={clsx(
              "flex min-w-max",
              line.commented && (tone === "old" ? "bg-warning/15" : "bg-accent/15"),
            )}
          >
            <span className="w-10 shrink-0 select-none pr-2 text-right text-subtle">
              {line.number}
            </span>
            <span className="whitespace-pre pr-3">{line.text || " "}</span>
          </div>
        ))}
      </pre>
    </figure>
  );
}

/**
 * Move…: the diff picks the place (see `useComments`); this also takes one typed in: a file of
 * the pinned revision's diff, a side, and lines (empty for the whole file).
 */
function MovePicker({
  pr,
  waiting,
  busy,
  onMove,
  onCancel,
}: {
  pr: FollowedPr;
  waiting: TriageDraft;
  busy: boolean;
  onMove: (path: string, target: DraftTarget) => void;
  onCancel: () => void;
}) {
  const suggestion = waiting.outcome.kind === "probable" ? waiting.outcome.suggestion : null;
  const from = suggestion ?? {
    path: waiting.draft.path,
    side: waiting.draft.side,
    startLine: waiting.draft.startLine,
    endLine: waiting.draft.endLine,
  };
  const [paths, setPaths] = useState<string[] | null>(null);
  const [path, setPath] = useState(from.path);
  const [side, setSide] = useState<DiffSide>(from.side ?? "RIGHT");
  const [lines, setLines] = useState(
    from.startLine === null
      ? ""
      : from.startLine === from.endLine
        ? String(from.startLine)
        : `${from.startLine}-${from.endLine}`,
  );
  const [error, setError] = useState<string | null>(null);

  const pinned = pr.pinnedRevision;
  useEffect(() => {
    let cancelled = false;
    core
      .diffRevision(pr.repositoryId, {
        head: pinned.headOid,
        base: pinned.baseOid,
        mergeBase: pinned.mergeBaseOid,
      })
      .then(
        (view) => !cancelled && setPaths(view.files.map((file) => file.path)),
        () => !cancelled && setPaths([]),
      );
    return () => {
      cancelled = true;
    };
  }, [pr.repositoryId, pinned.headOid, pinned.baseOid, pinned.mergeBaseOid]);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    setError(null);
    if (!lines.trim()) {
      onMove(path, { kind: "file" });
      return;
    }
    const range = parseLines(lines);
    if (!range) {
      setError("Lines are a number or a range, like 24 or 24-26 (empty for the whole file).");
      return;
    }
    onMove(path, { kind: "lines", side, start: range.start, end: range.end });
  };

  const options = paths && !paths.includes(path) ? [path, ...paths] : (paths ?? [path]);
  return (
    <form
      onSubmit={submit}
      className="mt-3 space-y-2 rounded-md border border-accent/50 bg-accent/[0.06] p-2.5 text-xs"
    >
      <p className="font-medium text-fg">
        Pick the new place in the diff on{" "}
        <span className="font-mono">{shortHead(pinned.headOid)}</span>
      </p>
      <p className="text-muted">
        Click <Kbd>+</Kbd> beside a line, drag over lines for a range, or use a file's comment
        button for the whole file. <Kbd>Esc</Kbd> cancels. Or type it:
      </p>
      <div className="flex flex-wrap items-center gap-1.5">
        <select
          aria-label="File"
          value={path}
          onChange={(change) => setPath(change.target.value)}
          className="min-w-0 max-w-full flex-1 rounded border border-separator bg-window px-1 py-0.5 font-mono"
        >
          {options.map((option) => (
            <option key={option} value={option}>
              {option}
            </option>
          ))}
        </select>
        <select
          aria-label="Side"
          value={side}
          onChange={(change) => setSide(change.target.value as DiffSide)}
          className="rounded border border-separator bg-window px-1 py-0.5"
        >
          <option value="RIGHT">New</option>
          <option value="LEFT">Old</option>
        </select>
        <input
          aria-label="Lines"
          value={lines}
          onChange={(change) => setLines(change.target.value)}
          placeholder="24 or 24-26"
          className="w-24 rounded border border-separator bg-window px-1.5 py-0.5 font-mono"
        />
        <Button type="submit" disabled={busy} className="h-6 px-2 text-xs">
          Move here
        </Button>
        <Button onClick={onCancel} className="h-6 px-2 text-xs">
          Cancel
        </Button>
      </div>
      {error && <p className="text-danger">{error}</p>}
      <p className="text-subtle">Only the place changes; the draft's text stays as written.</p>
    </form>
  );
}

function isEditable(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
  );
}

function within(target: EventTarget | null, selector: string): boolean {
  return target instanceof Element && target.closest(selector) !== null;
}
