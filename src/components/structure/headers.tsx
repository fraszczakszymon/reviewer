/**
 * The rows the top-to-bottom view adds to the diff viewer's: layer headers (the pinned one is the
 * breadcrumb of the node in view), module headers, and node labels inside a file's card.
 */
import { CheckIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { memo, useEffect, useState } from "react";
import type { AppliedState, OrderingLayer, StructureLayer } from "../../lib/core";
import { ChevronIcon } from "../diff/icons";
import type { Progress } from "../diff/review";
import { ApplyToggle } from "../diff/rows";
import { LookClosely } from "../ordering/notes";
import { focusRing } from "../ui";
import { layerTitle } from "./DepthRail";
import { LAYER_ROW_HEIGHT, MODULE_ROW_HEIGHT, NODE_ROW_HEIGHT, type StreamNode } from "./model";
import { CycleBadge, KindIcon, WrongDirectionFlag, kindLabel, nodeName } from "./nodes";

/** Where the reader is within a layer: `payroll › ShiftCalculator.compute`. */
export interface Crumb {
  module: string;
  node: string;
}

/**
 * "Layer 2/4 · application", its files and hunks applied. Pinned while its files scroll by, it
 * reads as the breadcrumb of the node in view: `Layer 2/4 · application · payroll › compute`.
 *
 * Like a file header, it leads with a chevron that collapses the layer to just this bar (a fully
 * applied layer starts collapsed) and ends with an eye that applies or un-applies every change in
 * it at once.
 *
 * In LLM order (tickets 26–28) the layer is one the ordering run formed: a ✦ button opens its
 * narrative and transition note under the bar, so they stay at hand while the layer scrolls by.
 */
export function LayerHeader({
  layer,
  total,
  files,
  hunks,
  pinned,
  crumb,
  notes,
  ask,
  collapsed,
  onToggleCollapsed,
  applied,
  onToggleApplied,
}: {
  layer: StructureLayer | undefined;
  total: number;
  files: number;
  hunks: Progress | undefined;
  pinned: boolean;
  crumb: Crumb | null;
  collapsed: boolean;
  onToggleCollapsed: () => void;
  /** The layer's applied state; null when the diff isn't a review. */
  applied: AppliedState | null;
  onToggleApplied: () => void;
  /** The ordering layer it shows, in LLM order. */
  notes?: OrderingLayer | null;
  /** Ask about the layer (LLM order); `disabled` says why it can't be used now. */
  ask?: { disabled: string | null; onClick: () => void } | null;
}) {
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open]);
  if (!layer) return null;
  const done = !!hunks && hunks.total > 0 && hunks.applied === hunks.total;
  const hasNotes = !!notes && (!!notes.narrative || !!notes.transition);
  const aside = notes?.kind === "unplaced" || notes?.kind === "noise";
  return (
    <div className="relative bg-window px-4 pt-2" style={{ height: LAYER_ROW_HEIGHT }}>
      <div
        className={clsx(
          "flex h-8 items-center gap-2 rounded-md border px-3",
          aside ? "border-separator bg-fg/[0.04]" : "border-accent/25 bg-accent/[0.08]",
          pinned && "shadow-[0_2px_4px_rgb(0_0_0/0.06)]",
        )}
        title={layerTitle(layer)}
      >
        <button
          type="button"
          aria-label={collapsed ? "Expand layer" : "Collapse layer"}
          aria-expanded={!collapsed}
          title={collapsed ? "Expand layer" : "Collapse layer"}
          className={clsx(
            "-ml-2 inline-flex h-6 w-6 shrink-0 items-center justify-center rounded text-muted hover:bg-fg/10",
            focusRing,
          )}
          onClick={(event) => {
            event.stopPropagation();
            onToggleCollapsed();
          }}
        >
          <ChevronIcon className={clsx("transition-transform", !collapsed && "rotate-90")} />
        </button>
        <nav
          aria-label={pinned ? "You are here" : undefined}
          className="flex min-w-0 flex-1 items-center gap-2"
        >
          <span className="shrink-0 text-xs font-semibold tabular-nums text-accent">
            Layer {layer.number}/{total}
          </span>
          <span className="text-subtle">·</span>
          <span className="min-w-0 shrink truncate text-sm font-semibold">{layer.name}</span>
          {crumb && (
            <>
              <span className="text-subtle">·</span>
              <span className="min-w-0 max-w-[40%] shrink-[2] truncate text-sm text-muted">
                {crumb.module}
              </span>
              <span className="text-subtle">›</span>
              <span className="min-w-0 shrink truncate font-mono text-xs font-medium">
                {crumb.node}
              </span>
            </>
          )}
        </nav>
        <span className="flex shrink-0 items-center gap-2 text-xs tabular-nums text-muted">
          <span>
            {files} {files === 1 ? "file" : "files"}
          </span>
          {hunks && (
            <span className={clsx(done && "text-success")}>
              {hunks.applied}/{hunks.total} hunks
            </span>
          )}
          {hasNotes && (
            <button
              type="button"
              aria-expanded={open}
              title={open ? "Hide the narrative" : "The layer's narrative and where it leads"}
              className={clsx(
                "inline-flex h-5 items-center gap-1 rounded px-1.5 font-medium text-accent hover:bg-accent/15",
                open && "bg-accent/15",
                focusRing,
              )}
              onClick={() => setOpen(!open)}
            >
              <span aria-hidden="true">✦</span>
              Narrative
            </button>
          )}
          {ask && (
            <button
              type="button"
              disabled={ask.disabled !== null}
              title={ask.disabled ?? "Ask about this layer (continues the ordering run's conversation)"}
              className={clsx(
                "inline-flex h-5 items-center gap-1 rounded px-1.5 font-medium text-accent hover:bg-accent/15 disabled:text-subtle disabled:hover:bg-transparent",
                focusRing,
              )}
              onClick={() => {
                setOpen(false);
                ask.onClick();
              }}
            >
              <span aria-hidden="true">✦</span>
              Ask
            </button>
          )}
          {applied && (
            <span className="-mr-2">
              <ApplyToggle
                state={applied}
                scope="layer"
                onToggle={onToggleApplied}
                title={`${
                  applied === "applied"
                    ? "Un-apply every change in this layer"
                    : applied === "partiallyApplied"
                      ? "Apply the rest of this layer's changes"
                      : "Apply every change in this layer"
                } (${files} ${files === 1 ? "file" : "files"})`}
              />
            </span>
          )}
        </span>
      </div>
      {open && notes && (
        <div className="absolute left-4 right-4 top-[42px] z-20 rounded-md border border-accent/20 bg-raised px-3 py-2 text-sm shadow-[0_8px_24px_rgb(0_0_0/0.14)]">
          {notes.narrative && <p className="selectable whitespace-pre-line">{notes.narrative}</p>}
          {notes.transition && (
            <p className="selectable mt-1.5 text-muted">
              <span aria-hidden="true" className="mr-1 text-accent">
                ↳
              </span>
              {notes.transition}
            </p>
          )}
        </div>
      )}
    </div>
  );
}

