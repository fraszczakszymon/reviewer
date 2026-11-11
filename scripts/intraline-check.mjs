// Self-check for the diff viewer's intra-line emphasis (src/components/diff/intraline.ts).
// No test framework: run with `node --experimental-strip-types scripts/intraline-check.mjs`
// (Node 22.6+; Node 23.6+ needs no flag). Exits non-zero on the first failure.
import assert from "node:assert/strict";
import {
  MAX_BLOCK_LINES,
  changedRanges,
  emphasisOf,
  markChanged,
  pairLines,
} from "../src/components/diff/intraline.ts";

const line = (kind, text, block = 0) => ({
  kind,
  text,
  block: kind === "context" ? null : block,
  oldLine: null,
  newLine: null,
  noNewline: false,
});
const ctx = (text) => line("context", text);
const del = (text, block) => line("removed", text, block);
const add = (text, block) => line("added", text, block);
/** The text of each range, to read assertions easily. */
const parts = (text, ranges) => ranges.map(([start, end]) => text.slice(start, end));

function check(name, run) {
  run();
  console.log(`ok - ${name}`);
}

check("pairs removed line i with added line i within a change block", () => {
  assert.deepEqual(pairLines([ctx("a"), del("b"), del("c"), add("B"), ctx("d")]), [[1, 3]]);
  assert.deepEqual(pairLines([del("a"), add("A"), add("A2")]), [[0, 1]]);
  assert.deepEqual(
    pairLines([
      del("a", 0),
      del("b", 0),
      add("A", 0),
      add("B", 0),
      ctx("x"),
      del("c", 1),
      add("C", 1),
    ]),
    [
      [0, 2],
      [1, 3],
      [5, 6],
    ],
  );
});

check("leaves pure additions and deletions unpaired", () => {
  assert.deepEqual(pairLines([ctx("a"), add("b"), add("c")]), []);
  assert.deepEqual(pairLines([del("a"), del("b"), ctx("c")]), []);
  // Added lines before removed ones (a new block) don't pair backwards.
  assert.deepEqual(pairLines([add("a"), del("b")]), []);
});

check("doesn't pair across change blocks", () => {
  assert.deepEqual(pairLines([del("a", 0), add("b", 1)]), []);
  // Hide whitespace: hunks without blocks still pair.
  assert.deepEqual(pairLines([del("a", null), add("b", null)]), [[0, 1]]);
});

check("skips change blocks with many lines", () => {
  const big = [
    ...Array.from({ length: MAX_BLOCK_LINES + 1 }, (_, index) => del(`x${index}`)),
    add("y"),
  ];
  assert.deepEqual(pairLines(big), []);
});

check("marks only the appended words (the GitHub example)", () => {
  const removed = "    # Charge the subscription fee monthly";
  const added = "    # Charge the subscription fee monthly and at contract end";
  const result = changedRanges(removed, added);
  assert.ok(result);
  assert.deepEqual(result.removed, []);
  assert.deepEqual(parts(added, result.added), [" and at contract end"]);
});

check("marks a changed word on both sides", () => {
  const result = changedRanges("const timeout = 30;", "const timeout = 60;");
  assert.ok(result);
  assert.deepEqual(parts("const timeout = 30;", result.removed), ["30"]);
  assert.deepEqual(parts("const timeout = 60;", result.added), ["60"]);
});

check("lands on words, not characters", () => {
  const result = changedRanges("let total = count + 1;", "let total = counter + 1;");
  assert.ok(result);
  assert.deepEqual(parts("let total = count + 1;", result.removed), ["count"]);
  assert.deepEqual(parts("let total = counter + 1;", result.added), ["counter"]);
});

check("joins changes split by a space or one punctuation mark", () => {
  const a = "return this.items.first value";
  const b = "return self.entries.first value";
  const result = changedRanges(a, b);
  assert.ok(result);
  assert.deepEqual(parts(a, result.removed), ["this.items"]);
  assert.deepEqual(parts(b, result.added), ["self.entries"]);
  const c = "total = alpha beta + gamma";
  const d = "total = one two + gamma";
  const spaced = changedRanges(c, d);
  assert.ok(spaced);
  assert.deepEqual(parts(c, spaced.removed), ["alpha beta"]);
  assert.deepEqual(parts(d, spaced.added), ["one two"]);
});

