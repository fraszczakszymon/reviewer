# Beyond GitHub

What Reviewer does that GitHub's own PR review doesn't, coolest first. Kept current as features land: when you build something GitHub doesn't offer, add it to its section here. Numbers in brackets are user stories in the product spec.

## 1. Guided view

- A generic, graph-led reading flow built from the code itself (tree-sitter, no LLM): new concepts first, then threads from entry points, adoption groups, removals, compositions, tests; an outline with relations (what a step uses and what uses it) and a neighbours panel; dependencies-first or entry-points-first (147–160).
- Each hunk shown once, whole, at the first step that touches it; later steps that only touch it fold in ("also …"), so the flow moves forward instead of sending you back (168).
- An optional, manually triggered LLM run: a summary, explanations of the non-obvious parts and look-closely flags, with the cost of every run shown and a Usage screen (184–, 143).

## 2. Viewed state ("applied"), finer and sturdier than GitHub's Viewed

- Per change block, not per file; a viewed hunk reads as the resulting code (faint tint), so the file turns into final code as you go; ⌥ peeks at the diff (36–42).
- Keyed on content, so it survives rebases, retargets and squash-merges, and carries across PRs in the repository with an "applied in #N" badge (43–48).
- A block reworked since you viewed it is labelled "Reopened" and reads as a plain diff of code: how you viewed it (red) against how it is now (green), the base out of the way (⌥ shows the diff against it, and the label says so) (25, 210, 211); one that only moved to a renamed file stays viewed (195).
- Progress as a percentage, a ring, hunks and lines left; viewed files collapse, and expand or collapse together (42, 142, 173).
- `v`: view the hunk and jump to the next unviewed one (40).
- Right-click a folder in the file tree to mark every file under it viewed at once (a folder of generated files), or a file on its own (223).
- A generated or lock file counts as one change, viewed in one go ("N hunks, viewed as one"), so a regenerated lockfile doesn't outweigh the real changes.

## 3. Drafts and offline mode

- Follow PRs: commits fetched into private refs in your own clone (never checked out; working copies untouched), metadata, conversations and threads cached; the whole review works offline (14–20).
- Images and videos in the description and comments are downloaded when you follow the PR (and when you refresh it) and show offline, private repositories included (no browser login to github.com needed); videos play in place (187).
- Background sync with "Sync now", a connection indicator (a crossed-out cloud offline, a green dot online, blinking while syncing), and a sync of the PR right after you publish (15–17, 167, 171).
- Reviews pinned to a revision: the code never changes under you; a banner counts what a newer revision changes; you move when you choose; earlier revisions survive force-pushes (21–24).
- Comments are local drafts, written offline (lines, ranges, suggestions, file comments; lines outside the diff become file comments with a quote and permalink), listed in one drafts panel across PRs (51–58).
- Moving to a new revision re-anchors drafts: unchanged ones carry over, the rest go through a triage flow (59–63).
- Replies, resolves and top-level comments queue offline in an outbox; "Send now" when online (70–73).
- Reactions queue too: an emoji added (or taken back) offline shows at once, dashed until it goes out with your review or "Send now"; clicking it again before then just drops it (209).
- Everything goes out as one review; a pending review you started on github.com is adopted (74–).

## 4. Reading (and speed)

