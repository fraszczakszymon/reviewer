# Changelog

## 0.1.5 — 2026-12-02

### Changed
- A PR's Commits tab lists the newer commits your review doesn't have yet, marked "Pushed, not in your review yet": those of a newer revision (once a sync has found one, the one "Move" takes you to) and those you've pushed from your local branch. They become the revision's own when you move the review. Before, a commit you pushed disappeared from the list until then, and a newer revision's commits didn't show at all. "Not pushed" marks the commits no remote has, and a line says when a force-push replaced commits.

## 0.1.4 — 2026-12-02

### Added
- Click a commit in a PR's Commits tab to see only its changes, in the Tree view. ⌘F, `f` (full file), `h` (one hunk at a time) and ⌘O (the code as that commit left it) work there; ⌘← / ⌘→ (or `[` / `]`) step to the previous / next commit, and Esc goes back to the list where you left it.
- The commits you've made on your local copy of the PR's branch and haven't pushed yet show at the end of the Commits list, marked "Not pushed", and open like the others. If you've rewritten the branch locally (an amend, a rebase), the list says so.
- The back swipe (two fingers to the right) moves the view with your fingers, as in Safari: the view it goes back to shows underneath. Let go past a third of the width, or with a flick, to go back; short of that the view springs back. One swipe goes back once, however hard.

## 0.1.3 — 2026-12-01

### Added
- Reviewer updates itself. It checks GitHub for a newer release when it opens and every few hours. When there is one, the sidebar shows it, and a click opens its notes and "Install and Restart". The update is checked against Reviewer's own signing key before it replaces the app, and the restart waits for a sync or publish that's running. Settings › About checks on demand, or stops the automatic checks. This version still needs installing by hand; the ones after it come this way.

### Fixed
- On Home, ⌘R refreshes the PR list of every repository, as the Refresh button does. Before, only the first repository's list refreshed.

## 0.1.2 — 2026-12-01

### Added
- Settings › About: Reviewer's version and MIT license, and every piece of open-source software inside the app (Rust crates, npm packages, SQLite and the Rust standard library) with its full license text, searchable. The list is generated from the dependency tree, and a release stops if it's out of date.

## 0.1.1 — 2026-12-01

### Fixed
- Reviewer works with git 2.36 and later, including the git that comes with Xcode's Command Line Tools on macOS 14 and 15 (2.39). Before, every PR failed with `unknown option: --attr-source`, because the diff used an option that git only has from 2.42. Older gits now read `.gitattributes` from your clone's checkout instead of the PR's commit.

### Added
- Settings › System shows the version of git Reviewer uses, and a git older than 2.36 gets a warning saying what to install instead of failing later.

## 0.1.0 — 2026-11-30

The first release, signed with a Developer ID and notarized by Apple.

- **Guided view:** a reading order built from the code (new concepts, threads from each entry point, adoption, removals and tests) for Python, TypeScript, JavaScript, Go, Java, Kotlin, C# and PHP.
- **Viewed state per hunk** that survives rebases: a reworked hunk reopens and shows what changed since you viewed it; hold ⌥ for the diff against the base.
- **⌘O** finds any symbol, text or file in the repository and shows it without losing your place.
- **Offline drafts, replies and reactions** that wait in an outbox until you publish them as one review; `@` suggests people to mention, and links to other PRs open in Reviewer.
- **The keyboard for every step**: `j`/`k` between hunks, `v` to view and move on, ⌘F across the PR, ↑↓ and ↵ in the PR lists, ⌘↑/⌘↓ through a stack.
- **A fixed list of GitHub operations**, an audit log of every write, and a read-only mode; your GitHub login through the GitHub CLI or a fine-grained token kept in the Keychain.
