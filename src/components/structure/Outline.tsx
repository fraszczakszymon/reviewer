/**
 * The Guided view's outline, in the file tree's place (spec: Viewer behaviour › outline; user
 * stories 156–157, 207): the flow's sections in reading order, each with its progress and its
 * steps as compact rows. Long sections collapse to a count.
 *
 * Resting on a step (or focusing it) tints what it uses (blue) and what uses it (green) and dims
 * the rest, with counts on collapsed sections; no lines are drawn. The line at the top says how
 * to read the colours, and what the step under the pointer uses and is used by. The panel at the
 * bottom lists the uses and used-by of the step being read (the one in view), each a jump link.
 *
 * Hovering never moves anything (story 207): the top line and the bottom panel keep their height,
 * the panel follows the step in view rather than the pointer, and the list only scrolls to the
 * step in view while the pointer is outside it.
 */
import { CheckIcon } from "@primer/octicons-react";
import clsx from "clsx";
import { memo, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { AppliedState, NodeLink, StructureSection } from "../../lib/core";
import type { Progress } from "../diff/review";
import { focusRing } from "../ui";
import type { StreamLayout } from "./model";
import {
  KindIcon,
  SECTION_HINT,
  SECTION_KIND_LABEL,
  baseName,
  isDeleted,
  kindLabel,
  nodeName,
  viaText,
} from "./nodes";

/** What an ordering run says about a node, for its row (tickets 27–28). */
export interface RailNote {
  /** "Look closely", with its reason. */
  flag: string | null;
  explanation: string | null;
}

/** Sections with more steps start collapsed (unless the reader is in them). */
const LONG_SECTION = 12;
/** How long the pointer rests on a step before its links show; then they follow it at once. */
const HOVER_DELAY = 300;

/** The tints of the two relations, on rows and in the legend. */
const USES_TINT = "bg-accent/15";
const USED_BY_TINT = "bg-success/15";

/** A section's label: its kind, and its name when it has one of its own. */
export function sectionLabel(section: StructureSection): string {
  const kind = SECTION_KIND_LABEL[section.kind];
  return section.name === kind || section.name === "Intro" || section.name === "New concepts"
    ? kind
    : `${kind} · ${section.name}`;
}

type Relation = "uses" | "usedBy";

export const Outline = memo(function Outline({
  layout,
  sections,
  nodeStates,
  sectionProgress,
  activeNode,
  onSelectNode,
  onSelectSection,
  notes,
}: {
  layout: StreamLayout;
  sections: StructureSection[];
  /** Per stream node: applied, partially or not; null when the diff isn't a review. */
  nodeStates: AppliedState[] | null;
  /** Per section: change blocks applied of total. */
  sectionProgress: Progress[] | null;
  /** The node at the top of the stream ("you are here"). */
  activeNode: number;
  onSelectNode: (node: number) => void;
  onSelectSection: (section: number) => void;
  /** The ordering run's notes per stream node; null without an ordering. */
  notes: (RailNote | null)[] | null;
}) {
  const { nodes, nodeIndex } = layout;
  /** Stream nodes per section, in reading order. */
  const steps = useMemo(() => {
    const out: number[][] = sections.map(() => []);
    nodes.forEach((entry, index) => out[entry.section]?.push(index));
    return out;
  }, [nodes, sections]);
  /** Per stream node: its 1-based step number within its section. */
  const stepNumber = useMemo(() => {
    const out = new Array<number>(nodes.length);
    for (const list of steps) list.forEach((node, position) => (out[node] = position + 1));
    return out;
  }, [nodes, steps]);

  const [hovered, setHovered] = useState<number | null>(null);
  // The first step the pointer rests on shows its links after HOVER_DELAY (passing over the
  // outline doesn't flash it); while they show, the next step's replace them at once.
  const hoverTimer = useRef<number | undefined>(undefined);
  const hoverRow = (index: number) => {
    window.clearTimeout(hoverTimer.current);
    if (hovered !== null) setHovered(index);
    else hoverTimer.current = window.setTimeout(() => setHovered(index), HOVER_DELAY);
  };
  const endHover = () => {
    window.clearTimeout(hoverTimer.current);
    setHovered(null);
  };
  useEffect(() => () => window.clearTimeout(hoverTimer.current), []);
  /** Sections the reader opened or closed by hand (the rest follow LONG_SECTION). */
  const [toggled, setToggled] = useState<Map<number, boolean>>(new Map());
  const activeSection = nodes[activeNode]?.section ?? -1;
  // A long section opens while it's being read. That follows the reading only while the pointer
  // is outside the outline: a jump from a row mustn't fold the section above it away.
  const pointerInside = useRef(false);
  const [readSection, setReadSection] = useState(activeSection);
  useEffect(() => {
    if (!pointerInside.current) setReadSection(activeSection);
  }, [activeSection]);
  const isOpen = (section: number) =>
    toggled.get(section) ??
    ((steps[section]?.length ?? 0) <= LONG_SECTION || section === readSection);

  // What the step under the pointer uses, and what uses it.
  const relation = useMemo(() => {
    const out = new Map<number, Relation>();
    if (hovered === null) return out;
    const node = nodes[hovered]?.node;
    if (!node) return out;
    for (const link of node.used_by) {
      const index = nodeIndex.get(link.node);
      if (index !== undefined) out.set(index, "usedBy");
    }
    for (const link of node.depends_on) {
      const index = nodeIndex.get(link.node);
      if (index !== undefined) out.set(index, "uses");
    }
    return out;
  }, [hovered, nodes, nodeIndex]);

  // Keep the step in view visible in the outline, unless the pointer is in it (the reader is
  // looking at something there). Only the list scrolls, never anything around it.
  const listRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const list = listRef.current;
    const row = list?.querySelector<HTMLElement>(`[data-node="${activeNode}"]`);
    if (!list || !row || pointerInside.current) return;
    const box = list.getBoundingClientRect();
    const at = row.getBoundingClientRect();
    if (at.top < box.top) list.scrollTop -= box.top - at.top + 4;
    else if (at.bottom > box.bottom) list.scrollTop += at.bottom - box.bottom + 4;
  }, [activeNode, readSection]);

  const inspected = hovered !== null ? nodes[hovered] : undefined;
  const inspectedLinks = useMemo(() => {
    let uses = 0;
    let usedBy = 0;
    for (const kind of relation.values()) {
      if (kind === "uses") uses++;
      else usedBy++;
    }
    return { uses, usedBy };
  }, [relation]);

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {/* How to read the colours; the step under the pointer's links. One line, always there. */}
      <div className="flex h-7 shrink-0 items-center gap-1.5 border-b border-separator px-3 text-2xs">
        {inspected ? (
          <>
            <span className="min-w-0 truncate font-mono text-xs font-medium">
              {nodeName(inspected.node)}
            </span>
            <span className="ml-auto flex shrink-0 gap-1">
              <LegendChip tint={USES_TINT} tone="text-accent" title="Changed code it uses">
                uses {inspectedLinks.uses}
              </LegendChip>
              <LegendChip tint={USED_BY_TINT} tone="text-success" title="Changed code that uses it">
                used by {inspectedLinks.usedBy}
              </LegendChip>
            </span>
          </>
        ) : (
          <>
            <span className="min-w-0 truncate font-semibold text-muted">Reading order</span>
            <span
              className="ml-auto flex shrink-0 gap-1"
              title="Rest the pointer on a step: what it uses turns blue, what uses it green"
            >
              <LegendChip tint={USES_TINT} tone="text-accent">
                uses
              </LegendChip>
              <LegendChip tint={USED_BY_TINT} tone="text-success">
                used by
              </LegendChip>
            </span>
          </>
        )}
      </div>
      <div
        ref={listRef}
        className="min-h-0 flex-1 overflow-y-auto py-1"
        onMouseEnter={() => {
          pointerInside.current = true;
        }}
        onMouseLeave={() => {
          pointerInside.current = false;
          endHover();
          setReadSection(activeSection);
        }}
      >
        {sections.map((section, s) => {
          const list = steps[s] ?? [];
          // Its steps were all read earlier (a hunk shows once): nothing to list.
          if (list.length === 0) return null;
          const open = isOpen(s);
          const progress = sectionProgress?.[s];
          const done = !!progress && progress.total > 0 && progress.applied === progress.total;
          const related = hovered === null ? null : countRelated(list, relation);
          const here = s === activeSection;
          return (
            <section key={section.id} aria-label={sectionLabel(section)} className="px-1.5 pb-1">
              <div
                className={clsx(
                  "group flex items-center gap-1.5 rounded px-1.5 py-1",
                  here ? "bg-accent/10" : "hover:bg-fg/[0.05]",
                  hovered !== null && !related && "opacity-40",
                )}
              >
                <button
                  type="button"
                  aria-expanded={open}
                  aria-label={open ? "Collapse" : `Show ${list.length} steps`}
                  onClick={() =>
                    setToggled((current) => new Map(current).set(s, !open))
                  }
                  className={clsx("w-3 shrink-0 text-2xs text-subtle", focusRing)}
                >
                  {open ? "▾" : "▸"}
                </button>
                <button
                  type="button"
                  onClick={() => onSelectSection(s)}
                  title={`${sectionLabel(section)}\n${SECTION_HINT[section.kind]}\nClick to go to it`}
                  className={clsx(
                    "min-w-0 flex-1 truncate text-left text-xs font-semibold",
                    focusRing,
                  )}
                >
                  <span className={clsx(done ? "text-success" : "text-fg")}>
                    {SECTION_KIND_LABEL[section.kind]}
                  </span>
                  {sectionLabel(section) !== SECTION_KIND_LABEL[section.kind] && (
                    <span className="font-mono font-medium text-muted"> {section.name}</span>
                  )}
                </button>
                {related ? (
                  <span className="shrink-0 text-2xs tabular-nums text-subtle">
                    {related.uses > 0 && (
                      <span className="text-accent">uses {related.uses}</span>
                    )}
                    {related.uses > 0 && related.usedBy > 0 && " · "}
                    {related.usedBy > 0 && (
                      <span className="text-success">used by {related.usedBy}</span>
                    )}
                  </span>
                ) : (
                  <span className="shrink-0 text-2xs tabular-nums text-subtle">{list.length}</span>
                )}
              </div>
              {progress && progress.total > 0 && (
                <div className="mx-1.5 mb-0.5 h-0.5 overflow-hidden rounded-full bg-fg/10">
                  <div
                    className={clsx("h-full", done ? "bg-success" : "bg-accent/70")}
                    style={{ width: `${(progress.applied / progress.total) * 100}%` }}
                  />
                </div>
              )}
              {open &&
                list.map((index) => {
                  const entry = nodes[index];
                  const node = entry.node;
                  const state = nodeStates?.[index] ?? null;
                  const kind = relation.get(index);
                  const note = notes?.[index] ?? null;
                  return (
                    <button
                      key={node.id}
                      type="button"
                      data-node={index}
                      onClick={() => onSelectNode(index)}
                      onMouseEnter={() => hoverRow(index)}
                      onFocus={() => setHovered(index)}
                      onBlur={endHover}
                      title={[
                        `${kindLabel(node.kind)} ${nodeName(node)}`,
                        node.path,
                        note?.flag ? `⚠ Look closely: ${note.flag}` : null,
                        note?.explanation ?? null,
                      ]
                        .filter(Boolean)
                        .join("\n")}
                      className={clsx(
                        "flex w-full items-center gap-1.5 rounded py-px pl-5 pr-1.5 text-left text-xs",
                        focusRing,
                        index === activeNode && "shadow-[inset_2px_0_0_rgb(var(--accent))]",
                        index === hovered
                          ? "bg-fg/10"
                          : kind === "uses"
                            ? USES_TINT
                            : kind === "usedBy"
                              ? USED_BY_TINT
                              : hovered !== null
                                ? "opacity-40"
                                : "hover:bg-fg/[0.05]",
                      )}
                    >
                      <KindIcon kind={node.kind} />
                      <span
                        className={clsx(
                          "min-w-0 truncate font-mono",
                          isDeleted(node) && "text-danger line-through",
                          node.test && "text-muted",
                          state === "applied" && "text-muted",
                        )}
                      >
                        {nodeName(node)}
                      </span>
                      {note?.flag && (
                        <span aria-hidden="true" className="shrink-0 text-danger">
                          ⚠
                        </span>
                      )}
                      <span className="ml-auto min-w-0 shrink truncate text-2xs text-subtle">
                        {node.symbol ? baseName(node.path) : ""}
                      </span>
                      {state === "applied" && (
                        <CheckIcon size={12} className="shrink-0 text-success" />
                      )}
                    </button>
                  );
                })}
            </section>
          );
        })}
      </div>
      {/* Always there and of one height, so nothing above it moves. */}
      <div className="h-[36%] min-h-[6rem] shrink-0 overflow-y-auto border-t border-separator px-2.5 py-2">
        {activeNode >= 0 && nodes[activeNode] && (
          <Neighbours
            node={activeNode}
            layout={layout}
            sections={sections}
            stepNumber={stepNumber}
            onSelectNode={onSelectNode}
          />
        )}
      </div>
    </div>
  );
});

