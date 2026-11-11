/**
 * The depth rail (spec: user stories 99–102, 105; Viewer behaviour; ticket 25): the layer
 * overview beside the top-to-bottom stream, in the file tree's place.
 *
 * - **Bands**: one per layer, in reading order, with its name, a progress bar of applied change
 *   blocks, and its nodes as chips grouped by module. A chip shows its node's kind, name, applied
 *   state (a check and dimmed once every block is applied) and the wrong-direction flag (⚠).
 * - **You are here**: the node at the top of the stream is ringed, with a marker in the rail's
 *   gutter, and its band is tinted. The rail scrolls on its own and keeps that node in view
 *   (unless the pointer is over the rail).
 * - **Hover** (or focus) a chip: a popover with the node's symbol, file, kind, its depends-on and
 *   used-by links (through unchanged code: "via X") and an excerpt of the ordering run's
 *   explanation (ticket 27); lines are drawn from the chip to its related chips, which light up
 *   while the rest dim.
 * - **Ordering run**: look-closely flags (a red ⚠) on chips, and in LLM order each band's
 *   narrative and transition note, clamped and expanded by a click.
 * - **Click** a chip or a popover link: the stream scrolls to that node.
 *
 * Chips are plain flowed buttons: a rail of a few hundred stays cheap to render, and only the
 * hovered chip's lines and the marker are measured.
 */
import { CheckIcon } from "@primer/octicons-react";
import clsx from "clsx";
import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import type { AppliedState, NodeLink, OrderingLayer, StructureLayer } from "../../lib/core";
import type { Progress } from "../diff/review";
import { Expandable, LookClosely } from "../ordering/notes";
import type { StreamLayout, StreamNode } from "./model";
import {
  CycleBadge,
  KindIcon,
  WrongDirectionFlag,
  baseName,
  cycleMates,
  kindLabel,
  nodeName,
  viaText,
  wrongDirectionLayers,
} from "./nodes";

/** Delay before a chip's popover opens, so sweeping over the rail doesn't flash popovers. */
const OPEN_DELAY = 200;
/** Delay before it closes, so the pointer can travel from the chip to the popover. */
const CLOSE_DELAY = 180;

interface Band {
  layer: number;
  modules: { module: number; nodes: number[] }[];
}

type Relation = "dependency" | "dependent";

/** A line from the hovered chip to a related one, in the rail's content coordinates. */
interface Line {
  key: number;
  path: string;
  relation: Relation;
  wrong: boolean;
  end: [number, number];
}

/** No lines (one array, so clearing them twice doesn't render twice). */
const noLines: Line[] = [];

export function layerTitle(layer: StructureLayer): string | undefined {
  return layer.placement.type === "graph_depth"
    ? "Files that match no layer rule, placed by their depth in the dependency graph"
    : undefined;
}

/** What the ordering run says about a node, for its chip and popover (tickets 27–28). */
export interface RailNote {
  /** "Look closely", with its reason. */
  flag: string | null;
  explanation: string | null;
}

