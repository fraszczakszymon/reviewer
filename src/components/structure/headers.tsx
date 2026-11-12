/**
 * The rows the Guided view adds to the diff viewer's: section headers (the pinned one is the
 * breadcrumb of the node in view), module headers, and node labels inside a file's card.
 */
import { CheckIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { memo } from "react";
import type { AppliedState, StructureSection } from "../../lib/core";
import { ChevronIcon } from "../diff/icons";
import type { Progress } from "../diff/review";
import { ApplyToggle } from "../diff/rows";
import { LookClosely } from "../ordering/notes";
import { focusRing } from "../ui";
import { MODULE_ROW_HEIGHT, NODE_ROW_HEIGHT, SECTION_ROW_HEIGHT, type StreamNode } from "./model";
import { CycleBadge, KindIcon, SECTION_KIND_LABEL, isDeleted, kindLabel, nodeName } from "./nodes";

/** Where the reader is within a section: `payroll › ShiftCalculator.compute`. */
export interface Crumb {
  module: string;
  node: string;
}

/** What each kind of section is, for its header's tooltip. */
const SECTION_HINT: Record<StructureSection["kind"], string> = {
  intro: "Docs that come with the change: read them first.",
  concepts: "Changed code much of the rest of the PR uses, in dependency order.",
  thread: "An entry point and the changed code it uses.",
  adoption: "Changes in several places that pick up the same thing: review them as one batch.",
  removal: "Deleted code that belonged together, then the places that dropped it.",
  composition: "One step composing the threads before it (a page, a DI container).",
  resources: "Whole files without code dependencies.",
  file_level: "Files whose only change is module-level (imports, constants).",
  tests: "Tests without one clear subject.",
  noise: "Generated and noise files.",
};

/**
 * "Thread · get_employment_status", its files and hunks applied. Pinned while its files scroll
 * by, it reads as the breadcrumb of the node in view: `Thread · get_status · payroll › compute`.
 *
 * Like a file header, it leads with a chevron that collapses the section to just this bar (a
 * fully applied section starts collapsed) and ends with an eye that applies or un-applies every
 * change in it at once.
 */
export function SectionHeader({
  section,
  files,
  hunks,
  pinned,
  crumb,
  collapsed,
  onToggleCollapsed,
  applied,
  onToggleApplied,
}: {
  section: StructureSection | undefined;
  files: number;
  hunks: Progress | undefined;
  pinned: boolean;
  crumb: Crumb | null;
  collapsed: boolean;
  onToggleCollapsed: () => void;
  /** The section's applied state; null when the diff isn't a review. */
  applied: AppliedState | null;
  onToggleApplied: () => void;
}) {
  if (!section) return null;
  const done = !!hunks && hunks.total > 0 && hunks.applied === hunks.total;
  const aside = ["resources", "file_level", "tests", "noise"].includes(section.kind);
  const kind = SECTION_KIND_LABEL[section.kind];
  const named = section.name !== kind && section.name !== "Intro" && section.name !== "New concepts";
  return (
    <div className="relative bg-window px-4 pt-2" style={{ height: SECTION_ROW_HEIGHT }}>
      <div
        className={clsx(
          "flex h-8 items-center gap-2 rounded-md border px-3",
          aside ? "border-separator bg-fg/[0.04]" : "border-accent/25 bg-accent/[0.08]",
          pinned && "shadow-[0_2px_4px_rgb(0_0_0/0.06)]",
        )}
        title={SECTION_HINT[section.kind]}
      >
        <button
          type="button"
          aria-label={collapsed ? "Expand section" : "Collapse section"}
          aria-expanded={!collapsed}
          title={collapsed ? "Expand section" : "Collapse section"}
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
          <span
            className={clsx(
              "shrink-0 text-xs font-semibold",
              aside ? "text-muted" : "text-accent",
            )}
          >
            {kind}
          </span>
          {named && (
            <>
              <span className="text-subtle">·</span>
              <span className="min-w-0 shrink truncate font-mono text-sm font-semibold">
                {section.name}
              </span>
            </>
          )}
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
          {applied && (
            <span className="-mr-2">
              <ApplyToggle
                state={applied}
                scope="section"
                onToggle={onToggleApplied}
                title={`${
                  applied === "applied"
                    ? "Un-apply every change in this section"
                    : applied === "partiallyApplied"
                      ? "Apply the rest of this section's changes"
                      : "Apply every change in this section"
                } (${files} ${files === 1 ? "file" : "files"})`}
              />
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
}

export type NodeLlmAction = "showExplanation";

/**
 * A node's label inside its file's card, before its hunks: kind, symbol, the cycle it's in, the
 * wrong-direction flag, the ordering run's look-closely flag, and its lines.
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
  const { cycleNames, sharedWith } = facts;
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
          {node.test && (
            <span className="shrink-0 rounded bg-fg/[0.06] px-1 text-2xs font-medium text-muted">
              test
            </span>
          )}
          {isDeleted(node) && (
            <span className="shrink-0 rounded bg-danger/10 px-1 text-2xs font-medium text-danger">
              removed
            </span>
          )}
          {cycleNames.length > 0 && <CycleBadge names={cycleNames} />}
          {entry.also.length > 0 && (
            <span
              className="min-w-0 shrink truncate text-xs text-subtle"
              title={`Their changes are in the hunks below, so they're read here and not again:\n${entry.also
                .map((other) => nodeName(other))
                .join("\n")}`}
            >
              also{" "}
              <span className="font-mono">
                {entry.also.map((other) => nodeName(other)).join(", ")}
              </span>
            </span>
          )}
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