function LegendChip({
  tint,
  tone,
  title,
  children,
}: {
  tint: string;
  tone: string;
  title?: string;
  children: ReactNode;
}) {
  return (
    <span title={title} className={clsx("rounded px-1.5 py-px font-medium tabular-nums", tint, tone)}>
      {children}
    </span>
  );
}

function countRelated(list: number[], relation: Map<number, Relation>) {
  let uses = 0;
  let usedBy = 0;
  for (const node of list) {
    const kind = relation.get(node);
    if (kind === "uses") uses++;
    else if (kind === "usedBy") usedBy++;
  }
  return uses + usedBy > 0 ? { uses, usedBy } : null;
}

/** Uses and Used by of the step being read, each with where it is in the flow and a jump link. */
function Neighbours({
  node,
  layout,
  sections,
  stepNumber,
  onSelectNode,
}: {
  node: number;
  layout: StreamLayout;
  sections: StructureSection[];
  stepNumber: number[];
  onSelectNode: (node: number) => void;
}) {
  const entry = layout.nodes[node];
  const list = (links: NodeLink[]) =>
    links
      .map((link) => ({ link, index: layout.nodeIndex.get(link.node) }))
      .filter((item): item is { link: NodeLink; index: number } => item.index !== undefined);
  const uses = list(entry.node.depends_on);
  const usedBy = list(entry.node.used_by);
  const group = (
    title: string,
    hint: string,
    tone: string,
    items: { link: NodeLink; index: number }[],
  ) => (
    <div>
      <h4 title={hint} className={clsx("text-2xs font-semibold uppercase tracking-wide", tone)}>
        {title} <span className="font-normal text-subtle">{items.length}</span>
      </h4>
      {items.length === 0 ? (
        <p className="text-2xs text-subtle">No changed code.</p>
      ) : (
        <ul>
          {items.map(({ link, index }) => {
            const other = layout.nodes[index];
            const section = sections[other.section];
            return (
              <li key={`${link.node}:${link.removed}`}>
                <button
                  type="button"
                  onClick={() => onSelectNode(index)}
                  title={[link.node, viaText(link)].filter(Boolean).join("\n")}
                  className={clsx(
                    "flex w-full items-baseline gap-1.5 rounded px-1 text-left text-xs hover:bg-fg/[0.06]",
                    focusRing,
                  )}
                >
                  <span
                    className={clsx(
                      "min-w-0 truncate font-mono",
                      link.removed && "text-danger line-through",
                    )}
                  >
                    {nodeName(other.node)}
                  </span>
                  {link.kind !== "reference" && (
                    <span className="shrink-0 text-2xs text-subtle">
                      {link.kind === "member" ? "member" : "inherits"}
                    </span>
                  )}
                  <span
                    className="ml-auto min-w-0 shrink truncate text-2xs text-subtle"
                    title={
                      section ? `Step ${stepNumber[index]} of ${sectionLabel(section)}` : undefined
                    }
                  >
                    {section ? sectionLabel(section) : ""}
                  </span>
                </button>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
  return (
    <div className="space-y-1.5">
      <p className="flex min-w-0 items-baseline gap-1.5" title={entry.node.path}>
        <span className="shrink-0 text-2xs font-semibold uppercase tracking-wide text-subtle">
          Reading
        </span>
        <span className="min-w-0 truncate font-mono text-xs font-medium">
          {nodeName(entry.node)}
        </span>
      </p>
      {group("Uses", "Changed code this step uses: read with it", "text-accent", uses)}
      {group("Used by", "Changed code that uses this step", "text-success", usedBy)}
    </div>
  );
}
