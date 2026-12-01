#!/usr/bin/env node
/**
 * Writes `src/generated/third-party-licenses.json`: the licenses of the third-party code that ships
 * in Reviewer.app, which Settings › About lists (story 230). Run it after changing dependencies
 * (`npm run licenses`) and commit the file; `scripts/release.sh` runs it too and stops when the
 * file comes out different.
 *
 * What ships, and so what's listed:
 *   - Rust: the crates linked into the app: the normal-dependency closure of the `reviewer` package
 *     (src-tauri) for aarch64-apple-darwin, from `cargo metadata`. Dev and build dependencies are
 *     left out (the test crates, build scripts' helpers); proc macros stay, as the code they write
 *     is compiled in.
 *   - npm: the production dependency closure from package-lock.json (what `npm ls --omit=dev
 *     --all` lists), less packages with no JavaScript or CSS at all (type declarations only).
 *   - What ships without being a package of its own: Tailwind (a dev dependency, but the CSS it
 *     generates, with its "preflight" base styles, is the app's stylesheet), SQLite (compiled in by
 *     libsqlite3-sys's `bundled` feature) and the Rust standard library (compiled into every Rust
 *     program).
 * Not listed, as they don't ship: git and gh (the user installs them) and the build tools (Cargo,
 * Vite, TypeScript…).
 *
 * Each package comes with its own LICENSE*, COPYING*, COPYRIGHT*, NOTICE* files, verbatim (only
 * line endings and trailing whitespace are normalized) and stored once however many packages share
 * a text. A package without any gets the standard text of its license from scripts/license-texts/,
 * with its authors as the copyright holders, and is marked so. Every license must be on the lists
 * below: a copyleft or unknown license anywhere in an expression fails the run, for a person to
 * decide on.
 *
 * Uses only Node's standard library. Needs `cargo` and an installed node_modules (`npm ci`).
 */
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const OUTPUT = "src/generated/third-party-licenses.json";
const TEMPLATES = "scripts/license-texts";
/** The app is built for Apple Silicon (README: Requirements). */
const TARGET = "aarch64-apple-darwin";
const APP_CRATE = "reviewer";

/** Licenses that only ask for their notice and text to come with the app. */
const PERMISSIVE = new Set([
  "0BSD",
  "Apache-2.0",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "BSL-1.0",
  "CC0-1.0",
  "CDLA-Permissive-2.0",
  "ISC",
  "MIT",
  "MIT-0",
  "Unicode-3.0",
  "Unicode-DFS-2016",
  "Unlicense",
  "Zlib",
]);
/**
 * File-level copyleft: fine to ship unmodified, as long as the recipients are told where the
 * source code is. Each package under it gets a `source` link to its exact version.
 */
const SOURCE_AVAILABLE = new Set(["MPL-2.0"]);
const EXCEPTIONS = new Set(["LLVM-exception"]);
/** Which license of an `OR` Reviewer takes (for a standard text and for `source`): the first here. */
const PREFERENCE = [
  "MIT",
  "Apache-2.0",
  "BSD-3-Clause",
  "BSD-2-Clause",
  "ISC",
  "Zlib",
  "0BSD",
  "MIT-0",
  "Unlicense",
  "BSL-1.0",
  "CC0-1.0",
  "Unicode-3.0",
  "Unicode-DFS-2016",
  "CDLA-Permissive-2.0",
  "MPL-2.0",
];
const COPYLEFT =
  /GPL|EUPL|OSL-|CDDL|EPL-|CPL-|CPAL|SSPL|RPL-|QPL|Sleepycat|CC-BY-SA|CC-BY-NC|ODbL|Artistic|MS-RL|NPL-/i;

/** License, copying, copyright and notice files, but not code or SPDX documents named like them. */
const LICENSE_FILE = /^(licen[cs]es?|copying|copyright|notice|unlicense)([-_.].*)?$/i;
const NOT_A_TEXT = /\.(spdx|js|cjs|mjs|json|rs|ts|html?|ya?ml|toml)$/i;
/** A package with none of these has nothing that can end up in the bundle. */
const RUNTIME_FILE = /\.(js|mjs|cjs|jsx|css|wasm)$/i;

const problems = [];
/** All the texts, by id (a hash of the text). */
const texts = new Map();