check("keeps changes apart across longer unchanged text", () => {
  const a = "const foo = getFoo(a);";
  const b = "const bar = getBar(a);";
  const result = changedRanges(a, b);
  assert.ok(result);
  assert.deepEqual(parts(a, result.removed), ["foo", "getFoo"]);
  assert.deepEqual(parts(b, result.added), ["bar", "getBar"]);
});

check("leaves unrelated rewrites plain", () => {
  assert.equal(changedRanges("    return null;", "    throw new Error(message);"), null);
  assert.equal(changedRanges("import os", "def main():"), null);
});

check("marks a re-indented line's indentation", () => {
  const result = changedRanges("  value = 1", "    value = 1");
  assert.ok(result);
  assert.deepEqual(parts("  value = 1", result.removed), ["  "]);
  assert.deepEqual(parts("    value = 1", result.added), ["    "]);
});

check("leaves very long lines plain", () => {
  const long = "x".repeat(1001);
  assert.equal(changedRanges(long, `${long}y`), null);
});

check("splits highlighting tokens at the edges of changes, keeping their colours", () => {
  const tokens = [
    { text: "const", className: "hl-keyword" },
    { text: " timeout " },
    { text: "=", className: "hl-operator" },
    { text: " " },
    { text: "30", className: "hl-number" },
    { text: ";", className: "hl-punctuation" },
  ];
  // "timeout" (6..13) and "30;" from the middle of "30" through ";" (17..19).
  const pieces = markChanged(tokens, [
    [6, 13],
    [17, 19],
  ]);
  assert.deepEqual(pieces, [
    { text: "const", className: "hl-keyword", changed: false },
    { text: " ", className: undefined, changed: false },
    { text: "timeout", className: undefined, changed: true },
    { text: " ", className: undefined, changed: false },
    { text: "=", className: "hl-operator", changed: false },
    { text: " ", className: undefined, changed: false },
    { text: "3", className: "hl-number", changed: false },
    { text: "0", className: "hl-number", changed: true },
    { text: ";", className: "hl-punctuation", changed: true },
  ]);
  assert.equal(pieces.map((piece) => piece.text).join(""), "const timeout = 30;");
});

check("a range spanning several tokens marks each piece", () => {
  const pieces = markChanged(
    [{ text: "ab", className: "x" }, { text: "cd" }, { text: "ef", className: "y" }],
    [[1, 5]],
  );
  assert.deepEqual(
    pieces.map((piece) => [piece.text, piece.className ?? null, piece.changed]),
    [
      ["a", "x", false],
      ["b", "x", true],
      ["cd", null, true],
      ["e", "y", true],
      ["f", "y", false],
    ],
  );
});

check("emphasisOf pairs a hunk's lines lazily and caches per line", () => {
  const lines = [
    ctx("function charge() {"),
    del("  bill(monthly);"),
    del("  log();"),
    add("  bill(monthly, atEnd);"),
    ctx("}"),
  ];
  assert.deepEqual(parts(lines[3].text, emphasisOf(lines[3], lines)), [", atEnd"]);
  // The removed side is unchanged: nothing to mark.
  assert.equal(emphasisOf(lines[1], lines), null);
  // Leftover and context lines have no partner.
  assert.equal(emphasisOf(lines[2], lines), null);
  assert.equal(emphasisOf(lines[0], lines), null);
  // The same answer from the cache.
  assert.equal(emphasisOf(lines[3], lines), emphasisOf(lines[3], lines));
});

check("a pair costs little even at the length limit", () => {
  const words = (seed) =>
    Array.from({ length: 160 }, (_, index) => `w${(index * seed) % 97}`).join(" ");
  const a = words(7).slice(0, 1000);
  const b = words(11).slice(0, 1000);
  const started = performance.now();
  for (let round = 0; round < 20; round++) changedRanges(a, b);
  const each = (performance.now() - started) / 20;
  assert.ok(each < 20, `a worst-case pair took ${each.toFixed(1)}ms`);
  console.log(`   (worst-case pair: ${each.toFixed(2)}ms)`);
});

console.log("intraline: all checks passed");
