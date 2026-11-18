//! Attachments (R13): images and videos in a followed PR's description, reviews, conversation
//! and thread comments are downloaded by the sync, through a stub fetcher serving the fake
//! GitHub's uploads (no network), kept on disk, and read offline. Too-large files are recorded
//! and never downloaded again; offline downloads are retried on the next sync, failed ones a day
//! later; none of it ever fails the sync.
//!
//! Files put into comment boxes (story 194): kept on this Mac (offline too) in the same cache, so
//! comments show them; publishing or Send now uploads them (W11) before anything else is written
//! and sends GitHub's links. Files GitHub wouldn't take are refused when they're attached.
//!
//! The sweep (story 200): attachments nothing kept links any more are forgotten and their files
//! deleted, after unfollowing a PR and with the first background sync.

mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reviewer_core::{
    AttachmentFetchError, AttachmentFetcher, AttachmentKind, AttachmentStatus, CachedAttachment,
    Core, CoreError, LOCAL_LINK, NewOutboxItem, PublishRequest, RepositoryId, ReviewEvent,
    SyncReport, SyncStatus,
};
use reviewer_github::fake::{FakeGitHub, NewThread};
use reviewer_github::{
    Error as GitHubError, GitHub, OperationId, Permission, PrRef, ReviewState, UploadAttachment,
    WriteRequest,
};
use reviewer_testkit::write;
use support::scenario::Scenario;

const SCREENSHOT: &str = "5e1f0c2a-7b3d-4c8e-9a6f-0d2b4e6a8c10";
const DIAGRAM: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
const RECORDING: &str = "9c8b7a6f-5e4d-4c3b-8a29-1f0e9d8c7b6a";
const PHOTO: &str = "11111111-2222-4333-8444-555555555555";

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nsynthetic png";
const JPEG: &[u8] = b"\xFF\xD8\xFF\xE0synthetic jpeg";
const MP4: &[u8] = b"\0\0\0\x18ftypmp42synthetic mp4";

/// Serves the fake GitHub's uploads from the signed links R13 handed out, as
/// `private-user-images.githubusercontent.com` would; records every link it was asked for.
struct StubFetcher {
    github: FakeGitHub,
    offline: Mutex<bool>,
    /// Keys whose host answers with an error (an expired link, say).
    broken: Mutex<Vec<String>>,
    /// Sizes the host reports for keys, instead of the actual bytes' (a huge video).
    sizes: Mutex<HashMap<String, u64>>,
    requested: Mutex<Vec<String>>,
}

impl StubFetcher {
    fn new(github: &FakeGitHub) -> Arc<Self> {
        Arc::new(StubFetcher {
            github: github.clone(),
            offline: Mutex::new(false),
            broken: Mutex::default(),
            sizes: Mutex::default(),
            requested: Mutex::default(),
        })
    }

    fn set_offline(&self, offline: bool) {
        *self.offline.lock().unwrap() = offline;
    }

    /// The keys of the links fetched since the last call, sorted.
    fn take_requests(&self) -> Vec<String> {
        let mut keys: Vec<String> = std::mem::take(&mut *self.requested.lock().unwrap())
            .iter()
            .map(|url| {
                assert!(
                    url.starts_with("https://private-user-images.githubusercontent.com/"),
                    "{url}"
                );
                [SCREENSHOT, DIAGRAM, RECORDING, PHOTO]
                    .into_iter()
                    .find(|key| url.contains(key))
                    .expect("a known attachment")
                    .to_owned()
            })
            .collect();
        keys.sort();
        keys
    }
}

