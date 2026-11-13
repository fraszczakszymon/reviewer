# Reviewer

Personal, offline-first macOS desktop app for reviewing GitHub pull requests. Tauri 2 + Rust core + React 18 / TypeScript / Vite / Tailwind. Bundle id `io.fraszczakszymon.reviewer`.

## Source of truth

- Spec: `.scratch/reviewer-app/spec.md` (local and gitignored: it isn't part of the repository; when it's missing, the code, its doc comments and `docs/` are the reference). Read it before working; its **Language** section is the glossary. Use those terms in code and UI (change block, display hunk, applied, draft, outbox, revision, pinned revision, layer, node, …).
- `docs/beyond-github.md`: what Reviewer does beyond GitHub's own PR review. When you build something GitHub doesn't offer, add a line there (with its story number).
- Tickets: `.scratch/reviewer-app/issues/NN-<slug>.md` (local and gitignored too). From a git worktree, read them in the main checkout's `.scratch/`.
- Settled decisions in the spec are not up for re-litigation. If something is genuinely ambiguous, pick the option closest to the spec, note it in your report and in a code comment, and move on.

## Layout and ownership

| Path | Responsibility |
|---|---|
| `crates/reviewer-git` | All git work: fetch into `refs/reviewer/pr/<N>/…`, revisions (head, base, merge-base), three-dot diffs with rename detection via the `git` CLI, diff parsing, change block engine (zero-context blocks, normalization, identity), display hunk grouping, blob reads (gix), diff of diffs. Never checks anything out. |
| `crates/reviewer-testkit` | Script-built fixture repositories: a local "origin" serving `refs/pull/N/head`, stacks, rebases, squash-merges, retargets, merges into a parent branch, force-pushes, renames, binary and noise files. Used by every crate's tests. |
| `crates/reviewer-github` | Operation catalog (single source of truth), `Transport` trait (graphql / rest), `gh` CLI transport, typed client (one method per catalog operation), `FakeGitHub` at typed-operation level that records writes, response parsing. |
| `crates/reviewer-core` | The **core service API**: everything the UI can do, as plain Rust. Storage (SQLite), repository registry, follow/unfollow, review state, drafts, sync, publisher… It composes the other crates. Tests drive this API in-process. |
| `crates/reviewer-structure` | M3: tree-sitter parsing (Python, TS/TSX) on both sides of a change, symbol nodes, edges (references, containment, inheritance, old-side references), and the generic Guided flow (concepts, threads, adoption groups, removals, compositions, test placement). No layer rules or naming conventions. |
| `crates/reviewer-llm` | M4: Anthropic Messages API client (raw HTTPS), ordering-run schema and validation, pricing table and cost calculation, fake provider. |
| `src-tauri` | Thin Tauri shell: PATH enrichment, Tauri commands that call `reviewer-core`, Keychain access, window setup. No business logic. |
| `src/`, `index.html`, `package.json`, Vite/Tailwind config | React UI. A thin client over the Tauri commands. |

## Conventions

- **Library crates expose synchronous APIs.** The Tauri layer runs them off the main thread. Use `std::process::Command` for `git` and `gh`.
- **PATH is injected.** Anything that spawns a process accepts the PATH to use (the app passes the user's interactive-shell PATH so Finder launches work). Default to the inherited environment when none is given.
- **Errors:** one `thiserror` enum per crate; no panics or `unwrap` on anything that depends on user data, the network, git or GitHub. `reviewer-core` maps errors to messages a user can read.
- **Shared dependency versions** live in the root `[workspace.dependencies]`; crate-specific dependencies go in the crate's own `Cargo.toml`.
- **Hashing:** SHA-256, hex-encoded.
- **Never touch the user's working copy.** No checkout, no changes to HEAD, index or branches of any worktree. App refs live only under `refs/reviewer/`.
- **Secrets** (PAT, Anthropic key) only in the macOS Keychain, never in SQLite or logs.
- **Never** merge, push, close or edit PRs, labels, or GitHub's "Viewed" flags (assignees, catalog W9, are the one exception). Only catalog operations reach GitHub.

## Core wiring (how the crates come together)

- `reviewer-core` receives its GitHub client through `CoreConfig::github(Arc<dyn GitHub + Send + Sync>)`. The app uses the `gh` CLI client; tests use `reviewer_github::fake::FakeGitHub`. Never let a test reach the real GitHub.
- Every GitHub write is recorded in the audit log by the client's write observer: `Core::open` installs it on the `gh` client; an injected client needs `Core::audit_observer()` installed (the tests' `Scenario::open_core` does it). Wrap writes in `audit::scope(repo, number)` so entries name their PR.
- Git work goes through `reviewer-git` (`Git::new().with_path(..)` with the same PATH as `ToolEnv`, then `Repo::open`). Don't spawn `git` ad hoc in core for anything `reviewer-git` already does.
- New tables come from **append-only** migrations in `reviewer-core` (`storage/migrations/NNNN_*.sql` plus an entry in `migrations.rs`). Never edit a shipped migration. When agents work in parallel, each is told which migration numbers it may use.
- Each feature is a module in `reviewer-core` with its own `impl Core` block, a Tauri command per method in `src-tauri/src/commands.rs`, and a typed wrapper in `src/lib/core.ts`.
- Core behaviour tests use `reviewer-testkit` fixtures (real git) and `FakeGitHub`; seed the fake with the fixture's real OIDs.

## Testing

- Test external behaviour through public APIs (for `reviewer-core`, the core service API) and assert on what a user would see or what was sent to GitHub, not on internals.
- **Git is never mocked**: use `reviewer-testkit` fixture repos with real `git`.
- **GitHub is faked at the typed-operation level** (`FakeGitHub`); transport parsing is covered by contract tests on recorded responses.
- **The LLM is faked** in behaviour tests; the HTTP client has recorded-response contract tests.
- Tests make no network calls. Live checks, if any, are `#[ignore]` and opt-in.
- **Privacy:** fixtures and recorded responses must never contain data from the user's private or work repositories (logins, emails, org names, code). Synthesize them, or record from a public repository and sanitize.
- `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings` must pass before you finish.

## Commits

- Small, descriptive messages (`git: change block normalization and identity`).
- Do **not** add a `Co-Authored-By` trailer; the user wants commits authored by them only.
- Never push.
