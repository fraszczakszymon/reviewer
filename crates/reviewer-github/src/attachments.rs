//! Images and videos attached to comments (catalog operation R13).
//!
//! In a comment's markdown an attachment is a link with the asset's uuid:
//! `https://github.com/user-attachments/assets/<uuid>` (an `<img src>`, or a bare link on its own
//! line for a video), `https://github.com/<owner>/<repo>/assets/<number>/<uuid>` (older uploads),
//! or a signed link pasted as is. On private repositories those links only open in a browser
//! logged in to github.com. GitHub's rendered body (`bodyHTML`) rewrites each of them to a
//! short-lived signed link on `private-user-images.githubusercontent.com`, valid about five
//! minutes, whose file name is `<number>-<uuid>.<extension>`:
//!
//! ```text
//! <img src="https://private-user-images.githubusercontent.com/1/705-ad11…f3db0.png?jwt=…">
//! <video src="https://private-user-images.githubusercontent.com/1/706-0b5e…91c2.mp4?jwt=…">
//! ```
//!
//! The uuid is the key that ties the two together: [`attachment_keys`] reads it from markdown,
//! [`links_in_html`] from the rendered body, with the signed link and its kind.

use serde::{Deserialize, Serialize};

/// The only host signed attachment links are accepted from.
pub const ATTACHMENT_HOST: &str = "private-user-images.githubusercontent.com";

/// What an attachment is, from its file extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AttachmentKind {
    Image,
    Video,
}

impl AttachmentKind {
    /// The kind of a file extension (any case); `None` for anything that isn't an image or video
    /// GitHub renders inline.
    pub fn of_extension(extension: &str) -> Option<Self> {
        match extension.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" => Some(AttachmentKind::Image),
            "mp4" | "mov" | "webm" => Some(AttachmentKind::Video),
            _ => None,
        }
    }
}

/// R13: where one attached image or video can be downloaded from, for a few minutes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentLink {
    /// The node id of the comment, review, review comment or PR whose body holds it.
    pub subject: String,
    /// The asset's uuid, lower-cased: the same in the markdown and in the signed link.
    pub key: String,
    /// The signed link on [`ATTACHMENT_HOST`], HTML entities decoded.
    pub url: String,
    pub kind: AttachmentKind,
    /// The file's extension, lower-cased (`png`, `mp4`, …).
    pub extension: String,
}

/// The attachment keys (asset uuids, lower-cased) a markdown body links to, in order of first
/// appearance, each once.
pub fn attachment_keys(body: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for url in urls(body) {
        if let Some(key) = key_of_url(&url).filter(|key| !keys.contains(key)) {
            keys.push(key);
        }
    }
    keys
}

/// The signed attachment links in a rendered body (`bodyHTML`), each key once.
pub fn links_in_html(subject: &str, html: &str) -> Vec<AttachmentLink> {
    let mut links: Vec<AttachmentLink> = Vec::new();
    for raw in urls(html) {
        let url = unescape_html(&raw);
        let Some(signed) = signed_file(&url) else {
            continue;
        };
        if links.iter().any(|link| link.key == signed.key) {
            continue;
        }
        links.push(AttachmentLink {
            subject: subject.to_owned(),
            key: signed.key,
            url,
            kind: signed.kind,
            extension: signed.extension,
        });
    }
    links
}

/// The key of one URL, in any of the forms the module docs list.
fn key_of_url(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    // A link at the end of a sentence keeps the sentence's punctuation.
    let path = path
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches(['.', ',', ';', ':', '!']);
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let host = host.to_ascii_lowercase();
    if host == "github.com" || host == "www.github.com" {
        return match segments.as_slice() {
            ["user-attachments", "assets", uuid] => uuid_of(uuid),
            [_owner, _repo, "assets", number, uuid] if is_number(number) => uuid_of(uuid),
            _ => None,
        };
    }
    if host == ATTACHMENT_HOST {
        return signed_file(&format!("https://{host}/{path}")).map(|signed| signed.key);
    }
    None
}

struct SignedFile {
    key: String,
    kind: AttachmentKind,
    extension: String,
}

/// A signed link's file, when `url` is an HTTPS link on [`ATTACHMENT_HOST`] to
/// `…/<number>-<uuid>.<extension>` of an image or video.
fn signed_file(url: &str) -> Option<SignedFile> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    if !host.eq_ignore_ascii_case(ATTACHMENT_HOST) {
        return None;
    }
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let file = path.rsplit('/').next()?;
    let (stem, extension) = file.rsplit_once('.')?;
    let kind = AttachmentKind::of_extension(extension)?;
    let (number, uuid) = stem.split_once('-')?;
    if !is_number(number) {
        return None;
    }
    Some(SignedFile {
        key: uuid_of(uuid)?,
        kind,
        extension: extension.to_ascii_lowercase(),
    })
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// `text` lower-cased when it's a uuid (`8-4-4-4-12` hex digits).
fn uuid_of(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let well_formed = bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        });
    well_formed.then(|| text.to_ascii_lowercase())
}

