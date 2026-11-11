//! Capturing anchors on a fixture PR's revision.

mod common;

use common::*;
use reviewer_anchor::{Anchor, DiffSide, Error, Selection};
use reviewer_github::{LineStart, ThreadAnchor};
use reviewer_testkit::write;

use DiffSide::{Left, Right};

#[test]
fn captures_text_context_block_and_diff_membership() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let anchor = rev1.right(21);
    assert_eq!(anchor.revision, rev1.revision);
    assert_eq!(anchor.path(), PATH);
    assert_eq!(
        (anchor.old_path.as_deref(), anchor.new_path.as_deref()),
        (Some(PATH), Some(PATH))
    );
    assert!(anchor.file_in_diff);
    let l = anchor.lines().unwrap();
    assert_eq!(l.text, ["    retry(conn)"]);
    assert_eq!(l.before, ["line 18", "line 19", "def fetch(conn):"]);
    assert_eq!(l.after, ["    return conn.read()", "line 21", "line 22"]);
    let block = l.block.as_ref().unwrap();
    assert_eq!(block.id, rev1.file(PATH).blocks[0].id);
    assert_eq!(block.start, 20);
    assert!(l.in_diff);
    assert_eq!(
        anchor.thread_anchor(),
        Some(ThreadAnchor::Line {
            line: 21,
            side: Right,
            start: None
        })
    );

    // A context line of the hunk: in the diff, but in no block.
    let context = rev1.right(19).lines().unwrap().clone();
    assert!(context.in_diff && context.block.is_none());

    // A range from context into the block takes the block it reaches.
    let range = rev1.capture(PATH, Selection::lines(Right, 18, 21));
    assert_eq!(range.lines().unwrap().block.as_ref().unwrap().start, 20);
    assert_eq!(
        range.thread_anchor(),
        Some(ThreadAnchor::Line {
            line: 21,
            side: Right,
            start: Some(LineStart {
                line: 18,
                side: Right
            })
        })
    );

    // The first lines of the file have fewer lines of context.
    assert_eq!(rev1.right(2).lines().unwrap().before, ["line 1"]);
    assert_eq!(rev1.right(42).lines().unwrap().after, Vec::<String>::new());
}

#[test]
fn capture_errors() {
    let s = session();
    s.fx.push_to_pr(s.pr, "new", vec![write("app/new.py", "x = 1\n")]);
    let rev1 = s.snapshot("rev1", &[]);
    let view = rev1.view();
    let capture = |path: &str, selection| Anchor::capture(&view, path, selection);

    assert_eq!(
        capture(PATH, Selection::lines(Right, 5, 4)),
        Err(Error::InvalidRange { start: 5, end: 4 })
    );
    assert_eq!(
        capture(PATH, Selection::line(Right, 0)),
        Err(Error::InvalidRange { start: 0, end: 0 })
    );
    assert_eq!(
        capture(PATH, Selection::line(Right, 43)),
        Err(Error::LineOutOfRange {
            path: PATH.into(),
            side: Right,
            line: 43
        })
    );
    assert_eq!(
        capture("app/new.py", Selection::line(Left, 1)),
        Err(Error::NoSuchSide {
            path: "app/new.py".into(),
            side: Left
        })
    );
    assert_eq!(
        capture("app/missing.py", Selection::File),
        Err(Error::FileNotFound {
            path: "app/missing.py".into()
        })
    );

    // Without file texts, lines outside the hunks are unknown.
    let bare = s.snapshot_without_texts("rev1");
    assert_eq!(
        Anchor::capture(&bare.view(), PATH, Selection::line(Right, 30)),
        Err(Error::TextUnavailable {
            path: PATH.into(),
            side: Right,
            line: 30
        })
    );
    let inside = bare.right(21);
    assert_eq!(inside.lines().unwrap(), rev1.right(21).lines().unwrap());
}

#[test]
fn anchors_round_trip_through_json() {
    let s = session();
    let rev1 = s.snapshot("rev1", &[]);
    let anchor = rev1.capture(PATH, Selection::lines(Left, 19, 20));
    let json = serde_json::to_string(&anchor).unwrap();
    assert!(json.contains("\"LEFT\""));
    assert_eq!(serde_json::from_str::<Anchor>(&json).unwrap(), anchor);
}
