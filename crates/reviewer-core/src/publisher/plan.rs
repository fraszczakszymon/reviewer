//! What a publish sends, worked out once from the drafts and the summary: the preview shows it
//! and the publish sends it, so the two can't disagree.

use reviewer_anchor::{Anchor, DiffSide, LineAnchor};
use reviewer_github::{LineStart, RepoRef, ThreadAnchor};

use super::outbox::{self, OutboxPlan};
use super::{PreviewComment, PreviewPlacement, PublishRequest, ReviewEvent};
use crate::drafts::Draft;
use crate::follow::RevisionInfo;
use crate::outbox::OutboxItem;

/// Everything a publish sends, in order.
pub(super) struct Plan {
    /// W1's commit: the pinned head.
    pub commit_oid: String,
    /// W2, one per draft that becomes a review thread, in send order.
    pub threads: Vec<PlannedThread>,
    /// W4's body: the summary, then the drafts that can only be general comments.
    pub body: String,
    /// Every draft as it will be sent (threads first, then those in the summary).
    pub comments: Vec<PreviewComment>,
    /// The drafts this publish sends (and deletes once it's done).
    pub drafts: Vec<Draft>,
    /// Queued replies (W3), resolve actions (W7) and comments (W8) (ticket 18).
    pub outbox: OutboxPlan,
    /// A review is started and submitted (W1, W4): it has threads, replies or a summary, or it
    /// approves. Without one only queued resolve actions and comments go out.
    pub review: bool,
}

pub(super) struct PlannedThread {
    pub path: String,
    pub anchor: ThreadAnchor,
    pub body: String,
}

/// Works out what publishing `drafts` with `request` sends. `repo` and `pinned` give the
/// permalinks of drafts outside the diff; a general PR comment (converted in triage) links the
/// revision it was written on, found in `revisions`.
pub(super) fn plan(
    repo: &RepoRef,
    pinned: &RevisionInfo,
    revisions: &[RevisionInfo],
    drafts: Vec<Draft>,
    outbox_items: Vec<OutboxItem>,
    request: &PublishRequest,
) -> Plan {
    let mut threads = Vec::new();
    let mut comments = Vec::new();
    let mut general = Vec::new();
    for draft in &drafts {
        let lines = draft.anchor.lines();
        if draft.general {
            // No position on the pinned revision any more: the summary, with where it was
            // written (those lines, at that revision).
            let written_on = revisions
                .iter()
                .find(|revision| revision.number == draft.revision)
                .unwrap_or(pinned);
            let body = format!(
                "{}\n\n{}",
                quote(repo, written_on, &draft.anchor, lines),
                draft.body
            );
            general.push((draft, body));
            continue;
        }
        match draft.anchor.thread_anchor() {
            Some(anchor) => {
                let (placement, body) = match &anchor {
                    ThreadAnchor::Line { .. } => (PreviewPlacement::Line, draft.body.clone()),
                    // A file-level draft as it is; lines outside the diff get a quote and link.
                    ThreadAnchor::File => match lines {
                        None => (PreviewPlacement::File, draft.body.clone()),
                        Some(lines) => (
                            PreviewPlacement::File,
                            format!(
                                "{}\n\n{}",
                                quote(repo, pinned, &draft.anchor, Some(lines)),
                                draft.body
                            ),
                        ),
                    },
                };
                comments.push(preview(draft, placement, &body));
                threads.push(PlannedThread {
                    path: draft.path.clone(),
                    anchor: normalized(anchor),
                    body,
                });
            }
            // The file isn't part of the diff, so GitHub can't hold a thread on it: the comment
            // goes into the summary with its file and line reference.
            None => {
                let body = format!(
                    "{}\n\n{}",
                    quote(repo, pinned, &draft.anchor, lines),
                    draft.body
                );
                general.push((draft, body));
            }
        }
    }
    let summary = request.body.trim_end();
    let mut body = summary.to_owned();
    for (index, (draft, text)) in general.into_iter().enumerate() {
        if index == 0 && !summary.trim().is_empty() {
            body.push_str("\n\n---");
        }
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        body.push_str(&text);
        comments.push(preview(draft, PreviewPlacement::Summary, &text));
    }
    let outbox = outbox::plan(outbox_items);
    let review = !threads.is_empty()
        || !outbox.replies.is_empty()
        || !body.trim().is_empty()
        || request.event == ReviewEvent::Approve;
    Plan {
        commit_oid: pinned.head_oid.clone(),
        threads,
        body,
        comments,
        drafts,
        outbox,
        review,
    }
}