- One continuous stream of every file, with sticky file and hunk headers; noise files (generated, lockfiles, `.gitattributes`, per-repository settings) collapsed, migrations never (27–34).
- One hunk at a time (focus mode), with `f` for the current file in full, keeping the hunk in place (162).
- ⌘F find across the whole PR (`git grep` on the reviewed commit; only matching files shown, opened and in full) or within the hunk shown (179).
- Keyboard-first: `j`/`k`, `n`/`p`, `v`, `f`, `c`, `o`, `r`, ⌥; `t`/`g` for Tree and Guided, `h` one hunk at a time, `s` the reading direction, `x` the viewed files; ⌘⇧S/D/O for the sidebar, drafts and outline; every button's tooltip shows its key (35, 40, 183–184).
- `j`/`k` (and the tree's `n`/`p`) walk back through where you went before moving on: after `v` skips viewed hunks or a jump from the tree, outline or Find, `k` returns to the hunk you came from, and `j` retraces your path (196).
- ⌘O in a PR finds any symbol (classes, functions, fields, constants, types…) or text in the whole repository at the reviewed head, and shows its file in a viewer over the review without disturbing it; the index is built in the background, by file content, offline, in 18 languages: Python, TypeScript, JavaScript, Java, Kotlin, Go, Rust, C, C++, C#, Swift, Ruby, PHP, Scala, Dart, Elixir, Lua, shell and Terraform (197, 198). ⌘⇧O finds any file of the repository by path the same way, IDE-style (`dir/name`, `name:line`), into the same viewer (199). Both work in a repository's view too, on the commit your clone has checked out, with no PR followed (201). From a file the PR changes, ⌘J jumps to its change in the review (224).
- A file in full reads as code, without `@@` lines or node labels between its hunks.
- In a narrow window the sidebar folds to a rail and the drafts panel and outline open over the code instead of squeezing it.
- Open the code in your editor at the line, at the reviewed commit (157–).
- Threads placed on your pinned revision (re-anchored), an Outdated section for the rest, and "Show in Changes" from a Discussions thread (64–66, 176).
- Right-click code to copy a link or permalink to the line, the selected lines or the file (172).
- Speed:
  - Everything opens from the local cache: no network on opening a PR, a list or a diff; the diff is computed by your local git, the Guided flow by a local parser.
  - The stream is virtualized: only the rows in view are drawn, with exact heights for code lines, so jumps stay accurate in diffs of thousands of lines.
  - Unchanged context and full files load lazily, per file, as you ask for them or scroll to them; syntax highlighting is cached per hunk.
  - The views of recently opened PRs stay mounted, so switching back is instant and keeps your scroll and expanded state; Home keeps its lists too.
  - Lists refreshing above what you're reading don't move it (scroll anchoring).

## 5. PRs, stacks and navigation

- Home: every open PR of every repository in one list with a title filter, and a Repositories tab to manage them (169, 178).
- Home's summary cards: Awaiting my review (assigned or asked by name, not approved yet), Needs review (unassigned, ready, no verdict yet: nobody picked them up), My approved PRs, My drafts, counted across every repository; a click sets the lists' filters (217, 222).
- Stacks as trees everywhere (lists, sidebar, the PR's stack dropdown); fold a stack to one PR; follow a whole stack at once (7, 9, 164, 177).
- A sidebar of followed PRs with badges (new revision, new replies, drafts to triage, unpublished drafts) and review status marks; resizable and collapsible (12–13, 163–167).
- A PR's whole stack, as a tree, from its title: each PR's #number, title, state and review status, its branch (click to copy), the one you're in highlighted; ⌘↑ / ⌘↓ walk the tree through the followed ones (170, 214, 216). Review status shows in the PR lists too.
- Assigning yourself from the PR list also follows the PR (161).
- Resting the pointer on a PR in a list shows where it stands: each reviewer's verdict and pending requests, author and assignees by name, how far your own review is, CI, conflicts with its base, size, branches and activity (205).
- ⌘-click a PR you don't follow to follow and open it; a title filter on every PR list; the trackpad's back swipe leaves a PR.

## 6. Safety

- Every GitHub call goes through a fixed catalog of operations, shown in Settings with the permission each needs; nothing else reaches GitHub (7, 147–156).
- Every write is recorded in an audit log; a read-only mode refuses writes before anything is sent.
- Your `gh` login, or a token kept in the macOS Keychain; secrets never in the database or logs.
- Viewed state stays on your machine, never mirrored to GitHub's Viewed flags (50).
- Settings shows what Reviewer keeps on your Mac (the database and its free space, downloaded files, each clone's private refs and the commits only they keep), with Compact; unfollowing clears a PR's refs and data (186).
- Clear your review of a PR (the PR's "⋯" menu, or right-click it in a PR list): what you viewed, what shows as viewed through other PRs (unviewed in this PR only), your drafts and queued replies go; the PR and its conversation stay (193, 206).
- A PR merged or closed over a day ago unfollows itself, cleanup included, unless unpublished drafts or queued replies hold it (190).