export function ModuleHeader({ name }: { name: string }) {
  return (
    <div className="flex items-end px-5 pb-1" style={{ height: MODULE_ROW_HEIGHT }}>
      <span className="truncate font-mono text-xs font-medium text-muted">{name}</span>
    </div>
  );
}

/** What a node's label says beyond the node itself (worked out once per structure). */
export interface NodeFacts {
  /** Layers its wrong-direction dependencies sit in. */
  wrongLayers: string[];
  /** The other nodes of its cycle; empty when it's in none. */
  cycleNames: string[];
  /** The name of the node whose hunk shows its change, when it has none of its own. */
  sharedWith: string | null;
}

/** What an ordering run adds to a node's label (tickets 27, 29). */
export interface NodeLlm {
  /** "Look closely", with its reason. */
  flag: string | null;
  /** It has an explanation the reviewer dismissed (a ✦ brings it back). */
  hiddenExplanation: boolean;
  /** Why Ask can't be used now; null when it can; undefined for no Ask at all. */
  askDisabled?: string | null;
}

export type NodeLlmAction = "ask" | "showExplanation";

/**
 * A node's label inside its file's card, before its hunks: kind, symbol, the cycle it's in, the
 * wrong-direction flag, the ordering run's look-closely flag and Ask, and its lines.
 */
