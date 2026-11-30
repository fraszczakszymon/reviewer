# Reviewer

An offline-first macOS app for reviewing GitHub pull requests. It works on the clones you already have: follow a PR, and its commits, conversation and threads are kept on your machine, so the whole review works offline. You read the diff as one continuous stream (or as a guided flow built from the code's own structure), mark changes as viewed hunk by hunk, write comments as local drafts, and publish them as one GitHub review when you're ready.

## Requirements

- macOS 11 or later (the built app is for Apple Silicon).
- [`git`](https://git-scm.com) 2.40 or later on your shell's PATH (Homebrew, or Xcode's Command Line Tools).
- A local clone of each repository you review, with a github.com remote (GitHub Enterprise isn't supported). PRs are fetched into it with your own git credentials (an SSH key or a credential helper), which must work without a password prompt.
- Access to GitHub: the GitHub CLI [`gh`](https://cli.github.com), logged in (`gh auth login`), or a fine-grained personal access token kept in the macOS Keychain (Settings › GitHub access). With a token, `gh` isn't needed.
- To build: [Rust](https://rustup.rs) 1.88 or later (edition 2024, let chains) and [Node.js](https://nodejs.org) 18 or later.
- Optional: an Anthropic API key (kept in the Keychain) for the Guided view's LLM notes.

## Build and run

```sh
npm install
npm run tauri:dev                                   # run in development
npm run tauri build -- --debug --bundles app        # a debug Reviewer.app in target/debug/bundle/macos/
```

Then register a repository: pick any local folder of it (the main clone or one of its worktrees). Reviewer never checks anything out or touches your working copies; the commits it fetches live under `refs/reviewer/` in your clone.

## Tests

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
npx tsc --noEmit -p . && npm run build
```

Tests make no network calls: git runs for real on scripted fixture repositories, GitHub and the LLM are faked, and recorded GitHub responses are synthetic.

## Layout

| Path | What's there |
|---|---|
| `crates/reviewer-git` | All git work: fetching PRs into private refs, revisions, diffs, change blocks |
| `crates/reviewer-github` | The catalog of GitHub operations, the `gh` and token transports, a fake for tests |
| `crates/reviewer-core` | The app's service API: storage (SQLite), following, sync, review state, drafts, publishing |
| `crates/reviewer-structure` | The Guided view's engine: tree-sitter parsing and the reading flow |
| `crates/reviewer-llm` | The optional LLM run: Anthropic client, schema, pricing |
| `src-tauri` | The Tauri shell: commands, Keychain access, window |
| `src` | The React UI |

[`AGENTS.md`](AGENTS.md) has the conventions for working on the code.

## Safety

Every GitHub call goes through a fixed catalog of operations, listed in Settings with the permission each one needs; every write is recorded in an audit log, and a read-only mode refuses writes before anything is sent. Secrets (the GitHub token, the Anthropic key) live only in the macOS Keychain.

## License

[MIT](LICENSE) © 2026 Szymon Fraszczak. Use it, change it and share it however you like; keep the copyright notice.
