#!/usr/bin/env node
// The update's manifest, for scripts/release.sh (README: "Releasing").
//
//   node scripts/updater-manifest.mjs --check   before building: the release can be made
//   node scripts/updater-manifest.mjs <dir>     after signing <dir>/Reviewer.app.tar.gz
//
// --check stops the release early when the update couldn't be published: tauri.conf.json has no
// real public key or no GitHub endpoint, or CHANGELOG.md has no section for this version.
//
// <dir> checks the signature in Reviewer.app.tar.gz.sig as the app's updater will: a minisign
// signature by the key whose public half is in tauri.conf.json, made for this version. Then it
// writes, next to it:
//   - latest.json: what the updater reads from .../releases/latest/download/latest.json (the
//     version, its notes from CHANGELOG.md, the archive's URL in this version's release, and
//     its signature);
//   - notes.md: the release's notes on GitHub (the same section, and a link to the changelog).
import { createHash, createPublicKey, verify } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const ARCHIVE = "Reviewer.app.tar.gz";
/** The only platform Reviewer is built for (Apple silicon). */
const PLATFORM = "darwin-aarch64";

function fail(message) {
  console.error(`error: ${message}`);
  process.exit(1);
}

const config = JSON.parse(readFileSync(join(ROOT, "src-tauri/tauri.conf.json"), "utf8"));
const version = config.version;
const updater = config.plugins?.updater ?? {};

/** owner/repo, from the endpoint: https://github.com/<owner>/<repo>/releases/latest/download/latest.json */
function repository() {
  const endpoints = updater.endpoints ?? [];
  const match =
    endpoints.length === 1 &&
    /^https:\/\/github\.com\/([^/]+\/[^/]+)\/releases\/latest\/download\/latest\.json$/.exec(
      endpoints[0],
    );
  if (!match) {
    fail(
      "tauri.conf.json's updater needs one endpoint, https://github.com/<owner>/<repo>/releases/latest/download/latest.json",
    );
  }
  return match[1];
}

/** The base64 inside a minisign key or signature file's line `index`, as bytes. */
function minisignLine(text, index, what) {
  const line = text.split("\n")[index];
  if (!line) fail(`${what} isn't in minisign's format`);
  return Buffer.from(line.trim(), "base64");
}

/** The public key in tauri.conf.json: its key id and an Ed25519 key. */
function publicKey() {
  const text = Buffer.from(updater.pubkey ?? "", "base64").toString("utf8");
  const bytes = text.startsWith("untrusted comment:") ? minisignLine(text, 1, "the public key") : null;
  if (!bytes || bytes.length !== 42 || bytes.subarray(0, 2).toString() !== "Ed") {
    fail("tauri.conf.json has no update public key yet: run scripts/updater-key.sh once");
  }
  const der = Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), bytes.subarray(10)]);
  return { id: bytes.subarray(2, 10), key: createPublicKey({ key: der, format: "der", type: "spki" }) };
}

/** This version's section of CHANGELOG.md, without its heading. */
function changelogSection() {
  const changelog = readFileSync(join(ROOT, "CHANGELOG.md"), "utf8");
  const lines = changelog.split("\n");
  const heading = (line) => line.startsWith("## ");
  const start = lines.findIndex(
    (line) => heading(line) && line.slice(3).split(/\s/)[0] === version,
  );
  if (start < 0) fail(`CHANGELOG.md has no section for ${version} ("## ${version} — <date>")`);
  const end = lines.findIndex((line, index) => index > start && heading(line));
  const section = lines.slice(start + 1, end < 0 ? undefined : end).join("\n").trim();
  if (!section) fail(`CHANGELOG.md's section for ${version} is empty`);
  return section;
}

/** Checks `signature` (the .sig file's text) over `data` the way the updater does. */
function checkSignature(data, signature, { id, key }) {
  const text = Buffer.from(signature.trim(), "base64").toString("utf8");
  const lines = text.split("\n");
  const sig = minisignLine(text, 1, "the signature");
  const trusted = lines[2]?.startsWith("trusted comment: ") ? lines[2].slice(17) : null;
  const global = minisignLine(text, 3, "the signature");
  if (sig.length !== 74 || trusted === null || global.length !== 64) {
    fail("the signature isn't in minisign's format");
  }
  const algorithm = sig.subarray(0, 2).toString();
  if (!sig.subarray(2, 10).equals(id)) {
    fail(
      "the update was signed with another key than the one in tauri.conf.json: the Keychain's update key doesn't match the app's",
    );
  }
  const signed = algorithm === "ED" ? createHash("blake2b512").update(data).digest() : data;
  if (!verify(null, signed, key, sig.subarray(10))) fail("the update's signature doesn't verify");
  if (!verify(null, Buffer.concat([sig.subarray(10), Buffer.from(trusted)]), key, global)) {
    fail("the signature's trusted comment doesn't verify");
  }
  const signedVersion = trusted
    .split("\t")
    .find((field) => field.startsWith("version:"))
    ?.slice(8);
  if (signedVersion !== version) {
    fail(`the update was signed for version ${signedVersion ?? "(none)"}, not ${version}`);
  }
}

const argument = process.argv[2];
if (!argument) fail("usage: updater-manifest.mjs --check | <directory with Reviewer.app.tar.gz>");

const repo = repository();
const pubkey = publicKey();
const notes = changelogSection();
if (argument === "--check") process.exit(0);

const dir = argument;
const archive = readFileSync(join(dir, ARCHIVE));
const signature = readFileSync(join(dir, `${ARCHIVE}.sig`), "utf8").trim();
checkSignature(archive, signature, pubkey);

const manifest = {
  version,
  notes,
  pub_date: new Date().toISOString().replace(/\.\d{3}Z$/, "Z"),
  platforms: {
    [PLATFORM]: {
      signature,
      url: `https://github.com/${repo}/releases/download/v${version}/${ARCHIVE}`,
    },
  },
};
writeFileSync(join(dir, "latest.json"), `${JSON.stringify(manifest, null, 2)}\n`);
writeFileSync(
  join(dir, "notes.md"),
  `${notes}\n\n\nFull changelog: [CHANGELOG.md](https://github.com/${repo}/blob/main/CHANGELOG.md)\n`,
);
console.log(`The update's signature verifies; wrote latest.json and notes.md for ${version}.`);