export const DepthRail = memo(function DepthRail({
  layout,
  layers,
  nodeStates,
  layerProgress,
  activeNode,
  onSelectNode,
  onSelectLayer,
  notes,
  layerNotes,
}: {
  layout: StreamLayout;
  layers: StructureLayer[];
  /** Per stream node: applied, partially or not; null while there's no review state. */
  nodeStates: AppliedState[] | null;
  /** Per layer: change blocks applied of total; null while there's no review state. */
  layerProgress: Progress[] | null;
  /** The node at the top of the stream; -1 for none. */
  activeNode: number;
  onSelectNode: (node: number) => void;
  onSelectLayer: (layer: number) => void;
  /** Per stream node: the ordering run's flag and explanation; null without an ordering. */
  notes?: (RailNote | null)[] | null;
  /** Per layer: the ordering layer it shows (LLM order), for its narrative and transition. */
  layerNotes?: (OrderingLayer | null)[] | null;
}) {
  const bands = useMemo(() => {
    const result: Band[] = [];
    layout.nodes.forEach((entry, index) => {
      let band = result[result.length - 1];
      if (!band || band.layer !== entry.layer) {
        band = { layer: entry.layer, modules: [] };
        result.push(band);
      }
      let group = band.modules[band.modules.length - 1];
      if (!group || group.module !== entry.module) {
        group = { module: entry.module, nodes: [] };
        band.modules.push(group);
      }
      group.nodes.push(index);
    });
    return result;
  }, [layout]);

  const scrollRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const pointerInside = useRef(false);

  // ── Hover ───────────────────────────────────────────────────────────────────────────────────
  const [hovered, setHovered] = useState<number | null>(null);
  const hoveredRef = useRef(hovered);
  hoveredRef.current = hovered;
  const openTimer = useRef<number>();
  const closeTimer = useRef<number>();
  const clearTimers = useCallback(() => {
    window.clearTimeout(openTimer.current);
    window.clearTimeout(closeTimer.current);
  }, []);
  useEffect(() => clearTimers, [clearTimers]);

  const enter = useCallback(
    (node: number, now = false) => {
      clearTimers();
      // Moving from one chip to the next while a popover is open switches at once.
      if (now || hoveredRef.current !== null) setHovered(node);
      else openTimer.current = window.setTimeout(() => setHovered(node), OPEN_DELAY);
    },
    [clearTimers],
  );
  const leave = useCallback(() => {
    clearTimers();
    closeTimer.current = window.setTimeout(() => setHovered(null), CLOSE_DELAY);
  }, [clearTimers]);
  const close = useCallback(() => {
    clearTimers();
    setHovered(null);
  }, [clearTimers]);

  useEffect(() => {
    if (hovered === null) return;
    const onKeyDown = (event: KeyboardEvent) => event.key === "Escape" && close();
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [hovered, close]);

  const select = useCallback(
    (node: number) => {
      close();
      onSelectNode(node);
    },
    [close, onSelectNode],
  );

  /** The hovered node's related nodes: what it depends on and what uses it. */
  const related = useMemo(() => {
    const map = new Map<number, { relation: Relation; wrong: boolean }>();
    if (hovered === null) return map;
    const node = layout.nodes[hovered]?.node;
    if (!node) return map;
    const add = (links: NodeLink[], relation: Relation) => {
      for (const link of links) {
        const index = layout.nodeIndex.get(link.node);
        if (index === undefined || index === hovered || map.has(index)) continue;
        map.set(index, { relation, wrong: link.wrong_direction });
      }
    };
    add(node.depends_on, "dependency");
    add(node.used_by, "dependent");
    return map;
  }, [hovered, layout]);

  // ── Geometry: the hovered chip's lines, and the "you are here" marker ─────────────────────
  const [lines, setLines] = useState<Line[]>(noLines);
  const [marker, setMarker] = useState<number | null>(null);
  const [geometryVersion, setGeometryVersion] = useState(0);

  useEffect(() => {
    const content = contentRef.current;
    if (!content) return;
    const observer = new ResizeObserver(() => setGeometryVersion((version) => version + 1));
    observer.observe(content);
    return () => observer.disconnect();
  }, []);

  useLayoutEffect(() => {
    const content = contentRef.current;
    if (!content) return;
    const origin = content.getBoundingClientRect();
    const box = (node: number) => {
      const element = content.querySelector<HTMLElement>(`[data-rail-node="${node}"]`);
      if (!element) return null;
      const rect = element.getBoundingClientRect();
      return {
        left: rect.left - origin.left,
        right: rect.right - origin.left,
        top: rect.top - origin.top,
        bottom: rect.bottom - origin.top,
      };
    };

    const active = activeNode >= 0 ? box(activeNode) : null;
    setMarker(active ? (active.top + active.bottom) / 2 : null);

    if (hovered === null) {
      setLines(noLines);
      return;
    }
    const from = box(hovered);
    if (!from) {
      setLines(noLines);
      return;
    }
    const next: Line[] = [];
    related.forEach(({ relation, wrong }, node) => {
      const to = box(node);
      if (!to) return;
      const ay = (from.top + from.bottom) / 2;
      const by = (to.top + to.bottom) / 2;
      let path: string;
      let end: [number, number];
      if (Math.abs(ay - by) < 4) {
        // Same line of chips: an arch over the chips between them.
        const ax = (from.left + from.right) / 2;
        const bx = (to.left + to.right) / 2;
        const lift = Math.min(from.top, to.top) - 9;
        path = `M ${ax} ${from.top} C ${ax} ${lift}, ${bx} ${lift}, ${bx} ${to.top}`;
        end = [bx, to.top];
      } else {
        // A bracket through the gutter on the left, so lines don't cross the chips.
        const ax = from.left;
        const bx = to.left;
        const reach = Math.min(14, 4 + Math.abs(by - ay) / 24);
        const gutter = Math.max(3, Math.min(ax, bx) - reach);
        path = `M ${ax} ${ay} C ${gutter} ${ay}, ${gutter} ${by}, ${bx} ${by}`;
        end = [bx, by];
      }
      next.push({ key: node, path, relation, wrong, end });
    });
    setLines(next);
  }, [hovered, related, activeNode, geometryVersion, bands]);

  // Keep the node in view visible, with its band's header when both fit.
  useEffect(() => {
    const scroller = scrollRef.current;
    const content = contentRef.current;
    if (!scroller || !content || activeNode < 0 || pointerInside.current) return;
    const chip = content.querySelector<HTMLElement>(`[data-rail-node="${activeNode}"]`);
    const band = chip?.closest<HTMLElement>("[data-rail-band]");
    if (!chip || !band) return;
    const view = scroller.getBoundingClientRect();
    const chipRect = chip.getBoundingClientRect();
    const bandRect = band.getBoundingClientRect();
    const margin = 8;
    const top = chipRect.bottom - bandRect.top <= view.height - 2 * margin ? bandRect : chipRect;
    if (top.top < view.top + margin) {
      scroller.scrollTop += top.top - view.top - margin;
    } else if (chipRect.bottom > view.bottom - margin) {
      scroller.scrollTop += Math.max(
        chipRect.bottom - view.bottom + margin,
        Math.min(top.top - view.top - margin, 0),
      );
    }
  }, [activeNode]);

  const activeLayer = activeNode >= 0 ? layout.nodes[activeNode]?.layer : undefined;
  const dimming = hovered !== null;

  return (
    <>
      <nav
        ref={scrollRef}
        aria-label="Depth rail"
        className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden"
        onScroll={() => hoveredRef.current !== null && close()}
        onPointerEnter={() => (pointerInside.current = true)}
        onPointerLeave={() => (pointerInside.current = false)}
      >
        <div ref={contentRef} className="relative py-2 pl-3 pr-2">
          {lines.length > 0 && (
            <svg
              aria-hidden="true"
              className="pointer-events-none absolute left-0 top-0 h-full w-full overflow-visible"
            >
              {lines.map((line) => (
                <g key={line.key} className={lineTone(line.relation, line.wrong)}>
                  <path
                    d={line.path}
                    fill="none"
                    stroke="currentColor"
                    strokeWidth={1.25}
                    strokeDasharray={line.wrong ? "3 2" : undefined}
                    strokeLinecap="round"
                  />
                  <circle cx={line.end[0]} cy={line.end[1]} r={2} fill="currentColor" />
                </g>
              ))}
            </svg>
          )}
          {marker !== null && (
            <span
              aria-hidden="true"
              className="pointer-events-none absolute left-0 h-3 w-1 -translate-y-1/2 rounded-r-full bg-accent transition-[top] duration-150"
              style={{ top: marker }}
            />
          )}
          {bands.map((band) => {
            const layer = layers[band.layer];
            if (!layer) return null;
            const progress = layerProgress?.[band.layer];
            const done = !!progress && progress.total > 0 && progress.applied === progress.total;
            return (
              <section
                key={band.layer}
                data-rail-band={band.layer}
                aria-label={`Layer ${layer.number} · ${layer.name}`}
                className={clsx(
                  "mb-1 rounded-md pb-1.5 pt-1",
                  band.layer === activeLayer && "bg-accent/[0.06]",
                )}
              >
                <button
                  type="button"
                  title={layerTitle(layer)}
                  className="flex w-full items-center gap-2 rounded-md px-2 py-0.5 text-left hover:bg-fg/[0.05]"
                  onClick={() => onSelectLayer(band.layer)}
                >
                  <span className="w-4 shrink-0 text-right text-xs font-semibold tabular-nums text-accent">
                    {layer.number}
                  </span>
                  <span className="min-w-0 flex-1 truncate text-sm font-medium">{layer.name}</span>
                  {progress && (
                    <span
                      className={clsx(
                        "shrink-0 text-xs tabular-nums",
                        done ? "text-success" : "text-subtle",
                      )}
                      title={`${progress.applied} of ${progress.total} change blocks applied`}
                    >
                      {progress.applied}/{progress.total}
                    </span>
                  )}
                </button>
                <span className="ml-8 mr-2 mt-0.5 block h-1 overflow-hidden rounded-full bg-fg/10">
                  <span
                    className={clsx(
                      "block h-full rounded-full transition-[width] duration-200",
                      done ? "bg-success" : "bg-accent/70",
                    )}
                    style={{
                      width: `${progress?.total ? (progress.applied / progress.total) * 100 : 0}%`,
                    }}
                  />
                </span>
                {layerNotes?.[band.layer]?.narrative && (
                  <Expandable
                    text={layerNotes[band.layer]!.narrative}
                    lines={2}
                    className="ml-8 mr-2 mt-1 text-xs text-muted"
                  />
                )}
                {band.modules.map((group) => (
                  <div key={group.module} className="ml-8 mr-1 mt-1.5">
                    <div className="mb-1 truncate font-mono text-2xs text-subtle">
                      {layer.modules[group.module]?.name}
                    </div>
                    <div className="flex flex-wrap gap-1">
                      {group.nodes.map((index) => {
                        const relation = related.get(index);
                        return (
                          <Chip
                            key={index}
                            index={index}
                            entry={layout.nodes[index]}
                            state={nodeStates?.[index] ?? null}
                            active={index === activeNode}
                            emphasis={
                              index === hovered
                                ? "hovered"
                                : relation
                                  ? relation.wrong
                                    ? "wrong"
                                    : relation.relation
                                  : dimming
                                    ? "dimmed"
                                    : null
                            }
                            onEnter={enter}
                            onLeave={leave}
                            onSelect={select}
                            flag={notes?.[index]?.flag ?? null}
                          />
                        );
                      })}
                    </div>
                  </div>
                ))}
                {layerNotes?.[band.layer]?.transition && (
                  <div className="ml-8 mr-2 mt-1.5 flex gap-1 text-xs italic text-subtle">
                    <span aria-hidden="true" className="not-italic text-accent">
                      ↳
                    </span>
                    <Expandable text={layerNotes[band.layer]!.transition!} lines={1} />
                  </div>
                )}
              </section>
            );
          })}
        </div>
      </nav>
      {hovered !== null && layout.nodes[hovered] && (
        <ChipPopover
          index={hovered}
          layout={layout}
          layers={layers}
          nodeStates={nodeStates}
          anchor={() =>
            contentRef.current?.querySelector<HTMLElement>(`[data-rail-node="${hovered}"]`) ?? null
          }
          rail={scrollRef}
          onEnter={clearTimers}
          onLeave={leave}
          onSelect={select}
          note={notes ? (notes[hovered] ?? { flag: null, explanation: null }) : null}
        />
      )}
    </>
  );
});

function lineTone(relation: Relation, wrong: boolean): string {
  if (wrong) return "text-warning";
  return relation === "dependency" ? "text-accent/70" : "text-fg/35";
}

type Emphasis = "hovered" | Relation | "wrong" | "dimmed" | null;

const Chip = memo(function Chip({
  index,
  entry,
  state,
  active,
  emphasis,
  onEnter,
  onLeave,
  onSelect,
  flag,
}: {
  index: number;
  entry: StreamNode;
  state: AppliedState | null;
  active: boolean;
  emphasis: Emphasis;
  onEnter: (node: number, now?: boolean) => void;
  onLeave: () => void;
  onSelect: (node: number) => void;
  /** The ordering run's "look closely" reason. */
  flag: string | null;
}) {
  const { node } = entry;
  const applied = state === "applied";
  return (
    <button
      type="button"
      data-rail-node={index}
      aria-label={`${nodeName(node)}, ${kindLabel(node.kind)}${applied ? ", applied" : ""}${node.wrong_direction ? ", depends the wrong way" : ""}${flag ? `, look closely: ${flag}` : ""}`}
      aria-current={active ? "location" : undefined}
      className={clsx(
        "relative inline-flex h-5 max-w-full items-center gap-1 rounded px-1 font-mono text-xs",
        "transition-[opacity,background-color,box-shadow] duration-100",
        "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60",
        applied ? "text-muted" : "text-fg",
        state === "partiallyApplied" ? "bg-accent/[0.12]" : "bg-fg/[0.06]",
        "hover:bg-fg/[0.11]",
        emphasis === "dimmed" ? "opacity-35" : applied && emphasis === null && "opacity-60",
        active && "ring-1 ring-accent",
        emphasis === "hovered" && "bg-fg/[0.12] ring-1 ring-fg/40",
        emphasis === "dependency" && "ring-1 ring-accent/70",
        emphasis === "dependent" && "ring-1 ring-fg/35",
        emphasis === "wrong" && "ring-1 ring-warning",
      )}
      onPointerEnter={() => onEnter(index)}
      onPointerLeave={onLeave}
      onFocus={() => onEnter(index, true)}
      onBlur={onLeave}
      onClick={() => onSelect(index)}
    >
      <KindIcon kind={node.kind} />
      <span className="min-w-0 truncate">{nodeName(node)}</span>
      {node.wrong_direction && (
        <span aria-hidden="true" className="shrink-0 text-warning">
          ⚠
        </span>
      )}
      {flag && (
        <span aria-hidden="true" className="shrink-0 font-sans font-semibold text-danger">
          ⚠
        </span>
      )}
      {applied && <CheckIcon size={12} className="shrink-0 text-success" />}
    </button>
  );
});

/** The hovered chip's details, beside the rail. */
function ChipPopover({
  index,
  layout,
  layers,
  nodeStates,
  anchor,
  rail,
  onEnter,
  onLeave,
  onSelect,
  note,
}: {
  index: number;
  layout: StreamLayout;
  layers: StructureLayer[];
  nodeStates: AppliedState[] | null;
  anchor: () => HTMLElement | null;
  rail: RefObject<HTMLElement>;
  onEnter: () => void;
  onLeave: () => void;
  onSelect: (node: number) => void;
  /** What the ordering run says about it; null without an ordering. */
  note: RailNote | null;
}) {
  const entry = layout.nodes[index];
  const { node } = entry;
  const layer = layers[entry.layer];
  const ref = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState<{ left: number; top: number } | null>(null);

  useLayoutEffect(() => {
    const chip = anchor();
    const element = ref.current;
    const railElement = rail.current;
    if (!chip || !element || !railElement) return;
    const chipRect = chip.getBoundingClientRect();
    const margin = 8;
    const height = element.offsetHeight;
    const top = Math.max(
      margin,
      Math.min(chipRect.top - 10, window.innerHeight - height - margin),
    );
    setPosition({ left: railElement.getBoundingClientRect().right + 6, top });
    // `anchor` and `rail` only read the DOM: the hovered node is what moves the popover.
  }, [index]);

  const wrongLayers = useMemo(
    () => wrongDirectionLayers(node, layout, layers),
    [node, layout, layers],
  );
  const mates = useMemo(() => cycleMates(index, layout), [index, layout]);
  const moduleName = layer?.modules[entry.module]?.name;

  return createPortal(
    <div
      ref={ref}
      role="dialog"
      aria-label={`${nodeName(node)} details`}
      className="fixed z-50 flex max-h-[min(30rem,calc(100vh-16px))] w-80 flex-col overflow-hidden rounded-lg border border-separator bg-raised text-sm shadow-[0_8px_24px_rgb(0_0_0/0.18)]"
      style={{
        left: position?.left ?? -9999,
        top: position?.top ?? 0,
        visibility: position ? "visible" : "hidden",
      }}
      onPointerEnter={onEnter}
      onPointerLeave={onLeave}
    >
      <div className="border-b border-separator px-3 py-2">
        <div className="flex items-start gap-1.5">
          <KindIcon kind={node.kind} className="mt-0.5" />
          <span className="selectable min-w-0 break-all font-mono text-sm font-semibold">
            {nodeName(node)}
          </span>
          <span className="ml-auto shrink-0 pl-2 text-xs text-subtle">{kindLabel(node.kind)}</span>
        </div>
        <div className="selectable mt-1 break-all font-mono text-xs text-muted">{node.path}</div>
        {layer && (
          <div className="mt-0.5 text-xs text-subtle">
            Layer {layer.number}/{layers.length} · {layer.name}
            {moduleName ? ` · ${moduleName}` : ""}
          </div>
        )}
        {(node.wrong_direction || mates.length > 0 || note?.flag) && (
          <div className="mt-1.5 flex flex-wrap items-center gap-2">
            {note?.flag && <LookClosely reason={note.flag} className="whitespace-normal" />}
            {node.wrong_direction && <WrongDirectionFlag layers={wrongLayers} />}
            {mates.length > 0 && (
              <CycleBadge names={mates.map((mate) => nodeName(layout.nodes[mate].node))} />
            )}
          </div>
        )}
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto px-3 py-2">
        {/* The ordering run's explanation (ticket 27), as an excerpt. */}
        {note?.explanation ? (
          <p className="flex gap-1.5 text-xs">
            <span aria-hidden="true" className="shrink-0 text-accent">
              ✦
            </span>
            <span className="selectable line-clamp-4">{note.explanation}</span>
          </p>
        ) : (
          <p className="text-xs italic text-subtle">
            {note
              ? "No explanation: the ordering run found this change self-explanatory."
              : "No explanation yet: an ordering run explains changes that aren't obvious."}
          </p>
        )}
        <LinkList
          title="Depends on"
          tone="bg-accent/70"
          empty="Nothing else changed in this PR."
          links={node.depends_on}
          layout={layout}
          nodeStates={nodeStates}
          onSelect={onSelect}
        />
        <LinkList
          title="Used by"
          tone="bg-fg/35"
          empty="Nothing else changed in this PR uses it."
          links={node.used_by}
          layout={layout}
          nodeStates={nodeStates}
          onSelect={onSelect}
        />
      </div>
    </div>,
    document.body,
  );
}

function LinkList({
  title,
  tone,
  empty,
  links,
  layout,
  nodeStates,
  onSelect,
}: {
  title: string;
  /** The colour of this list's lines in the rail. */
  tone: string;
  empty: string;
  links: NodeLink[];
  layout: StreamLayout;
  nodeStates: AppliedState[] | null;
  onSelect: (node: number) => void;
}) {
  return (
    <div className="mt-2.5">
      <div className="mb-1 flex items-center gap-1.5 text-xs font-medium text-muted">
        <span aria-hidden="true" className={clsx("h-0.5 w-3 rounded-full", tone)} />
        {title}
        {links.length > 0 && <span className="tabular-nums text-subtle">{links.length}</span>}
      </div>
      {links.length === 0 ? (
        <p className="text-xs text-subtle">{empty}</p>
      ) : (
        <ul className="flex flex-col gap-px">
          {links.map((link) => {
            const index = layout.nodeIndex.get(link.node);
            const target = index === undefined ? undefined : layout.nodes[index];
            return (
              <li key={link.node}>
                <LinkButton
                  disabled={index === undefined}
                  onClick={() => index !== undefined && onSelect(index)}
                >
                  {target ? (
                    <>
                      <KindIcon kind={target.node.kind} className="mt-px" />
                      <span className="min-w-0 flex-1">
                        <span className="block truncate font-mono text-xs text-fg">
                          {nodeName(target.node)}
                          {link.wrong_direction && (
                            <span className="ml-1 text-warning" title="Points against the layer order">
                              ⚠
                            </span>
                          )}
                          {index !== undefined && nodeStates?.[index] === "applied" && (
                            <CheckIcon size={12} className="ml-1 inline text-success" />
                          )}
                        </span>
                        <span className="block truncate text-2xs text-subtle">
                          {target.node.symbol ? baseName(target.node.path) : target.node.path}
                          {viaText(link) && <> · {viaText(link)}</>}
                        </span>
                      </span>
                    </>
                  ) : (
                    <span className="truncate font-mono text-xs">{link.node}</span>
                  )}
                </LinkButton>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}

function LinkButton({
  disabled,
  onClick,
  children,
}: {
  disabled: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      className="flex w-full items-start gap-1.5 rounded px-1 py-0.5 text-left hover:bg-fg/[0.06] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/60 disabled:opacity-60"
      onClick={onClick}
    >
      {children}
    </button>
  );
}
