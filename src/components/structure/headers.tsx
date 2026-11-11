/**
 * The rows the top-to-bottom view adds to the diff viewer's: layer headers (the pinned one is the
 * breadcrumb of the node in view), module headers, and node labels inside a file's card.
 */
import { CheckIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { memo } from "react";
import type { AppliedState, StructureLayer } from "../../lib/core";
import type { Progress } from "../diff/review";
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
 */
export function LayerHeader({
  layer,
  total,
  files,
  hunks,
  pinned,
  crumb,
}: {
  layer: StructureLayer | undefined;
  total: number;
  files: number;
  hunks: Progress | undefined;
  pinned: boolean;
  crumb: Crumb | null;
}) {
  if (!layer) return null;
  const done = !!hunks && hunks.total > 0 && hunks.applied === hunks.total;
  return (
    <div className="bg-window px-4 pt-2" style={{ height: LAYER_ROW_HEIGHT }}>
      <div
        className={clsx(
          "flex h-8 items-center gap-2 rounded-md border border-accent/25 bg-accent/[0.08] px-3",
          pinned && "shadow-[0_2px_4px_rgb(0_0_0/0.06)]",
        )}
        title={layerTitle(layer)}
      >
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
        </span>
      </div>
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

/**
 * A node's label inside its file's card, before its hunks: kind, symbol, the cycle it's in, the
 * wrong-direction flag, and its lines.
 */
export const NodeLabel = memo(function NodeLabel({
  index,
  entry,
  state,
  focused,
  facts,
  onFocus,
  onJump,
}: {
  index: number;
  entry: StreamNode;
  state: AppliedState | null;
  focused: boolean;
  facts: NodeFacts;
  onFocus: (node: number) => void;
  onJump: (node: number) => void;
}) {
  const { node } = entry;
  const { wrongLayers, cycleNames, sharedWith } = facts;
  const span = node.span;
  return (
    <div className="px-4" style={{ height: NODE_ROW_HEIGHT }}>
      <div className="h-full border-x border-separator">
        <div
          className={clsx(
            "flex h-full items-center gap-2 border-t border-separator/70 pl-3 pr-2",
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
