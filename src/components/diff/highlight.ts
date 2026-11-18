/**
 * Syntax highlighting for the diff stream, with Prism: synchronous, regex-based and fast enough to
 * tokenize thousands of lines, with grammars for every language the viewer needs.
 *
 * Highlighting is lazy. Lines are grouped into segments (one side of a display hunk, or a run of
 * expanded context), and a segment is tokenized in chunks of at most `CHUNK_LINES` lines, only
 * when a line of that chunk is first rendered. Results are cached for as long as the viewer is
 * open. Token colours live in `diff.css` (light and dark).
 */
import Prism from "prismjs";
import "prismjs/components/prism-typescript";
import "prismjs/components/prism-jsx";
import "prismjs/components/prism-tsx";
import "prismjs/components/prism-python";
import "prismjs/components/prism-sql";
import "prismjs/components/prism-yaml";
import "prismjs/components/prism-json";
import "prismjs/components/prism-markdown";
// Cheap extras beyond the required set.
import "prismjs/components/prism-rust";
import "prismjs/components/prism-toml";
import "prismjs/components/prism-bash";
// The languages the symbol index reads (story 198), and a few that sit next to them. Order
// matters: a grammar extends the ones imported before it (C++ → C, Scala → Java, PHP → markup
// templating).
import "prismjs/components/prism-c";
import "prismjs/components/prism-cpp";
import "prismjs/components/prism-java";
import "prismjs/components/prism-scala";
import "prismjs/components/prism-kotlin";
import "prismjs/components/prism-go";
import "prismjs/components/prism-csharp";
import "prismjs/components/prism-swift";
import "prismjs/components/prism-ruby";
import "prismjs/components/prism-markup-templating";
import "prismjs/components/prism-php";
import "prismjs/components/prism-dart";
import "prismjs/components/prism-elixir";
import "prismjs/components/prism-lua";
import "prismjs/components/prism-hcl";
import "prismjs/components/prism-docker";
import "prismjs/components/prism-graphql";

/** A run of text within one line and its CSS classes (`hl-*`), if any. */
export interface Token {
  text: string;
  className?: string;
}

/** Lines that are highlighted together: one side of a hunk, or a run of expanded context. */
export interface Segment {
  /** Unique for this content within the viewer. */
  key: string;
  texts: string[];
}

/** Where a rendered line sits in its segment. */
export interface LineRef {
  segment: Segment;
  index: number;
}

/** Lines tokenized in one go: bounds the work done when a large file first comes into view. */
const CHUNK_LINES = 300;
/** Chunks a highlighter keeps, least recently used out first: a PR view stays mounted while
 * hidden, and scrolling a large diff end to end shouldn't keep every line's tokens for good. */
const CACHED_CHUNKS = 64;
/** Longer lines (minified code, data) are shown plain. */
const MAX_LINE_LENGTH = 1000;

const LANGUAGES: Record<string, string> = {
  py: "python",
  pyi: "python",
  ts: "typescript",
  mts: "typescript",
  cts: "typescript",
  tsx: "tsx",
  js: "javascript",
  mjs: "javascript",
  cjs: "javascript",
  jsx: "jsx",
  sql: "sql",
  yml: "yaml",
  yaml: "yaml",
  json: "json",
  jsonc: "json",
  md: "markdown",
  markdown: "markdown",
  mdx: "markdown",
  css: "css",
  rs: "rust",
  toml: "toml",
  sh: "bash",
  bash: "bash",
  zsh: "bash",
  html: "markup",
  svg: "markup",
  xml: "markup",
  c: "c",
  h: "cpp",
  hh: "cpp",
  hpp: "cpp",
  hxx: "cpp",
  cc: "cpp",
  cpp: "cpp",
  cxx: "cpp",
  ipp: "cpp",
  java: "java",
  scala: "scala",
  sc: "scala",
  kt: "kotlin",
  kts: "kotlin",
  go: "go",
  cs: "csharp",
  swift: "swift",
  rb: "ruby",
  rake: "ruby",
  php: "php",
  dart: "dart",
  ex: "elixir",
  exs: "elixir",
  lua: "lua",
  tf: "hcl",
  tfvars: "hcl",
  hcl: "hcl",
  graphql: "graphql",
  gql: "graphql",
};

/** Files named for their language rather than by an extension. */
const NAMES: Record<string, string> = {
  dockerfile: "docker",
  gemfile: "ruby",
  rakefile: "ruby",
};

/** The Prism language for a path, or null when it isn't highlighted. */
export function languageOf(path: string): string | null {
  const name = path.slice(path.lastIndexOf("/") + 1).toLowerCase();
  const named = NAMES[name] ?? (name.startsWith("dockerfile.") ? "docker" : undefined);
  if (named) return Prism.languages[named] ? named : null;
  const dot = name.lastIndexOf(".");
  if (dot < 0) return null;
  const language = LANGUAGES[name.slice(dot + 1)];
  return language && Prism.languages[language] ? language : null;
}

/** Tokenizes segments on demand and remembers the recent results (up to `CACHED_CHUNKS` chunks).
 * One per open viewer. */
export class Highlighter {
  /** In use order, least recent first (a Map keeps insertion order). */
  private chunks = new Map<string, Token[][]>();

  /** The tokens of one line, or null when the language isn't highlighted. */
  line(ref: LineRef, language: string | null): Token[] | null {
    if (!language) return null;
    const chunk = Math.floor(ref.index / CHUNK_LINES);
    const cacheKey = `${language}\u0000${ref.segment.key}\u0000${chunk}`;
    let lines = this.chunks.get(cacheKey);
    if (lines) {
      this.chunks.delete(cacheKey);
    } else {
      const start = chunk * CHUNK_LINES;
      lines = tokenize(ref.segment.texts.slice(start, start + CHUNK_LINES), language);
      if (this.chunks.size >= CACHED_CHUNKS) {
        const oldest = this.chunks.keys().next().value;
        if (oldest !== undefined) this.chunks.delete(oldest);
      }
    }
    this.chunks.set(cacheKey, lines);
    return lines[ref.index % CHUNK_LINES] ?? null;
  }
}

function tokenize(texts: string[], language: string): Token[][] {
  const grammar = Prism.languages[language];
  if (!grammar || texts.some((text) => text.length > MAX_LINE_LENGTH)) {
    return texts.map((text) => [{ text }]);
  }
  const lines: Token[][] = [[]];
  const visit = (node: Prism.TokenStream, classes: string) => {
    if (typeof node === "string") {
      node.split("\n").forEach((part, index) => {
        if (index > 0) lines.push([]);
        if (part) lines[lines.length - 1].push({ text: part, className: classes || undefined });
      });
    } else if (Array.isArray(node)) {
      for (const child of node) visit(child, classes);
    } else {
      const aliases = node.alias ? (Array.isArray(node.alias) ? node.alias : [node.alias]) : [];
      // The innermost token decides the colour, so nested tokens don't inherit their parents'
      // classes. `hl-` keeps Prism's names (`table`, `italic`…) clear of Tailwind utilities.
      visit(node.content, [node.type, ...aliases].map((name) => `hl-${name}`).join(" "));
    }
  };
  visit(Prism.tokenize(texts.join("\n"), grammar), "");
  return lines;
}