function main() {
  const reviewer = reviewerLicense();
  const { crates, metadata, closure } = rustCrates();
  const npm = npmPackages();
  const other = [rustStandardLibrary(), ...sqlite(metadata, closure)];
  if (problems.length) {
    console.error(`\x1b[31merror:\x1b[0m third-party licenses need a decision:`);
    for (const problem of problems) console.error(`  - ${problem}`);
    process.exit(1);
  }

  const packages = [...crates, ...npm, ...other].sort(
    (a, b) =>
      compareText(a.name.toLowerCase(), b.name.toLowerCase()) ||
      compareText(a.ecosystem, b.ecosystem) ||
      compareVersions(a.version, b.version),
  );
  const data = {
    generatedBy: "scripts/third-party-licenses.mjs (npm run licenses); don't edit it by hand",
    reviewer,
    packages,
    // In the order of their words, so the many near-identical Apache and MIT texts sit next to
    // each other, where gzip's 32 KB window finds what they share.
    texts: Object.fromEntries(
      [...texts.entries()].sort(([a, x], [b, y]) => compareText(x, y) || compareText(a, b)),
    ),
  };
  const output = path.join(ROOT, OUTPUT);
  fs.mkdirSync(path.dirname(output), { recursive: true });
  fs.writeFileSync(output, `${JSON.stringify(data, null, 2)}\n`);
  summarize(data, fs.statSync(output).size);
}

// ── Reviewer's own license ─────────────────────────────────────────────────────────────────────

function reviewerLicense() {
  const text = normalize(fs.readFileSync(path.join(ROOT, "LICENSE"), "utf8"));
  const copyright = text.match(/^Copyright .+$/m)?.[0];
  if (!copyright) fail("LICENSE has no Copyright line");
  const license = readJson(path.join(ROOT, "package.json")).license;
  return { license, copyright, text };
}

// ── Rust ───────────────────────────────────────────────────────────────────────────────────────

function rustCrates() {
  const metadata = JSON.parse(
    run("cargo", ["metadata", "--format-version", "1", "--filter-platform", TARGET, "--locked"]),
  );
  const packages = new Map(metadata.packages.map((pkg) => [pkg.id, pkg]));
  const nodes = new Map(metadata.resolve.nodes.map((node) => [node.id, node]));
  const workspace = new Set(metadata.workspace_members);
  const app = metadata.packages.find((pkg) => pkg.name === APP_CRATE && workspace.has(pkg.id));
  if (!app) fail(`no "${APP_CRATE}" package in the Cargo workspace`);

  // Normal dependencies only: a dev dependency isn't built into the app, and a build
  // dependency only runs while building.
  const closure = new Set();
  const pending = [app.id];
  while (pending.length) {
    const id = pending.pop();
    if (closure.has(id)) continue;
    closure.add(id);
    for (const dep of nodes.get(id).deps) {
      if (dep.dep_kinds.some((kind) => kind.kind === null)) pending.push(dep.pkg);
    }
  }

  const crates = [];
  for (const id of closure) {
    if (workspace.has(id)) continue; // Reviewer's own crates
    const pkg = packages.get(id);
    const where = `crate ${pkg.name} ${pkg.version}`;
    if (!pkg.license) {
      problems.push(
        `${where}: no SPDX license in its Cargo.toml (license-file = ${pkg.license_file ?? "none"})`,
      );
      continue;
    }
    const cratesIo = pkg.source?.startsWith("registry+https://github.com/rust-lang/crates.io-index")
      ? `https://crates.io/crates/${pkg.name}/${pkg.version}`
      : null;
    crates.push(
      entry({
        where,
        name: pkg.name,
        version: pkg.version,
        ecosystem: "crate",
        expression: pkg.license,
        url: webUrl(pkg.repository) ?? webUrl(pkg.homepage) ?? cratesIo,
        source: cratesIo ?? webUrl(pkg.repository),
        dir: path.dirname(pkg.manifest_path),
        authors: pkg.authors,
      }),
    );
  }
  return { crates, metadata, closure };
}

