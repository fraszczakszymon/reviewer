# Beyond GitHub

What Reviewer does that GitHub's own PR review doesn't. Kept current as features land: when you build something GitHub doesn't offer, add it here. Numbers in brackets are user stories in the product spec.

**Offline and local**
- Follow PRs: commits fetched into private refs in your own clone (never checked out; working copies untouched), metadata, conversations and threads cached; the whole review works offline (14–20).
- Background sync with "Sync now", a connection indicator (airplane offline, green dot online, blinking while syncing), and a sync of the PR right after you publish (15–17, 167, 171).
- Reviews pinned to a revision: the code never changes under you; a banner counts what a newer revision changes; you move when you choose; earlier revisions survive force-pushes (21–24).

**Viewed state ("applied"), finer and sturdier than GitHub's Viewed**
- Per change block, not per file; a viewed hunk reads as the resulting code (faint tint), ⌥ peeks at the diff (36–42).
- Keyed on content, so it survives rebases, retargets and squash-merges, and carries across PRs in the repository with an "applied in #N" badge (43–48).
- A block that changed since you viewed it shows a diff of the diffs ("new" / "gone") (25, 174).
- Progress as a percentage, ring, hunks and lines left; viewed files collapse, and expand or collapse together (42, 142, 173).
- `v`: view the hunk and jump to the next unviewed one (40).

**Drafts, outbox and publishing**
- Comments are local drafts, written offline (lines, ranges, suggestions, file comments; lines outside the diff become file comments with a quote and permalink), listed in one drafts panel across PRs (51–58).
- Moving to a new revision re-anchors drafts: unchanged ones carry over, the rest go through a triage flow (59–63).
- Replies, resolves and top-level comments queue offline in an outbox; "Send now" when online (70–73).
- Everything goes out as one review; your pending review started on github.com is adopted (74–).

**Reading**
- One continuous, virtualized stream with sticky file and hunk headers; noise files (generated, lockfiles, `.gitattributes`, per-repository settings) collapsed, migrations never (27–34).
- One hunk at a time (focus mode), with `f` for the current file in full, keeping the hunk in place (162).
- ⌘F find across the whole PR (`git grep` on the reviewed commit; only matching files shown, opened and in full) or within the hunk shown (179).
- Keyboard-first: `j`/`k`, `n`/`p`, `v`, `f`, `c`, `o`, `r`, ⌥ (35, 40).
- Open the code in your editor at the line, at the reviewed commit (157–).
- Threads placed on your pinned revision (re-anchored), an Outdated section for the rest, and "Show in Changes" from a Discussions thread (64–66, 176).
- Right-click code to copy a link or permalink to the line, the selected lines or the file (172).

**Guided view (structure)**
- A generic, graph-led reading flow built from the code (tree-sitter): new concepts, threads from entry points, adoption groups, removals, compositions, tests; an outline with relations and a neighbours panel; reading direction (147–160).
- Each hunk shown once, whole, at the first step that touches it; later steps fold in ("also …") (168).
- An optional, manually triggered LLM run: summary, explanations, look-closely flags, with the cost of every run shown and a Usage screen (184–, 143).

**PRs, stacks and navigation**
- Home: every open PR of every repository in one list with a title filter, and a Repositories tab to manage them (169, 178).
- Stacks as trees everywhere (lists, sidebar, breadcrumb); fold a stack to one PR; follow a whole stack at once (7, 9, 164, 177).
- A sidebar of followed PRs with badges (new revision, new replies, drafts to triage, unpublished drafts) and review status marks; resizable and collapsible (12–13, 163–167).
- Review status on every PR of a stack in the breadcrumb, and in the PR lists (170).
- Assigning yourself from the PR list also follows the PR (161).

**GitHub access and safety**
- Every GitHub call goes through a fixed catalog of operations shown in Settings; every write is in an audit log; a read-only mode; `gh` login or a token kept in the Keychain (7, 147–156).
