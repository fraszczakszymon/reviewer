import type { PrOrdering } from "../../lib/core";

/** The revision an ordering was generated for, by its short head commit (`a1b2c3d`), with the
 * merge base when only that differs from the pinned revision (a retarget). */
export function revisionLabel(ordering: PrOrdering, pinnedHead?: string): string {
  const head = ordering.generatedFor.headOid.slice(0, 7);
  return pinnedHead && pinnedHead === ordering.generatedFor.headOid
    ? `${head} · base ${ordering.generatedFor.mergeBaseOid.slice(0, 7)}`
    : head;
}