impl AttachmentFetcher for StubFetcher {
    fn fetch(
        &self,
        url: &str,
        _kind: AttachmentKind,
        max_bytes: u64,
    ) -> Result<Vec<u8>, AttachmentFetchError> {
        self.requested.lock().unwrap().push(url.to_owned());
        if *self.offline.lock().unwrap() {
            return Err(AttachmentFetchError::Offline(
                "could not resolve host".into(),
            ));
        }
        if self
            .broken
            .lock()
            .unwrap()
            .iter()
            .any(|key| url.contains(key))
        {
            return Err(AttachmentFetchError::Failed("HTTP 403 Forbidden".into()));
        }
        let declared = self
            .sizes
            .lock()
            .unwrap()
            .iter()
            .find(|(key, _)| url.contains(key.as_str()))
            .map(|(_, size)| *size);
        if let Some(size) = declared.filter(|size| *size > max_bytes) {
            return Err(AttachmentFetchError::TooLarge { bytes: Some(size) });
        }
        self.github
            .attachment_file(url)
            .ok_or_else(|| AttachmentFetchError::Failed("HTTP 404 Not Found".into()))
    }
}

fn asset(key: &str) -> String {
    format!("https://github.com/user-attachments/assets/{key}")
}

/// 2026-01-01T00:00:00Z plus `hours`.
fn hour(hours: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_767_225_600 + hours * 3600)
}

struct Setup {
    s: Scenario,
    core: Core,
    id: RepositoryId,
    pr: PrRef,
    fetcher: Arc<StubFetcher>,
}

/// PR #1, followed, then `place` adding its comments on the fake GitHub (they come with the
/// next refresh of the PR).
fn setup(place: impl FnOnce(&FakeGitHub, &PrRef)) -> Setup {
    let t = followed(|_, _| {});
    place(&t.s.github, &t.pr);
    t.s.github.clear_log();
    t
}

/// PR #1 with `place` adding its comments before following it; the GitHub log and the
/// downloads stay as following left them.
fn followed(place: impl FnOnce(&FakeGitHub, &PrRef)) -> Setup {
    let s = Scenario::new();
    s.fx.create_branch("fix", "main");
    s.fx.commit("fix", "fix", vec![write("fix.txt", "fix\n")]);
    assert_eq!(s.fx.open_pr("fix", "main"), 1);
    let pr = s.publish_with(1, |pr| pr.title("Fix").author("dave"));
    place(&s.github, &pr);
    let fetcher = StubFetcher::new(&s.github);
    let core = s.open_core_with(|config| config.attachment_fetcher(fetcher.clone()));
    let id = s.register(&core).id;
    core.follow_pull_request(id, 1).unwrap();
    Setup {
        s,
        core,
        id,
        pr,
        fetcher,
    }
}

/// Refreshes PR #1 on its own (its header's Refresh, ⌘R), as if the clock said `at`.
fn refresh_at(t: &Setup, at: SystemTime) -> SyncReport {
    let report = t
        .core
        .sync_followed_pull_request_at(t.id, 1, at)
        .expect("refresh");
    assert_eq!(report.status, SyncStatus::Online, "{report:?}");
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    report
}

fn cached(core: &Core, keys: &[&str]) -> Vec<CachedAttachment> {
    let keys: Vec<String> = keys.iter().map(|key| key.to_string()).collect();
    core.cached_attachments(&keys).unwrap()
}

fn statuses(core: &Core, keys: &[&str]) -> Vec<(String, AttachmentStatus)> {
    cached(core, keys)
        .into_iter()
        .map(|a| (a.key, a.status))
        .collect()
}

fn r13_reads(github: &FakeGitHub) -> usize {
    github
        .read_operations()
        .iter()
        .filter(|op| **op == OperationId::R13)
        .count()
}