/// Every `http(s)://…` run in `text`, up to the first character that can't be part of a link in
/// markdown or an HTML attribute.
fn urls(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let start = rest[..at]
            .rfind(|c: char| !c.is_ascii_alphabetic())
            .map_or(0, |i| i + 1);
        let scheme = &rest[start..at];
        let tail = &rest[at + 3..];
        let end = tail
            .find(|c: char| {
                c.is_whitespace()
                    || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']' | '`')
            })
            .unwrap_or(tail.len());
        if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") {
            found.push(format!(
                "{}://{}",
                scheme.to_ascii_lowercase(),
                &tail[..end]
            ));
        }
        rest = &tail[end..];
    }
    found
}

/// Decodes the character references GitHub writes in attribute values (`&amp;`, `&#x3D;`, …).
/// Anything unrecognised stays as written.
fn unescape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let decoded = tail.find(';').filter(|end| *end <= 10).and_then(|end| {
            let name = &tail[1..end];
            let ch = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    let code = if let Some(hex) =
                        name.strip_prefix("#x").or_else(|| name.strip_prefix("#X"))
                    {
                        u32::from_str_radix(hex, 16).ok()
                    } else {
                        name.strip_prefix('#').and_then(|dec| dec.parse().ok())
                    };
                    code.and_then(char::from_u32)
                }
            };
            ch.map(|ch| (ch, end + 1))
        });
        match decoded {
            Some((ch, len)) => {
                out.push(ch);
                rest = &tail[len..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
    const UUID2: &str = "11111111-2222-4333-8444-555555555555";

    #[test]
    fn keys_from_every_link_form_in_markdown() {
        let body = format!(
            "Before:\n<img width=\"310\" alt=\"image\" src=\"https://github.com/user-attachments/assets/{}\" />\n\n\
             See https://github.com/user-attachments/assets/{UUID2}.\n\n\
             ![old](https://github.com/acme/widgets/assets/1000001/{UUID})\n\
             [signed](https://private-user-images.githubusercontent.com/1000001/705-{UUID2}.png?jwt=x)",
            UUID.to_uppercase()
        );
        assert_eq!(attachment_keys(&body), [UUID, UUID2]);
    }

    #[test]
    fn other_links_and_lookalikes_are_not_keys() {
        for body in [
            format!("https://github.com/user-attachments/files/123/{UUID}"),
            format!("https://github.com/acme/widgets/assets/abc/{UUID}"),
            format!("https://example.com/user-attachments/assets/{UUID}"),
            format!("https://notgithub.com/user-attachments/assets/{UUID}"),
            "https://github.com/user-attachments/assets/not-a-uuid".to_owned(),
            format!("https://private-user-images.githubusercontent.com/1/x-{UUID}.png"),
            format!("https://private-user-images.githubusercontent.com/1/7-{UUID}.zip"),
            format!("`github.com/user-attachments/assets/{UUID}` without a scheme"),
        ] {
            assert!(attachment_keys(&body).is_empty(), "{body}");
        }
    }

    #[test]
    fn signed_links_from_rendered_html() {
        let html = format!(
            "<p><a target=\"_blank\" rel=\"noopener noreferrer\" href=\"https://private-user-images.githubusercontent.com/1000001/705-{UUID}.png?jwt=aa.bb&amp;x=1\">\
             <img width=\"310\" src=\"https://private-user-images.githubusercontent.com/1000001/705-{UUID}.png?jwt=aa.bb&amp;x=1\"></a></p>\n\
             <video src=\"https://private-user-images.githubusercontent.com/1000001/706-{UUID2}.MOV?jwt=cc&#x3D;\" controls=\"controls\"></video>\n\
             <img src=\"https://camo.githubusercontent.com/abc\"><a href=\"http://private-user-images.githubusercontent.com/1/7-{UUID2}.png\">x</a>"
        );
        let links = links_in_html("IC_1", &html);
        assert_eq!(
            links,
            [
                AttachmentLink {
                    subject: "IC_1".into(),
                    key: UUID.into(),
                    url: format!(
                        "https://private-user-images.githubusercontent.com/1000001/705-{UUID}.png?jwt=aa.bb&x=1"
                    ),
                    kind: AttachmentKind::Image,
                    extension: "png".into(),
                },
                AttachmentLink {
                    subject: "IC_1".into(),
                    key: UUID2.into(),
                    url: format!(
                        "https://private-user-images.githubusercontent.com/1000001/706-{UUID2}.MOV?jwt=cc="
                    ),
                    kind: AttachmentKind::Video,
                    extension: "mov".into(),
                },
            ]
        );
    }

    #[test]
    fn unknown_references_stay_as_written() {
        assert_eq!(unescape_html("a&amp;b&nbsp;c&#65;&#x42;&"), "a&b&nbsp;cAB&");
    }
}