/** Compiled into every Rust program: Reviewer's binary carries its code too. */
function rustStandardLibrary() {
  const version = run(process.env.RUSTC ?? "rustc", ["--version"]).match(/^rustc (\S+)/)?.[1];
  if (!version) fail("couldn't read the Rust version from `rustc --version`");
  return entry({
    where: "the Rust standard library",
    name: "Rust standard library",
    version,
    ecosystem: "other",
    expression: "MIT OR Apache-2.0",
    url: "https://github.com/rust-lang/rust",
    source: "https://github.com/rust-lang/rust",
    dir: null,
    authors: ["The Rust Project Developers"],
    note: "Compiled into every Rust program, Reviewer included.",
  });
}

/** SQLite, when libsqlite3-sys compiles its own copy in (`bundled`) rather than linking macOS's. */
function sqlite(metadata, closure) {
  const id = [...closure].find((pkgId) =>
    metadata.packages.some((pkg) => pkg.id === pkgId && pkg.name === "libsqlite3-sys"),
  );
  if (!id) return [];
  const features = metadata.resolve.nodes.find((node) => node.id === id).features;
  if (features.some((feature) => feature.includes("sqlcipher"))) {
    problems.push("libsqlite3-sys bundles SQLCipher, which has a license of its own: list it");
    return [];
  }
  if (!features.includes("bundled")) return [];
  const pkg = metadata.packages.find((candidate) => candidate.id === id);
  const header = path.join(path.dirname(pkg.manifest_path), "sqlite3", "sqlite3.h");
  const source = fs.readFileSync(header, "utf8");
  const version = source.match(/#define SQLITE_VERSION\s+"([^"]+)"/)?.[1];
  const blessing = source.match(
    /\*\* The author disclaims copyright[\s\S]*?never taking more than you give\./,
  )?.[0];
  if (!version || !blessing) fail(`couldn't read SQLite's version and notice from ${header}`);
  const notice = blessing.replace(/^\*\* ?/gm, "");
  const text = [
    "SQLite is in the public domain: https://www.sqlite.org/copyright.html",
    "",
    "Its source code carries this notice in place of a license:",
    "",
    notice,
  ].join("\n");
  return [
    {
      name: "SQLite",
      version,
      ecosystem: "other",
      license: "Public domain",
      url: "https://www.sqlite.org",
      files: [{ name: "Public-domain notice (sqlite3.h)", text: store(text) }],
      note: `Compiled into Reviewer by the libsqlite3-sys crate (${pkg.version}).`,
    },
  ];
}

// ── npm ────────────────────────────────────────────────────────────────────────────────────────

/**
 * Dev dependencies whose output ships: Tailwind writes the app's stylesheet, base styles
 * ("preflight") included; Vite puts a few hundred bytes of its own code in the bundle. `license`
 * trims a license file to what ships.
 */
const SHIPPED_DEV_PACKAGES = {
  "node_modules/tailwindcss": {
    note: "A build tool, but the stylesheet it generates (its preflight base styles included) is Reviewer's.",
  },
  "node_modules/vite": {
    note: "A build tool, but a few hundred bytes of its own code (the module-preload helper) are in Reviewer's bundle. Its LICENSE.md goes on with the licenses of the tools it bundles for building; those don't ship, so only Vite's own license is here.",
    // Vite's LICENSE.md: its own MIT license, then the licenses of what it bundles for building.
    license: (text) => text.split(/^# Licenses of bundled dependencies/m)[0],
  },
};

function npmPackages() {
  const lock = readJson(path.join(ROOT, "package-lock.json"));
  if (!lock.packages) fail("package-lock.json has no `packages`: run `npm install` with npm 7 or later");
  const seen = new Map();
  for (const [key, locked] of Object.entries(lock.packages)) {
    if (key === "" || locked.link) continue;
    const shipped = SHIPPED_DEV_PACKAGES[key];
    const note = shipped?.note;
    if (locked.dev && !shipped) continue;
    const name = locked.name ?? key.slice(key.lastIndexOf("node_modules/") + "node_modules/".length);
    const dir = path.join(ROOT, key);
    if (!fs.existsSync(path.join(dir, "package.json"))) {
      if (locked.optional) continue; // not installed on this platform, so not in the bundle
      fail(`${key} is missing: run \`npm ci\``);
    }
    const manifest = readJson(path.join(dir, "package.json"));
    if (manifest.version !== locked.version) {
      fail(
        `node_modules doesn't match package-lock.json (${name} is ${manifest.version}, the lockfile says ${locked.version}): run \`npm ci\``,
      );
    }
    if (!note && !hasRuntimeFiles(dir)) continue; // type declarations only
    const id = `${name}@${manifest.version}`;
    if (seen.has(id)) continue;
    const where = `npm package ${id}`;
    const expression = npmLicense(manifest);
    if (!expression) {
      problems.push(`${where}: no license in its package.json`);
      continue;
    }
    const npmPage = `https://www.npmjs.com/package/${name}/v/${manifest.version}`;
    seen.set(
      id,
      entry({
        where,
        name,
        version: manifest.version,
        ecosystem: "npm",
        expression,
        url: repositoryUrl(manifest.repository) ?? webUrl(manifest.homepage) ?? npmPage,
        source: npmPage,
        dir,
        authors: npmAuthors(manifest),
        note,
        trim: shipped?.license,
      }),
    );
  }
  return [...seen.values()];
}

function npmLicense(manifest) {
  if (typeof manifest.license === "string") return manifest.license;
  if (manifest.license?.type) return manifest.license.type;
  if (Array.isArray(manifest.licenses)) {
    return manifest.licenses.map((license) => license.type ?? license).join(" OR ");
  }
  return null;
}

/** `author`, else the `authors` some packages use (Tauri's), else `contributors`. */
function npmAuthors(manifest) {
  const people = manifest.author
    ? [manifest.author]
    : (manifest.authors ?? manifest.contributors ?? []);
  return (Array.isArray(people) ? people : [people])
    .map((person) => (typeof person === "string" ? person : person?.name))
    .filter(Boolean);
}

function hasRuntimeFiles(dir) {
  for (const item of fs.readdirSync(dir, { withFileTypes: true })) {
    if (item.name === "node_modules") continue;
    if (item.isDirectory() ? hasRuntimeFiles(path.join(dir, item.name)) : RUNTIME_FILE.test(item.name)) {
      return true;
    }
  }
  return false;
}

/** `git+https://github.com/a/b.git`, `github:a/b`, `a/b`, `{ url, directory }` → a web page. */
function repositoryUrl(repository) {
  if (!repository) return null;
  const raw = typeof repository === "string" ? repository : repository.url;
  if (!raw) return null;
  const shorthand = raw.match(/^(?:(github|gitlab|bitbucket):)?([\w.-]+\/[\w.-]+)$/);
  const base = shorthand
    ? `https://${{ gitlab: "gitlab.com", bitbucket: "bitbucket.org" }[shorthand[1]] ?? "github.com"}/${shorthand[2]}`
    : webUrl(raw.replace(/^git\+/, "").replace(/^(git|ssh):\/\/(git@)?/, "https://"));
  if (!base) return null;
  const directory = typeof repository === "object" ? repository.directory : null;
  return directory && base.startsWith("https://github.com/")
    ? `${base}/tree/HEAD/${directory}`
    : base;
}

function webUrl(url) {
  if (!url) return null;
  const clean = url
    .trim()
    .replace(/#.*$/, "")
    .replace(/\.git$/, "")
    .replace(/\/+$/, "");
  return /^https?:\/\//.test(clean) ? clean : null;
}

// ── Packages and their texts ───────────────────────────────────────────────────────────────────

/**
 * One package: its license checked against the lists, its license files read (or, without any,
 * the standard text of its license), and where its source is when its license asks for that.
 */
function entry({ where, name, version, ecosystem, expression, url, source, dir, authors, note, trim }) {
  let tree;
  try {
    tree = parseLicense(expression);
  } catch (error) {
    problems.push(`${where}: ${error.message}`);
    return null;
  }
  for (const { id, exception } of leaves(tree)) {
    if (exception && !EXCEPTIONS.has(exception)) {
      problems.push(`${where}: unknown license exception ${exception} in "${expression}"`);
    }
    if (PERMISSIVE.has(id) || SOURCE_AVAILABLE.has(id)) continue;
    problems.push(
      `${where}: ${COPYLEFT.test(id) ? "copyleft" : "unknown"} license ${id} in "${expression}"`,
    );
  }

  const taken = choose(tree);
  const files = dir ? licenseFiles(dir, trim) : [];
  let standardText = false;
  const notes = note ? [note] : [];
  if (files.length === 0) {
    standardText = true;
    const people = (authors ?? [])
      .map((author) => author.replace(/\s*[<(][^>)]*[>)]/g, "").trim()) // no emails or URLs
      .filter(Boolean);
    const holders = englishList(people);
    for (const license of taken) {
      const template = path.join(ROOT, TEMPLATES, `${license}.txt`);
      if (!fs.existsSync(template)) {
        problems.push(
          `${where} has no license file and ${TEMPLATES}/ has no standard text of ${license}: add ${license}.txt`,
        );
        continue;
      }
      const text = fs
        .readFileSync(template, "utf8")
        .replace("<copyright holders>", holders || `the ${name} authors`);
      files.push({ name: `${license} (standard text)`, text: store(text) });
    }
    const holdersPart = holders
      ? `, with ${holders} as the copyright holder${people.length > 1 ? "s" : ""}`
      : `, with its authors (it names none) as the copyright holders`;
    notes.push(
      dir
        ? `The ${ecosystem === "crate" ? "crate" : "package"} has no license file: this is the standard text of ${englishList(taken)}${holdersPart}.`
        : `Its license text here is the standard text of ${englishList(taken)}${holdersPart}.`,
    );
  }
  const record = {
    name,
    version,
    ecosystem,
    license: render(tree),
    url,
    files,
  };
  if (standardText) record.standardText = true;
  if (taken.includes("MPL-2.0")) record.source = source;
  if (notes.length) record.note = notes.join(" ");
  return record;
}

/** The package's license files; `trim` keeps the part of each that applies to what ships. */
function licenseFiles(dir, trim) {
  const files = [];
  for (const name of fs.readdirSync(dir).sort(compareText)) {
    if (!LICENSE_FILE.test(name) || NOT_A_TEXT.test(name)) continue;
    const file = path.join(dir, name);
    if (!fs.statSync(file).isFile()) continue;
    const raw = fs.readFileSync(file, "utf8");
    files.push({ name, text: store(trim ? trim(raw) : raw) });
  }
  return files;
}

/** Keeps a text once, however many packages carry it; returns its id. */
function store(raw) {
  const text = normalize(raw);
  const id = createHash("sha256").update(text).digest("hex").slice(0, 12);
  const existing = texts.get(id);
  if (existing !== undefined && existing !== text) fail(`two license texts share the id ${id}`);
  texts.set(id, text);
  return id;
}

/** Line endings and trailing whitespace only: the words stay as they are. */
function normalize(text) {
  return text
    .replace(/^﻿/, "")
    .replace(/\r\n?/g, "\n")
    .split("\n")
    .map((line) => line.trimEnd())
    .join("\n")
    .replace(/^\n+/, "")
    .trimEnd();
}

// ── SPDX license expressions ───────────────────────────────────────────────────────────────────

/**
 * Parses an SPDX license expression ("MIT OR Apache-2.0", "(MIT OR Apache-2.0) AND Unicode-3.0",
 * "Apache-2.0 WITH LLVM-exception"), and the older "MIT/Apache-2.0" some crates still use.
 */
function parseLicense(expression) {
  const tokens = expression.replace(/\s*\/\s*/g, " OR ").match(/[()]|[^\s()]+/g) ?? [];
  let at = 0;
  const keyword = (word) => {
    if (tokens[at]?.toUpperCase() !== word) return false;
    at++;
    return true;
  };
  const disjunction = () => {
    const terms = [conjunction()];
    while (keyword("OR")) terms.push(conjunction());
    return terms.length === 1 ? terms[0] : { or: terms };
  };
  const conjunction = () => {
    const terms = [term()];
    while (keyword("AND")) terms.push(term());
    return terms.length === 1 ? terms[0] : { and: terms };
  };
  const term = () => {
    const token = tokens[at++];
    if (token === "(") {
      const inner = disjunction();
      if (tokens[at++] !== ")") throw new Error(`unbalanced parentheses in "${expression}"`);
      return inner;
    }
    if (!token || token === ")" || /^(AND|OR|WITH)$/i.test(token)) {
      throw new Error(`"${expression}" isn't a license expression`);
    }
    const node = { id: token };
    if (keyword("WITH")) {
      node.exception = tokens[at++];
      if (!node.exception) throw new Error(`"${expression}" isn't a license expression`);
    }
    return node;
  };
  const tree = disjunction();
  if (at !== tokens.length) throw new Error(`"${expression}" isn't a license expression`);
  return tree;
}

function render(node, parent = null) {
  if (node.id) return node.exception ? `${node.id} WITH ${node.exception}` : node.id;
  const operator = node.or ? "OR" : "AND";
  const text = (node.or ?? node.and).map((term) => render(term, operator)).join(` ${operator} `);
  return parent && parent !== operator ? `(${text})` : text;
}

function leaves(node) {
  return node.id ? [node] : (node.or ?? node.and).flatMap(leaves);
}

/** The licenses Reviewer takes the package under: all of an `AND`, the preferred side of an `OR`. */
function choose(node) {
  if (node.id) return [node.exception ? `${node.id} WITH ${node.exception}` : node.id];
  if (node.and) return [...new Set(node.and.flatMap(choose))];
  const cost = (licenses) =>
    licenses.reduce((sum, license) => {
      const rank = PREFERENCE.indexOf(license);
      return sum + (rank === -1 ? PREFERENCE.length : rank);
    }, 0);
  return node.or.map(choose).sort((a, b) => cost(a) - cost(b))[0];
}

// ── Helpers ────────────────────────────────────────────────────────────────────────────────────

function summarize(data, bytes) {
  const byEcosystem = new Map();
  for (const pkg of data.packages) {
    const counts = byEcosystem.get(pkg.ecosystem) ?? new Map();
    counts.set(pkg.license, (counts.get(pkg.license) ?? 0) + 1);
    byEcosystem.set(pkg.ecosystem, counts);
  }
  console.log(
    `Wrote ${OUTPUT}: ${data.packages.length} packages, ${Object.keys(data.texts).length} distinct texts, ${(bytes / 1024).toFixed(0)} KB.`,
  );
  for (const [ecosystem, counts] of byEcosystem) {
    const total = [...counts.values()].reduce((sum, count) => sum + count, 0);
    console.log(`  ${ecosystem} (${total}):`);
    for (const [license, count] of [...counts].sort((a, b) => b[1] - a[1])) {
      console.log(`    ${String(count).padStart(4)}  ${license}`);
    }
  }
  const standard = data.packages.filter((pkg) => pkg.standardText);
  console.log(
    `  standard texts (no license file): ${standard.map((pkg) => `${pkg.name} ${pkg.version}`).join(", ") || "none"}`,
  );
  const withSource = data.packages.filter((pkg) => pkg.source);
  console.log(
    `  source links (MPL-2.0): ${withSource.map((pkg) => `${pkg.name} ${pkg.version}`).join(", ") || "none"}`,
  );
}

function run(command, args) {
  try {
    return execFileSync(command, args, {
      cwd: ROOT,
      encoding: "utf8",
      maxBuffer: 1 << 28,
      stdio: ["ignore", "pipe", "inherit"],
    });
  } catch (error) {
    fail(`\`${command} ${args.join(" ")}\` failed: ${error.message}`);
  }
}

function readJson(file) {
  return JSON.parse(fs.readFileSync(file, "utf8"));
}

function englishList(items) {
  if (items.length <= 1) return items.join("");
  return `${items.slice(0, -1).join(", ")} and ${items[items.length - 1]}`;
}

/** Code-unit order, the same on every machine (unlike `localeCompare`). */
function compareText(a, b) {
  return a < b ? -1 : a > b ? 1 : 0;
}

function compareVersions(a, b) {
  const left = a.split(/[.+-]/);
  const right = b.split(/[.+-]/);
  for (let i = 0; i < Math.max(left.length, right.length); i++) {
    const [x, y] = [left[i] ?? "", right[i] ?? ""];
    const order = /^\d+$/.test(x) && /^\d+$/.test(y) ? Number(x) - Number(y) : compareText(x, y);
    if (order) return order;
  }
  return 0;
}

function fail(message) {
  console.error(`\x1b[31merror:\x1b[0m ${message}`);
  process.exit(1);
}

main();
