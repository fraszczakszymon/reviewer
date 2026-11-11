/**
 * How a node reads in the top-to-bottom view and the depth rail: its name, its kind (with a small
 * icon) and the facts shown beside it (wrong-direction dependencies, cycles).
 */
import clsx from "clsx";
import type { NodeKind, NodeLink, StructureLayer, StructureNode } from "../../lib/core";
import { FileIcon } from "../diff/icons";
import type { StreamLayout } from "./model";

/** The last segment of a path. */
export function baseName(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

/** A node's name: its qualified symbol, or its file's name for module-level and whole-file nodes. */
export function nodeName(node: StructureNode): string {
  return node.symbol ?? baseName(node.path);
}

/** What a node is, in words. */
export function kindLabel(kind: NodeKind): string {
  return kind === "module" ? "module-level" : kind;
}

const KIND_GLYPH: Record<Exclude<NodeKind, "file">, string> = {
  function: "ƒ",
  method: "m",
  class: "C",
  component: "<>",
  hook: "h",
  module: "{}",
};

const KIND_TONE: Record<NodeKind, string> = {
  function: "bg-accent/15 text-accent",
  method: "bg-accent/15 text-accent",
  class: "bg-warning/15 text-warning",
  component: "bg-success/15 text-success",
  hook: "bg-success/15 text-success",
  module: "bg-fg/[0.08] text-muted",
  file: "text-muted",
};

/** A node kind's icon: a small tinted glyph (ƒ, m, C, <>, h, {}) or a file. */
export function KindIcon({ kind, className }: { kind: NodeKind; className?: string }) {
  if (kind === "file") return <FileIcon className={clsx("shrink-0 text-muted", className)} />;
  return (
    <span
      aria-hidden="true"
      className={clsx(
        "inline-flex h-3.5 min-w-3.5 shrink-0 items-center justify-center rounded-[3px] px-px",
        "font-mono text-[9px] font-semibold leading-none",
        KIND_TONE[kind],
        className,
      )}
    >
      {KIND_GLYPH[kind]}
    </span>
  );
}

/** The name of the layer holding a node, by node id. */
function layerNameOf(
  layout: StreamLayout,
  layers: StructureLayer[],
  id: string,
): string | null {
  const index = layout.nodeIndex.get(id);
  if (index === undefined) return null;
  return layers[layout.nodes[index].layer]?.name ?? null;
}

/** The layers a node's wrong-direction dependencies sit in ("infrastructure"), in order. */
export function wrongDirectionLayers(
  node: StructureNode,
  layout: StreamLayout,
  layers: StructureLayer[],
): string[] {
  const names: string[] = [];
  for (const link of node.depends_on) {
    if (!link.wrong_direction) continue;
    const name = layerNameOf(layout, layers, link.node);
    if (name && !names.includes(name)) names.push(name);
  }
  return names;
}

/** "via Payroll.total › Shift.hours" for a dependency through unchanged code. */
export function viaText(link: NodeLink): string | null {
  return link.via.length > 0 ? `via ${link.via.map((hop) => hop.symbol).join(" › ")}` : null;
}

/** The flag shown when a node depends against the layer order. */
export function WrongDirectionFlag({
  layers,
  className,
}: {
  layers: string[];
  className?: string;
}) {
  const text = layers.length > 0 ? `depends on ${layers.join(", ")}` : "depends the wrong way";
  return (
    <span
      title={`Wrong direction: this ${text}, a layer that should depend on it, not the other way round`}
      className={clsx(
        "inline-flex shrink-0 items-center gap-1 whitespace-nowrap text-xs font-medium text-warning",
        className,
      )}
    >
      <span aria-hidden="true">⚠</span>
      {text}
    </span>
  );
}

export function CycleBadge({ names }: { names: string[] }) {
  return (
    <span
      title={
        names.length > 0
          ? `In a dependency cycle with ${names.join(", ")}: read together`
          : "In a dependency cycle: read together"
      }
      className="inline-flex shrink-0 items-center gap-0.5 whitespace-nowrap rounded bg-fg/[0.06] px-1.5 py-px text-2xs font-medium text-muted"
    >
      <span aria-hidden="true">↻</span>
      cycle
    </span>
  );
}

/** The other nodes in a node's dependency cycle, in stream order. */
export function cycleMates(index: number, layout: StreamLayout): number[] {
  const entry = layout.nodes[index];
  const cycle = entry?.node.cycle;
  if (cycle === null || cycle === undefined) return [];
  const mates: number[] = [];
  layout.nodes.forEach((other, otherIndex) => {
    if (otherIndex !== index && other.layer === entry.layer && other.node.cycle === cycle) {
      mates.push(otherIndex);
    }
  });
  return mates;
}