#[test]
fn following_downloads_attachments_from_every_kind_of_comment_and_they_read_offline() {
    let t = followed(|gh, pr| {
        gh.add_attachment(SCREENSHOT, "png", PNG);
        gh.add_attachment(DIAGRAM, "jpg", JPEG);
        gh.add_attachment(RECORDING, "mp4", MP4);
        gh.add_attachment(PHOTO, "png", PNG);
        gh.set_body(
            pr,
            &format!(
                "Fixes it.\n\n<img width=\"310\" alt=\"image\" src=\"{}\" />",
                asset(SCREENSHOT)
            ),
        );
        gh.add_review(
            pr,
            "bob",
            ReviewState::Commented,
            &format!("Looks like this for me:\n\n![diagram]({})", asset(DIAGRAM)),
        );
        // A video is a bare link on its own line.
        gh.add_conversation_comment(
            pr,
            "alice",
            &format!("Recording:\n\n{}\n", asset(RECORDING)),
        );
        gh.add_thread(
            pr,
            NewThread::file(
                "fix.txt",
                &format!("Like this?\n\n![photo]({})", asset(PHOTO)),
            )
            .by("carol"),
        );
        // The same screenshot again is the same file.
        gh.add_conversation_comment(pr, "dave", &format!("![again]({})", asset(SCREENSHOT)));
    });
    let all = [SCREENSHOT, DIAGRAM, RECORDING, PHOTO];
    // Following brought them: one R13 read, then each file once.
    assert_eq!(r13_reads(&t.s.github), 1);
    let mut expected = all.map(str::to_owned).to_vec();
    expected.sort();
    assert_eq!(t.fetcher.take_requests(), expected);

    let found = cached(
        &t.core,
        &[&SCREENSHOT.to_uppercase(), DIAGRAM, RECORDING, PHOTO],
    );
    let summary: Vec<_> = found
        .iter()
        .map(|a| {
            (
                a.key.as_str(),
                a.status,
                a.kind,
                a.content_type.as_deref(),
                a.bytes,
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (
                SCREENSHOT,
                AttachmentStatus::Stored,
                Some(AttachmentKind::Image),
                Some("image/png"),
                Some(PNG.len() as u64)
            ),
            (
                DIAGRAM,
                AttachmentStatus::Stored,
                Some(AttachmentKind::Image),
                Some("image/jpeg"),
                Some(JPEG.len() as u64)
            ),
            (
                RECORDING,
                AttachmentStatus::Stored,
                Some(AttachmentKind::Video),
                Some("video/mp4"),
                Some(MP4.len() as u64)
            ),
            (
                PHOTO,
                AttachmentStatus::Stored,
                Some(AttachmentKind::Image),
                Some("image/png"),
                Some(PNG.len() as u64)
            ),
        ]
    );
    // The files are on disk, absolute, named by key.
    for (attachment, bytes) in found.iter().zip([PNG, JPEG, MP4, PNG]) {
        let path = std::path::Path::new(attachment.path.as_deref().unwrap());
        assert!(path.is_absolute());
        assert!(path.ends_with(format!(
            "attachments/{}.{}",
            attachment.key,
            match attachment.kind {
                Some(AttachmentKind::Video) => "mp4",
                _ if attachment.content_type.as_deref() == Some("image/jpeg") => "jpg",
                _ => "png",
            }
        )));
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    // Stored attachments aren't asked about again when the PR is refreshed.
    t.s.github.clear_log();
    refresh_at(&t, hour(1));
    assert_eq!(r13_reads(&t.s.github), 0);
    assert!(t.fetcher.take_requests().is_empty());

    // Offline, they're all still there; the sync reports offline and changes nothing.
    t.s.set_offline(true);
    let report = t.core.sync_followed_pull_requests_at(hour(2)).unwrap();
    assert_eq!(report.status, SyncStatus::Offline);
    assert_eq!(cached(&t.core, &all).len(), 4);
    // Keys nobody linked are unknown.
    assert!(cached(&t.core, &["00000000-0000-4000-8000-000000000000"]).is_empty());
}

#[test]
fn a_new_comment_with_an_attachment_comes_with_refreshing_its_pr() {
    let t = setup(|gh, _| gh.add_attachment(SCREENSHOT, "png", PNG));
    refresh_at(&t, hour(0));
    assert_eq!(r13_reads(&t.s.github), 0);

    t.s.github
        .add_conversation_comment(&t.pr, "alice", &format!("![shot]({})", asset(SCREENSHOT)));
    refresh_at(&t, hour(1));
    assert_eq!(t.fetcher.take_requests(), [SCREENSHOT]);
    assert_eq!(
        statuses(&t.core, &[SCREENSHOT]),
        [(SCREENSHOT.to_owned(), AttachmentStatus::Stored)]
    );
    // The PR's conversation still shows the comment, with its markdown as written.
    let conversation = t.core.conversation(t.id, 1).unwrap();
    assert!(
        conversation
            .items
            .iter()
            .any(|item| item.body.contains(&asset(SCREENSHOT)))
    );
}

#[test]
fn a_video_too_large_is_recorded_and_never_downloaded_again() {
    const EIGHTY_MB: u64 = 80 * 1024 * 1024;
    let t = setup(|gh, pr| {
        gh.add_attachment(RECORDING, "mov", MP4);
        gh.add_conversation_comment(pr, "alice", &format!("{}\n", asset(RECORDING)));
    });
    t.fetcher
        .sizes
        .lock()
        .unwrap()
        .insert(RECORDING.to_owned(), EIGHTY_MB);

    refresh_at(&t, hour(0));
    assert_eq!(t.fetcher.take_requests(), [RECORDING]);
    let found = cached(&t.core, &[RECORDING]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].status, AttachmentStatus::TooLarge);
    assert_eq!(found[0].kind, Some(AttachmentKind::Video));
    assert_eq!(found[0].bytes, Some(EIGHTY_MB));
    assert_eq!(found[0].path, None);

    // Not even days later.
    t.s.github.clear_log();
    refresh_at(&t, hour(24 * 7));
    assert_eq!(r13_reads(&t.s.github), 0);
    assert!(t.fetcher.take_requests().is_empty());
}

#[test]
fn a_download_that_found_the_host_offline_is_tried_on_the_next_refresh() {
    let t = setup(|gh, pr| {
        gh.add_attachment(SCREENSHOT, "png", PNG);
        gh.add_attachment(PHOTO, "png", PNG);
        gh.add_conversation_comment(
            pr,
            "alice",
            &format!("![a]({})\n![b]({})", asset(SCREENSHOT), asset(PHOTO)),
        );
    });
    t.fetcher.set_offline(true);
    refresh_at(&t, hour(0));
    assert_eq!(r13_reads(&t.s.github), 1);
    assert!(!t.fetcher.take_requests().is_empty());
    // Nothing recorded: not even a failure.
    assert!(cached(&t.core, &[SCREENSHOT, PHOTO]).is_empty());

    // Back online a few minutes later: fresh links, downloaded.
    t.fetcher.set_offline(false);
    refresh_at(&t, hour(0) + Duration::from_secs(180));
    assert_eq!(r13_reads(&t.s.github), 2);
    assert_eq!(t.fetcher.take_requests(), [PHOTO, SCREENSHOT]);
    assert_eq!(cached(&t.core, &[SCREENSHOT, PHOTO]).len(), 2);
}

#[test]
fn failures_are_recorded_tried_again_a_day_later_and_never_fail_the_refresh() {
    const NEVER_UPLOADED: &str = "00000000-0000-4000-8000-000000000000";
    let t = setup(|gh, pr| {
        gh.add_attachment(SCREENSHOT, "png", PNG);
        gh.add_attachment(PHOTO, "png", b"<!DOCTYPE html> not a png");
        gh.add_conversation_comment(
            pr,
            "alice",
            &format!(
                "![shot]({})\n![photo]({})\n![gone]({})",
                asset(SCREENSHOT),
                asset(PHOTO),
                asset(NEVER_UPLOADED)
            ),
        );
    });
    t.fetcher.broken.lock().unwrap().push(SCREENSHOT.to_owned());

    // An expired link, a file that isn't what it says, and a link GitHub doesn't render as an
    // attachment: all recorded as failed, and the sync is fine.
    refresh_at(&t, hour(0));
    assert_eq!(t.fetcher.take_requests(), [PHOTO, SCREENSHOT]);
    let failed = |key: &str| (key.to_owned(), AttachmentStatus::Failed);
    assert_eq!(
        statuses(&t.core, &[SCREENSHOT, PHOTO, NEVER_UPLOADED]),
        [failed(SCREENSHOT), failed(PHOTO), failed(NEVER_UPLOADED)]
    );
    assert!(cached(&t.core, &[PHOTO])[0].path.is_none());

    // Not again the same day.
    t.s.github.clear_log();
    refresh_at(&t, hour(23));
    assert_eq!(r13_reads(&t.s.github), 0);
    assert!(t.fetcher.take_requests().is_empty());

    // A day later they're tried again, and the screenshot's link works now.
    t.fetcher.broken.lock().unwrap().clear();
    refresh_at(&t, hour(25));
    assert_eq!(r13_reads(&t.s.github), 1);
    assert_eq!(t.fetcher.take_requests(), [PHOTO, SCREENSHOT]);
    assert_eq!(
        statuses(&t.core, &[SCREENSHOT, PHOTO, NEVER_UPLOADED]),
        [
            (SCREENSHOT.to_owned(), AttachmentStatus::Stored),
            failed(PHOTO),
            failed(NEVER_UPLOADED)
        ]
    );
}

#[test]
fn github_refusing_the_links_is_recorded_while_github_being_unreachable_is_not() {
    let t = setup(|gh, pr| {
        gh.add_attachment(SCREENSHOT, "png", PNG);
        gh.add_conversation_comment(pr, "alice", &format!("![shot]({})", asset(SCREENSHOT)));
    });
    // Rate limited (or offline, or GitHub having trouble): asked again on the next sync.
    t.s.github.fail_next(
        OperationId::R13,
        GitHubError::RateLimited {
            message: "API rate limit exceeded".into(),
            retry_after_secs: None,
            reset_at: None,
        },
    );
    refresh_at(&t, hour(0));
    assert!(cached(&t.core, &[SCREENSHOT]).is_empty());
    assert!(t.fetcher.take_requests().is_empty());

    // Refused: recorded, and asked again a day later.
    t.s.github.fail_next(
        OperationId::R13,
        GitHubError::Forbidden {
            message: "Resource not accessible".into(),
            accepted_permissions: None,
        },
    );
    refresh_at(&t, hour(1));
    assert_eq!(
        statuses(&t.core, &[SCREENSHOT]),
        [(SCREENSHOT.to_owned(), AttachmentStatus::Failed)]
    );
    refresh_at(&t, hour(26));
    assert_eq!(
        statuses(&t.core, &[SCREENSHOT]),
        [(SCREENSHOT.to_owned(), AttachmentStatus::Stored)]
    );
    assert_eq!(t.s.github.write_operations(), []);
}

#[test]
fn a_stored_file_that_went_missing_is_downloaded_again() {
    let t = setup(|gh, pr| {
        gh.add_attachment(SCREENSHOT, "png", PNG);
        gh.add_conversation_comment(pr, "alice", &format!("![shot]({})", asset(SCREENSHOT)));
    });
    refresh_at(&t, hour(0));
    let path = cached(&t.core, &[SCREENSHOT])[0].path.clone().unwrap();
    t.fetcher.take_requests();

    std::fs::remove_file(&path).unwrap();
    assert!(cached(&t.core, &[SCREENSHOT]).is_empty());
    refresh_at(&t, hour(1));
    assert_eq!(t.fetcher.take_requests(), [SCREENSHOT]);
    assert_eq!(std::fs::read(&path).unwrap(), PNG);
}

#[test]
fn the_background_sync_downloads_no_attachments() {
    let t = setup(|gh, pr| {
        gh.add_attachment(SCREENSHOT, "png", PNG);
        gh.add_conversation_comment(pr, "alice", &format!("![shot]({})", asset(SCREENSHOT)));
    });

    // The background sync brings the comment, not its attachment.
    let report = t.core.sync_followed_pull_requests_at(hour(0)).unwrap();
    assert_eq!(report.status, SyncStatus::Online);
    assert_eq!(r13_reads(&t.s.github), 0);
    assert!(t.fetcher.take_requests().is_empty());
    assert!(cached(&t.core, &[SCREENSHOT]).is_empty());

    // Refreshing the PR does.
    refresh_at(&t, hour(1));
    assert_eq!(t.fetcher.take_requests(), [SCREENSHOT]);
    assert_eq!(
        statuses(&t.core, &[SCREENSHOT]),
        [(SCREENSHOT.to_owned(), AttachmentStatus::Stored)]
    );
}

// ─── Files put into comment boxes (story 194; W11) ──────────────────────────────────────────────

fn uploads(github: &FakeGitHub) -> Vec<UploadAttachment> {
    github
        .writes()
        .into_iter()
        .filter_map(|write| match write.request {
            WriteRequest::UploadAttachment(upload) => Some(upload),
            _ => None,
        })
        .collect()
}

fn submitted_body(github: &FakeGitHub) -> String {
    github
        .writes()
        .into_iter()
        .find_map(|write| match write.request {
            WriteRequest::SubmitReview(submit) => Some(submit.body),
            _ => None,
        })
        .expect("a submitted review")
}

fn summary(body: &str) -> PublishRequest {
    PublishRequest {
        body: body.into(),
        event: ReviewEvent::Comment,
    }
}

#[test]
fn a_pasted_file_stays_on_this_mac_until_publishing_uploads_it() {
    let t = setup(|_, _| {});
    let database_id =
        t.s.github
            .repository(&t.pr.repo)
            .unwrap()
            .database_id
            .unwrap();
    t.s.github.clear_log();

    // Offline: it's kept here, and comments show it from here.
    t.s.github.set_offline(true);
    let image = t
        .core
        .attach_file(t.id, 1, "/Users/me/Desktop/Screen Shot.png", PNG)
        .unwrap();
    let video = t.core.attach_file(t.id, 1, "demo.MP4", MP4).unwrap();
    assert_eq!(image.kind, AttachmentKind::Image);
    assert_eq!(
        image.markdown,
        format!("![Screen Shot]({LOCAL_LINK}{})", image.key)
    );
    // A video embeds as its link on a line of its own.
    assert_eq!(video.markdown, format!("{LOCAL_LINK}{}", video.key));
    let stored = cached(&t.core, &[image.key.as_str(), video.key.as_str()]);
    assert_eq!(
        stored
            .iter()
            .map(|a| (a.status, a.kind))
            .collect::<Vec<_>>(),
        vec![
            (AttachmentStatus::Stored, Some(AttachmentKind::Image)),
            (AttachmentStatus::Stored, Some(AttachmentKind::Video)),
        ]
    );
    assert_eq!(
        std::fs::read(stored[0].path.as_ref().unwrap()).unwrap(),
        PNG
    );
    assert!(t.s.github.writes().is_empty());
    assert!(t.s.github.reads().is_empty());

    // Publishing uploads them before anything else and sends GitHub's links.
    t.s.github.set_offline(false);
    let body = format!("Like this?\n\n{}\n\n{}\n", image.markdown, video.markdown);
    t.core.publish_review(t.id, 1, &summary(&body)).unwrap();
    let operations: Vec<OperationId> =
        t.s.github
            .writes()
            .iter()
            .map(|write| write.request.operation())
            .collect();
    assert_eq!(
        operations,
        vec![
            OperationId::W11,
            OperationId::W11,
            OperationId::W1,
            OperationId::W4
        ]
    );
    assert_eq!(
        uploads(&t.s.github),
        vec![
            UploadAttachment {
                repository_database_id: database_id,
                name: "Screen Shot.png".into(),
                content_type: "image/png".into(),
                bytes: PNG.len() as u64,
            },
            UploadAttachment {
                repository_database_id: database_id,
                name: "demo.MP4".into(),
                content_type: "video/mp4".into(),
                bytes: MP4.len() as u64,
            },
        ]
    );
    let sent = submitted_body(&t.s.github);
    assert!(!sent.contains(LOCAL_LINK), "{sent}");
    let remote: Vec<String> =
        t.s.github
            .writes()
            .iter()
            .filter(|write| write.request.operation() == OperationId::W11)
            .map(|write| write.result.clone().unwrap())
            .collect();
    assert_eq!(
        sent,
        format!(
            "Like this?\n\n![Screen Shot]({})\n\n{}",
            remote[0], remote[1]
        )
    );

    // The published comment shows them from this Mac: refreshing downloads nothing.
    refresh_at(&t, hour(1));
    assert_eq!(t.fetcher.take_requests(), Vec::<String>::new());
    let remote_keys: Vec<String> = remote
        .iter()
        .map(|url| url.rsplit('/').next().unwrap().to_owned())
        .collect();
    let keys: Vec<&str> = remote_keys.iter().map(String::as_str).collect();
    assert_eq!(
        statuses(&t.core, &keys),
        vec![
            (remote_keys[0].clone(), AttachmentStatus::Stored),
            (remote_keys[1].clone(), AttachmentStatus::Stored),
        ]
    );

    // Uploaded once: sending its link again reuses GitHub's.
    t.s.github.clear_log();
    t.core
        .send_now(
            t.id,
            1,
            &NewOutboxItem::Comment {
                body: format!("Again: {}", image.markdown),
            },
        )
        .unwrap();
    assert!(uploads(&t.s.github).is_empty());
    let comments = t.s.github.conversation_on(&t.pr);
    assert_eq!(
        comments.last().unwrap().body,
        format!("Again: ![Screen Shot]({})", remote[0])
    );

    let audit = t.core.audit_log(20).unwrap();
    let entry = audit
        .iter()
        .find(|e| e.summary.starts_with("upload demo.MP4"))
        .unwrap();
    assert_eq!(entry.operation, "W11");
    assert_eq!(
        entry.repository.as_deref(),
        Some(t.pr.repo.to_string().as_str())
    );
    assert_eq!(entry.number, Some(1));
    assert_eq!(
        entry.summary,
        "upload demo.MP4 (video/mp4, 1 KB) for a comment"
    );
}

#[test]
fn files_github_wouldnt_take_are_refused_when_attached() {
    let t = setup(|_, _| {});
    let refused = |name: &str, bytes: &[u8]| match t.core.attach_file(t.id, 1, name, bytes) {
        Err(CoreError::InvalidAttachment { message }) => message,
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(
        refused("notes.txt", b"hello"),
        "notes.txt can't be attached: only images (PNG, JPEG, GIF, WebP, SVG) and videos (MP4, MOV, WebM) can."
    );
    assert_eq!(
        refused("shot.png", b"<!DOCTYPE html>"),
        "shot.png isn't the image its name says (PNG)."
    );
    let mut huge = PNG.to_vec();
    huge.resize(11 * 1024 * 1024, 0);
    assert_eq!(
        refused("huge.png", &huge),
        "huge.png is 11 MB; GitHub takes images up to 10 MB."
    );
    assert_eq!(refused("empty.gif", b""), "empty.gif is empty.");
    assert!(t.s.github.writes().is_empty());
    assert!(t.s.github.reads().is_empty());
}

#[test]
fn a_file_github_wont_take_or_that_is_gone_stops_the_publish_with_nothing_written() {
    let t = setup(|_, _| {});
    let image = t.core.attach_file(t.id, 1, "shot.png", PNG).unwrap();
    let body = format!("See {}", image.markdown);

    // Read access: GitHub wouldn't take it, so it isn't sent, and neither is the review.
    t.s.github
        .set_permission(&t.pr.repo, Some(Permission::Read));
    let error = t.core.publish_review(t.id, 1, &summary(&body)).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!(
            "Reviewer couldn't upload shot.png: GitHub only takes images and videos from people who can write to {}. Nothing was sent.",
            t.pr.repo
        )
    );
    assert!(t.s.github.writes().is_empty());

    // GitHub didn't say (a GitHub App's token), then refused it: still nothing else written.
    t.s.github.set_permission(&t.pr.repo, None);
    let error = t.core.publish_review(t.id, 1, &summary(&body)).unwrap_err();
    assert!(
        error.to_string().starts_with(&format!(
            "Reviewer couldn't upload shot.png: GitHub refused the upload to {}.",
            t.pr.repo
        )),
        "{error}"
    );
    let operations: Vec<OperationId> =
        t.s.github
            .writes()
            .iter()
            .map(|write| write.request.operation())
            .collect();
    assert_eq!(operations, vec![OperationId::W11]);

    // A link to a file that isn't on this Mac (made up, or cleaned away).
    t.s.github
        .set_permission(&t.pr.repo, Some(Permission::Write));
    t.s.github.clear_log();
    let made_up = format!("See ![x]({LOCAL_LINK}00000000-0000-4000-8000-000000000001)");
    let error = t
        .core
        .publish_review(t.id, 1, &summary(&made_up))
        .unwrap_err();
    assert!(
        error
            .to_string()
            .starts_with("An image or video in what you're sending isn't on this Mac any more."),
        "{error}"
    );
    let path = cached(&t.core, &[image.key.as_str()])[0]
        .path
        .clone()
        .unwrap();
    std::fs::remove_file(path).unwrap();
    assert!(t.core.publish_review(t.id, 1, &summary(&body)).is_err());
    assert!(t.s.github.writes().is_empty());
}

#[test]
fn the_sweep_deletes_what_only_unfollowed_prs_linked() {
    let t = followed(|gh, pr| {
        gh.add_attachment(SCREENSHOT, "png", PNG);
        gh.add_attachment(RECORDING, "mp4", MP4);
        gh.set_body(pr, &format!("Before:\n\n![shot]({})", asset(SCREENSHOT)));
        gh.add_conversation_comment(pr, "alice", &format!("{}\n", asset(RECORDING)));
    });
    // PR #2 shows the same screenshot.
    t.s.fx.create_branch("more", "main");
    t.s.fx
        .commit("more", "more", vec![write("more.txt", "more\n")]);
    assert_eq!(t.s.fx.open_pr("more", "main"), 2);
    let second = t.s.publish_with(2, |pr| pr.title("More").author("dave"));
    t.s.github
        .set_body(&second, &format!("Same: ![shot]({})", asset(SCREENSHOT)));
    t.core.follow_pull_request(t.id, 2).unwrap();
    // A file put into a comment box of PR #1, not saved anywhere yet.
    let pasted = t.core.attach_file(t.id, 1, "pasted.png", PNG).unwrap();
    let stored = |key: &str| {
        cached(&t.core, &[key])
            .first()
            .and_then(|a| a.path.clone())
            .map(std::path::PathBuf::from)
    };
    let recording = stored(RECORDING).expect("downloaded");
    let screenshot = stored(SCREENSHOT).expect("downloaded");
    let dir = recording.parent().unwrap().to_path_buf();

    // A file the cache doesn't index goes once it's an hour old.
    let stray = dir.join("stray.png");
    let fresh = dir.join("downloading.png.tmp");
    std::fs::write(&stray, PNG).unwrap();
    std::fs::write(&fresh, PNG).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&stray)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(2 * 3600))
        .unwrap();
    let swept = t.core.sweep_attachments().unwrap();
    assert_eq!((swept.files, swept.bytes), (1, PNG.len() as u64));
    assert!(!stray.exists() && fresh.exists());
    // The first background sync after the app starts sweeps too; the next ones don't.
    let aged = |path: &std::path::Path| {
        std::fs::write(path, PNG).unwrap();
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(2 * 3600))
            .unwrap();
    };
    aged(&stray);
    t.core.sync_followed_pull_requests().unwrap();
    assert!(!stray.exists());
    aged(&stray);
    t.core.sync_followed_pull_requests().unwrap();
    assert!(stray.exists());
    std::fs::remove_file(&stray).unwrap();
    assert!(recording.exists() && screenshot.exists());
    assert!(stored(&pasted.key).is_some());

    // Unfollowing PR #1 deletes what only it linked; PR #2 still shows the screenshot.
    t.core.unfollow_pull_request(t.id, 1).unwrap();
    assert!(cached(&t.core, &[RECORDING]).is_empty());
    assert!(!recording.exists());
    assert!(cached(&t.core, &[pasted.key.as_str()]).is_empty());
    assert_eq!(stored(SCREENSHOT), Some(screenshot.clone()));

    t.core.unfollow_pull_request(t.id, 2).unwrap();
    assert!(cached(&t.core, &[SCREENSHOT]).is_empty());
    assert!(!screenshot.exists());
    assert_eq!(t.core.sweep_attachments().unwrap(), Default::default());
}
