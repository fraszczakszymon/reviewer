/**
 * How a node reads in the Guided view and its outline: its name, its kind (with a small icon)
 * and the facts shown beside it (cycles); and how a section of the flow is labelled.
 */
import clsx from "clsx";
import type { NodeKind, NodeLink, SectionKind, StructureNode } from "../../lib/core";
import { FileIcon } from "../diff/icons";
import type { StreamLayout } from "./model";

/** The last segment of a path. */
export function baseName(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

/** What a section of the flow is, in words (its header and the outline). */
export const SECTION_KIND_LABEL: Record<SectionKind, string> = {
  intro: "Intro",
  concepts: "New concepts",
  thread: "Thread",
  adoption: "Adoption",
  removal: "Removal",
  composition: "Composition",
  resources: "Resources",
  file_level: "File-level",
  tests: "Tests",
  noise: "Noise",
};

/** What each kind of section is, for its header's and the outline's tooltips. */
export const SECTION_HINT: Record<SectionKind, string> = {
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

/** A deleted symbol (it only exists on the old side). */
export function isDeleted(node: StructureNode): boolean {
  return node.span?.side === "old" && node.kind !== "module";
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

/** "via Payroll.total › Shift.hours" for a dependency through unchanged code. */
export function viaText(link: NodeLink): string | null {
  return link.via.length > 0 ? `via ${link.via.map((hop) => hop.symbol).join(" › ")}` : null;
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
    if (otherIndex !== index && other.section === entry.section && other.node.cycle === cycle) {
      mates.push(otherIndex);
    }
  });
  return mates;
}
