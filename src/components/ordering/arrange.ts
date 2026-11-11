/**
 * "LLM order" (tickets 26–28): the structure rearranged into the ordering's layers and node
 * order, so the top-to-bottom stream and the depth rail render it unchanged.
 *
 * Each ordering layer becomes a layer; its nodes keep the model's order, grouped into module and
 * file groups wherever consecutive nodes share them (a file the model reads in two places shows
 * twice, once per place). "Also in Layer N" links are recomputed for the new layers. The core
 * already placed every node of the pinned revision in exactly one ordering layer (changed and new
 * ones in Unplaced, noise files last); a node it somehow missed still lands in a trailing
 * Unplaced layer, so nothing disappears.
 */
import type {
  LayerRef,
  OrderingLayer,
  PrOrdering,
  Structure,
  StructureFile,
  StructureLayer,
  StructureModule,
  StructureNode,
} from "../../lib/core";

export interface Arranged {
  structure: Structure;
  /** Per layer of `structure`: the ordering layer it shows. */
  layers: OrderingLayer[];
}

interface Placed {
  node: StructureNode;
  module: string;
}

export function arrangeByOrdering(structure: Structure, ordering: PrOrdering): Arranged {
  const byId = new Map<string, Placed>();
  for (const layer of structure.layers) {
    for (const module of layer.modules) {
      for (const file of module.files) {
        for (const node of file.nodes) byId.set(node.id, { node, module: module.name });
      }
    }
  }

  const groups: { meta: OrderingLayer; nodes: Placed[] }[] = [];
  const seen = new Set<string>();
  for (const meta of ordering.layers) {
    const nodes: Placed[] = [];
    for (const entry of meta.nodes) {
      const placed = byId.get(entry.nodeId);
      if (!placed || seen.has(entry.nodeId)) continue;
      seen.add(entry.nodeId);
      nodes.push(placed);
    }
    if (nodes.length > 0) groups.push({ meta, nodes });
  }
  const missing = [...byId.values()].filter((placed) => !seen.has(placed.node.id));
  if (missing.length > 0) {
    groups.push({
      meta: {
        title: "Unplaced",
        narrative: "Changes this ordering doesn't place. Regenerate to place them.",
        transition: null,
        kind: "unplaced",
        nodes: missing.map((placed) => ({
          nodeId: placed.node.id,
          explanation: null,
          explanationDismissed: false,
          lookClosely: null,
          changed: true,
        })),
      },
      nodes: missing,
    });
  }

  // Which layers each file appears in, for "also in Layer N".
  const layersOfPath = new Map<string, LayerRef[]>();
  groups.forEach((group, index) => {
    const ref: LayerRef = { number: index + 1, name: group.meta.title };
    for (const { node } of group.nodes) {
      const refs = layersOfPath.get(node.path) ?? [];
      if (!refs.some((r) => r.number === ref.number)) refs.push(ref);
      layersOfPath.set(node.path, refs);
    }
  });
  const alsoIn = (path: string, number: number) =>
    (layersOfPath.get(path) ?? []).filter((ref) => ref.number !== number);

  const layers: StructureLayer[] = groups.map((group, index) => {
    const number = index + 1;
    const modules: StructureModule[] = [];
    for (const { node, module } of group.nodes) {
      let lastModule = modules[modules.length - 1];
      if (!lastModule || lastModule.name !== module) {
        lastModule = { name: module, files: [] };
        modules.push(lastModule);
      }
      let lastFile: StructureFile | undefined = lastModule.files[lastModule.files.length - 1];
      if (!lastFile || lastFile.path !== node.path) {
        lastFile = { path: node.path, nodes: [], also_in: alsoIn(node.path, number) };
        lastModule.files.push(lastFile);
      }
      lastFile.nodes.push({ ...node, also_in: alsoIn(node.path, number) });
    }
    return {
      number,
      name: group.meta.title,
      rank: index,
      placement: { type: "rule", index: -1 },
      modules,
    };
  });

  return {
    structure: { ...structure, layers },
    layers: groups.map((group) => group.meta),
  };
}

/** A key that changes only when the ordering's layers or node order change (not its notes). */
export function orderingShape(ordering: PrOrdering | null): string {
  if (!ordering) return "";
  return `${ordering.id}|${ordering.layers
    .map((layer) => `${layer.title}=${layer.nodes.map((node) => node.nodeId).join(",")}`)
    .join("|")}`;
}