fn normalized(anchor: ThreadAnchor) -> ThreadAnchor {
    match anchor {
        ThreadAnchor::Line {
            line,
            side,
            start: Some(LineStart { line: start, .. }),
        } if start == line => ThreadAnchor::Line {
            line,
            side,
            start: None,
        },
        other => other,
    }
}

fn preview(draft: &Draft, placement: PreviewPlacement, body: &str) -> PreviewComment {
    PreviewComment {
        draft_id: draft.id,
        kind: draft.kind,
        placement,
        path: draft.path.clone(),
        side: draft.side,
        start_line: draft.start_line,
        end_line: draft.end_line,
        outside_diff: draft.outside_diff,
        general: draft.general,
        body: body.to_owned(),
    }
}

/// A link to the commented lines at the commit they were read on, then the lines themselves:
///
/// ````text
/// [`src/app.py`, lines 33–36](https://github.com/acme/widgets/blob/<head>/src/app.py#L33-L36)
///
/// ```
/// line 33
/// …
/// ```
/// ````
///
/// New (RIGHT) lines link to the pinned head, old (LEFT) ones to the merge base. A file-level
/// reference is just the link to the file.
pub(super) fn quote(
    repo: &RepoRef,
    pinned: &RevisionInfo,
    anchor: &Anchor,
    lines: Option<&LineAnchor>,
) -> String {
    let side = lines.map_or_else(
        || {
            if anchor.new_path.is_some() {
                DiffSide::Right
            } else {
                DiffSide::Left
            }
        },
        |lines| lines.side,
    );
    let (commit, path) = match side {
        DiffSide::Right => (&pinned.head_oid, anchor.new_path.as_deref()),
        DiffSide::Left => (&pinned.merge_base_oid, anchor.old_path.as_deref()),
    };
    let path = path.unwrap_or_else(|| anchor.path());
    let mut url = format!(
        "https://github.com/{}/{}/blob/{commit}/{}",
        repo.owner,
        repo.name,
        encode_path(path)
    );
    let Some(lines) = lines else {
        return format!("[`{path}`]({url})");
    };
    let label = {
        let range = if lines.start == lines.end {
            format!("line {}", lines.end)
        } else {
            format!("lines {}–{}", lines.start, lines.end)
        };
        match side {
            DiffSide::Right => range,
            DiffSide::Left => format!("old {range}"),
        }
    };
    if lines.start == lines.end {
        url.push_str(&format!("#L{}", lines.end));
    } else {
        url.push_str(&format!("#L{}-L{}", lines.start, lines.end));
    }
    let fence = "`".repeat(longest_backtick_run(&lines.text).max(2) + 1);
    format!(
        "[`{path}`, {label}]({url})\n\n{fence}\n{}\n{fence}",
        lines.text.join("\n")
    )
}

/// A path as it goes into a URL: segments percent-encoded, slashes kept.
fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// The longest run of backticks in `lines`, so the quote's fence can be longer.
fn longest_backtick_run(lines: &[String]) -> usize {
    lines
        .iter()
        .flat_map(|line| line.split(|c| c != '`'))
        .map(str::len)
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_encoded_for_urls() {
        assert_eq!(encode_path("src/app.py"), "src/app.py");
        assert_eq!(encode_path("docs/my notes#1.md"), "docs/my%20notes%231.md");
        assert_eq!(encode_path("é.txt"), "%C3%A9.txt");
    }

    #[test]
    fn fences_outgrow_the_quoted_backticks() {
        assert_eq!(longest_backtick_run(&["plain".into()]), 0);
        assert_eq!(longest_backtick_run(&["a ``` b".into(), "`x`".into()]), 3);
    }
}