export const NodeLabel = memo(function NodeLabel({
  index,
  entry,
  state,
  focused,
  facts,
  onFocus,
  onJump,
  llm,
  onLlm,
}: {
  index: number;
  entry: StreamNode;
  state: AppliedState | null;
  focused: boolean;
  facts: NodeFacts;
  onFocus: (node: number) => void;
  onJump: (node: number) => void;
  llm?: NodeLlm | null;
  onLlm?: (node: number, action: NodeLlmAction) => void;
}) {
  const { node } = entry;
  const { wrongLayers, cycleNames, sharedWith } = facts;
  const span = node.span;
  return (
    <div className="px-4" style={{ height: NODE_ROW_HEIGHT }}>
      <div className="h-full border-x border-separator">
        <div
          className={clsx(
            "group flex h-full items-center gap-2 border-t border-separator/70 pl-3 pr-2",
            focused
              ? "bg-accent/10 shadow-[inset_2px_0_0_rgb(var(--accent))]"
              : "bg-surface",
          )}
          onClick={() => onFocus(index)}
        >
          <KindIcon kind={node.kind} />
          <span
            className={clsx(
              "min-w-0 truncate font-mono text-xs font-semibold",
              state === "applied" ? "text-muted" : "text-fg",
            )}
            title={node.symbol ?? node.path}
          >
            {nodeName(node)}
          </span>
          <span className="shrink-0 text-2xs text-subtle">{kindLabel(node.kind)}</span>
          {cycleNames.length > 0 && <CycleBadge names={cycleNames} />}
          {node.wrong_direction && <WrongDirectionFlag layers={wrongLayers} />}
          {llm?.flag && <LookClosely reason={llm.flag} className="max-w-[45%] shrink" />}
          {entry.stacked ? (
            <span
              className="min-w-0 truncate text-xs text-subtle"
              title={`Its change is in the hunk below, shown once under ${sharedWith ?? "the node above"}`}
            >
              shares the hunk below
            </span>
          ) : sharedWith !== null ? (
            <button
              type="button"
              className="min-w-0 truncate text-xs text-subtle hover:text-accent"
              title="Its change is in a hunk shown with another node"
              onClick={(event) => {
                event.stopPropagation();
                if (entry.sharedWith !== null) onJump(entry.sharedWith);
              }}
            >
              shown with <span className="font-mono">{sharedWith}</span> above
            </button>
          ) : (
            entry.hunks.length === 0 && (
              <span className="min-w-0 truncate text-xs text-subtle">no changes shown here</span>
            )
          )}
          <span className="ml-auto flex shrink-0 items-center gap-1.5 pl-2">
            {llm?.hiddenExplanation && (
              <button
                type="button"
                title="Show the explanation you dismissed"
                aria-label="Show the explanation"
                className={clsx("rounded px-1 text-xs text-accent hover:bg-accent/10", focusRing)}
                onClick={(event) => {
                  event.stopPropagation();
                  onLlm?.(index, "showExplanation");
                }}
              >
                ✦
              </button>
            )}
            {llm && llm.askDisabled !== undefined && (
              <button
                type="button"
                disabled={llm.askDisabled !== null}
                title={
                  llm.askDisabled ??
                  "Ask about this change (continues the ordering run's conversation)"
                }
                className={clsx(
                  "inline-flex h-5 items-center gap-1 rounded px-1.5 text-xs font-medium text-accent hover:bg-accent/10 disabled:text-subtle",
                  "opacity-0 focus-visible:opacity-100 group-hover:opacity-100",
                  focusRing,
                )}
                onClick={(event) => {
                  event.stopPropagation();
                  onLlm?.(index, "ask");
                }}
              >
                <span aria-hidden="true">✦</span>
                Ask
              </button>
            )}
            {span && (
              <span
                className="font-mono text-2xs tabular-nums text-subtle"
                title={span.side === "old" ? "Lines before the change (deleted)" : "Lines"}
              >
                {span.side === "old" ? "was " : ""}
                {span.start === span.end ? `L${span.start}` : `L${span.start}–${span.end}`}
              </span>
            )}
            {state === "applied" && <CheckIcon size={12} className="text-success" />}
          </span>
        </div>
      </div>
    </div>
  );
});
