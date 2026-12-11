//! OPML 1.0 / 2.0 outline parser and exporter.

use std::collections::{BTreeMap, HashMap, HashSet};

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use serde::{Deserialize, Serialize};

use crate::model::{FeedKind, Folder, Subscription, canonicalize_feed_url, feed_id_for_url};
use crate::{Error, Result};

/// Maximum permitted OPML payload size (8 MiB).
pub const MAX_OPML_BYTES: usize = 8 * 1024 * 1024;
/// Maximum allowed `<outline>` nesting depth.
const MAX_OPML_DEPTH: usize = 16;

/// Hint inferred from an OPML outline entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpmlKindHint {
    /// Likely an RSS or Atom article feed.
    Article,
    /// Likely a podcast audio feed.
    Podcast,
    /// Unspecified; determined upon fetching the feed.
    Auto,
}

impl OpmlKindHint {
    /// Converts hint to an initial [`FeedKind`].
    #[must_use]
    pub fn to_feed_kind(self) -> FeedKind {
        match self {
            Self::Article => FeedKind::Article,
            Self::Auto => FeedKind::Mixed,
            Self::Podcast => FeedKind::Podcast,
        }
    }
}

/// One feed parsed from an OPML document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpmlFeed {
    /// Deterministic feed ID (`f_<hex>`).
    pub feed_id: String,
    /// Canonicalised XML feed URL.
    pub feed_url: String,
    /// Title or label from the OPML outline.
    pub title: String,
    /// Optional HTML website URL (`htmlUrl`).
    pub site_url: Option<String>,
    /// Folder names containing this feed (deduplicated, preserving order).
    pub folder_names: Vec<String>,
    /// Kind hint inferred from outline attributes or enclosing folder.
    pub kind_hint: OpmlKindHint,
}

/// Complete parsed OPML outline tree.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedOpml {
    /// Document `<head><title>` if present.
    pub title: Option<String>,
    /// Unique folder names discovered in outline hierarchy, in first-seen order.
    pub folders: Vec<String>,
    /// Deduplicated feeds discovered across the OPML tree.
    pub feeds: Vec<OpmlFeed>,
    /// Non-fatal warnings for malformed or skipped outlines.
    pub warnings: Vec<String>,
}

/// Dry-run preview of an OPML import against existing subscriptions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpmlPreview {
    /// Document title.
    pub title: Option<String>,
    /// Total valid feeds found in the OPML file.
    pub total_feeds: u32,
    /// Feeds not currently present in the library.
    pub new_feeds: u32,
    /// Feeds already subscribed (folders will be merged if new).
    pub duplicate_feeds: u32,
    /// Folder names discovered.
    pub folders: Vec<String>,
    /// Non-fatal warnings.
    pub warnings: Vec<String>,
}

/// Parses an OPML 1.0 or 2.0 XML document into folders and deduplicated feeds.
pub fn parse_opml(bytes: &[u8]) -> Result<ParsedOpml> {
    if bytes.is_empty() {
        return Err(Error::malformed("opml", "file is empty"));
    }
    if bytes.len() > MAX_OPML_BYTES {
        return Err(Error::malformed(
            "opml",
            format!("exceeds {MAX_OPML_BYTES} byte limit"),
        ));
    }
    let text = std::str::from_utf8(bytes).map_err(|e| Error::malformed("opml utf-8", e))?;
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(true);

    let mut saw_opml = false;
    let mut in_head_title = false;
    let mut doc_title: Option<String> = None;
    let mut outline_stack: Vec<Option<String>> = Vec::new();
    let mut folders: Vec<String> = Vec::new();
    let mut seen_folders: HashSet<String> = HashSet::new();
    let mut feeds: Vec<OpmlFeed> = Vec::new();
    let mut feed_index: HashMap<String, usize> = HashMap::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let local = e.local_name();
                match local.as_ref() {
                    "opml" => saw_opml = true,
                    "title" if outline_stack.is_empty() => in_head_title = true,
                    "outline" => {
                        if outline_stack.len() >= MAX_OPML_DEPTH {
                            return Err(Error::malformed(
                                "opml",
                                format!("outline nesting exceeds {MAX_OPML_DEPTH} levels"),
                            ));
                        }
                        let pushed = handle_outline_start(
                            &e,
                            &outline_stack,
                            &mut folders,
                            &mut seen_folders,
                            &mut feeds,
                            &mut feed_index,
                            &mut warnings,
                        );
                        outline_stack.push(pushed);
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let local = e.local_name();
                if local.as_ref() == "outline" {
                    let _ = handle_outline_start(
                        &e,
                        &outline_stack,
                        &mut folders,
                        &mut seen_folders,
                        &mut feeds,
                        &mut feed_index,
                        &mut warnings,
                    );
                }
            }
            Ok(Event::Text(t)) if in_head_title => {
                let part = t.xml10_content();
                if !part.is_empty() {
                    doc_title.get_or_insert_with(String::new).push_str(&part);
                }
            }
            Ok(Event::GeneralRef(r)) if in_head_title => {
                if let Some(ch) = decode_xml_entity(r.as_ref()) {
                    doc_title.get_or_insert_with(String::new).push(ch);
                }
            }
            Ok(Event::End(e)) => match e.local_name().as_ref() {
                "title" => in_head_title = false,
                "outline" => {
                    let _ = outline_stack.pop();
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => return Err(Error::malformed("opml xml", e)),
            _ => {}
        }
        buf.clear();
    }

    if !saw_opml && feeds.is_empty() {
        return Err(Error::malformed("opml", "missing <opml> root element"));
    }

    Ok(ParsedOpml {
        title: doc_title
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty()),
        folders,
        feeds,
        warnings,
    })
}

fn handle_outline_start(
    e: &BytesStart<'_>,
    stack: &[Option<String>],
    folders: &mut Vec<String>,
    seen_folders: &mut HashSet<String>,
    feeds: &mut Vec<OpmlFeed>,
    feed_index: &mut HashMap<String, usize>,
    warnings: &mut Vec<String>,
) -> Option<String> {
    let mut xml_url: Option<String> = None;
    let mut html_url: Option<String> = None;
    let mut title: Option<String> = None;
    let mut text: Option<String> = None;
    let mut outline_type: Option<String> = None;
    let mut category: Option<String> = None;

    for attr in e.attributes().flatten() {
        let val = match attr.normalized_value(XmlVersion::default()) {
            Ok(v) => v.trim().to_owned(),
            Err(_) => continue,
        };
        if val.is_empty() {
            continue;
        }
        match attr.key.local_name().as_ref().to_ascii_lowercase().as_str() {
            "xmlurl" => xml_url = Some(val),
            "htmlurl" => html_url = Some(val),
            "title" => title = Some(val),
            "text" => text = Some(val),
            "type" => outline_type = Some(val),
            "category" => category = Some(val),
            _ => {}
        }
    }

    let label = title.or(text).unwrap_or_default().trim().to_owned();

    if let Some(raw_url) = xml_url {
        let canonical = match canonicalize_feed_url(&raw_url) {
            Ok(u) => u,
            Err(err) => {
                warnings.push(format!("Skipped invalid feed URL '{raw_url}': {err}"));
                return None;
            }
        };
        let feed_id = match feed_id_for_url(&canonical) {
            Ok(id) => id,
            Err(err) => {
                warnings.push(format!("Skipped feed URL '{raw_url}': {err}"));
                return None;
            }
        };

        let mut feed_folders: Vec<String> = stack.iter().flatten().cloned().collect();
        if let Some(cat) = category {
            for part in cat.split(',') {
                let trimmed = part.trim();
                if !trimmed.is_empty() && !feed_folders.iter().any(|f| f == trimmed) {
                    feed_folders.push(trimmed.to_owned());
                }
            }
        }
        for folder in &feed_folders {
            let key = folder.to_lowercase();
            if seen_folders.insert(key) {
                folders.push(folder.clone());
            }
        }

        let kind_hint = infer_opml_kind(outline_type.as_deref(), &feed_folders, &canonical);
        let site_url = html_url.and_then(|u| canonicalize_feed_url(&u).ok());
        let final_title = if label.is_empty() {
            canonical.clone()
        } else {
            label
        };

        if let Some(&idx) = feed_index.get(&feed_id) {
            for folder in feed_folders {
                if !feeds[idx].folder_names.iter().any(|f| f == &folder) {
                    feeds[idx].folder_names.push(folder);
                }
            }
            if feeds[idx].site_url.is_none() {
                feeds[idx].site_url = site_url;
            }
            if feeds[idx].kind_hint == OpmlKindHint::Auto && kind_hint != OpmlKindHint::Auto {
                feeds[idx].kind_hint = kind_hint;
            }
        } else {
            feed_index.insert(feed_id.clone(), feeds.len());
            feeds.push(OpmlFeed {
                feed_id,
                feed_url: canonical,
                title: final_title,
                site_url,
                folder_names: feed_folders,
                kind_hint,
            });
        }
        return None;
    }

    if label.is_empty() {
        return None;
    }
    let key = label.to_lowercase();
    if seen_folders.insert(key) {
        folders.push(label.clone());
    }
    Some(label)
}

fn infer_opml_kind(outline_type: Option<&str>, folders: &[String], feed_url: &str) -> OpmlKindHint {
    if let Some(ty) = outline_type {
        let lower = ty.to_ascii_lowercase();
        if lower.contains("podcast") || lower.contains("audio") {
            return OpmlKindHint::Podcast;
        }
    }
    if folders.iter().any(|f| {
        let l = f.to_ascii_lowercase();
        l.contains("podcast") || l.contains("audio")
    }) {
        return OpmlKindHint::Podcast;
    }
    let lower_url = feed_url.to_ascii_lowercase();
    if lower_url.contains("podcast")
        || lower_url.contains("anchor.fm")
        || lower_url.contains("transistor.fm")
    {
        return OpmlKindHint::Podcast;
    }
    OpmlKindHint::Auto
}

/// Computes a dry-run preview of importing `bytes` against `existing_feed_ids`.
pub fn preview_opml<S: std::hash::BuildHasher>(
    bytes: &[u8],
    existing_feed_ids: &HashSet<String, S>,
) -> Result<OpmlPreview> {
    let parsed = parse_opml(bytes)?;
    let total_feeds = u32::try_from(parsed.feeds.len()).unwrap_or(u32::MAX);
    let duplicate_feeds = u32::try_from(
        parsed
            .feeds
            .iter()
            .filter(|f| existing_feed_ids.contains(&f.feed_id))
            .count(),
    )
    .unwrap_or(u32::MAX);
    let new_feeds = total_feeds.saturating_sub(duplicate_feeds);
    Ok(OpmlPreview {
        title: parsed.title,
        total_feeds,
        new_feeds,
        duplicate_feeds,
        folders: parsed.folders,
        warnings: parsed.warnings,
    })
}

/// Exports active folders and subscriptions as a valid OPML 2.0 XML string.
#[must_use]
pub fn export_opml(title: &str, folders: &[Folder], subscriptions: &[Subscription]) -> String {
    let mut folder_names: BTreeMap<&str, &str> = BTreeMap::new();
    for folder in folders {
        if !folder.deleted {
            folder_names.insert(folder.id.as_str(), folder.name.as_str());
        }
    }

    let mut grouped: BTreeMap<String, Vec<&Subscription>> = BTreeMap::new();
    let mut uncategorised: Vec<&Subscription> = Vec::new();

    for sub in subscriptions {
        if sub.deleted {
            continue;
        }
        let mut matched_any = false;
        for fid in &sub.folder_ids {
            if let Some(name) = folder_names.get(fid.as_str()) {
                grouped.entry((*name).to_owned()).or_default().push(sub);
                matched_any = true;
            }
        }
        if !matched_any {
            uncategorised.push(sub);
        }
    }

    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<opml version=\"2.0\">\n  <head>\n    <title>",
    );
    out.push_str(&escape_xml(title));
    out.push_str("</title>\n  </head>\n  <body>\n");

    for (folder_name, mut subs) in grouped {
        subs.sort_by_key(|s| s.display_title().to_lowercase());
        out.push_str("    <outline text=\"");
        out.push_str(&escape_xml(&folder_name));
        out.push_str("\" title=\"");
        out.push_str(&escape_xml(&folder_name));
        out.push_str("\">\n");
        for sub in subs {
            write_feed_outline(&mut out, sub, "      ");
        }
        out.push_str("    </outline>\n");
    }

    uncategorised.sort_by_key(|s| s.display_title().to_lowercase());
    for sub in uncategorised {
        write_feed_outline(&mut out, sub, "    ");
    }

    out.push_str("  </body>\n</opml>\n");
    out
}

fn write_feed_outline(out: &mut String, sub: &Subscription, indent: &str) {
    let label = escape_xml(sub.display_title());
    let opml_type = match sub.kind {
        FeedKind::Podcast => "podcast",
        FeedKind::Article | FeedKind::Mixed | FeedKind::Video => "rss",
    };
    out.push_str(indent);
    out.push_str("<outline type=\"");
    out.push_str(opml_type);
    out.push_str("\" text=\"");
    out.push_str(&label);
    out.push_str("\" title=\"");
    out.push_str(&label);
    out.push_str("\" xmlUrl=\"");
    out.push_str(&escape_xml(&sub.feed_url));
    if let Some(site) = &sub.site_url {
        out.push_str("\" htmlUrl=\"");
        out.push_str(&escape_xml(site));
    }
    out.push_str("\" />\n");
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(c),
        }
    }
    out
}

pub(crate) fn decode_xml_entity(raw: &str) -> Option<char> {
    match raw {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ if raw.starts_with("#x") || raw.starts_with("#X") => u32::from_str_radix(&raw[2..], 16)
            .ok()
            .and_then(char::from_u32),
        _ if raw.starts_with('#') => raw[1..].parse::<u32>().ok().and_then(char::from_u32),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn parses_nested_opml_and_deduplicates() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <opml version="2.0">
          <head><title>My Subscriptions</title></head>
          <body>
            <outline text="Tech" title="Tech">
              <outline type="rss" text="Rust Blog" xmlUrl="https://blog.rust-lang.org/feed.xml" htmlUrl="https://blog.rust-lang.org/" />
              <outline type="rss" text="Duplicate" xmlUrl="https://blog.rust-lang.org:443/feed.xml#frag" />
            </outline>
            <outline text="Podcasts">
              <outline type="rss" text="Corecursive" xmlUrl="https://corecursive.com/feed.xml" />
            </outline>
            <outline text="Broken" xmlUrl="ftp://invalid.example/feed" />
          </body>
        </opml>"#;

        let parsed = parse_opml(xml).unwrap();
        assert_eq!(parsed.title.as_deref(), Some("My Subscriptions"));
        assert_eq!(parsed.folders, vec!["Tech", "Podcasts"]);
        assert_eq!(parsed.feeds.len(), 2);
        assert_eq!(parsed.feeds[0].title, "Rust Blog");
        assert_eq!(
            parsed.feeds[0].feed_url,
            "https://blog.rust-lang.org/feed.xml"
        );
        assert_eq!(parsed.feeds[1].kind_hint, OpmlKindHint::Podcast);
        assert_eq!(parsed.warnings.len(), 1);
    }

    #[test]
    fn export_and_reparse_round_trips() {
        let folder = Folder {
            id: "d_01".into(),
            name: "Engineering".into(),
            sort_order: 0,
            updated_at: 100,
            deleted: false,
        };
        let sub = Subscription {
            id: feed_id_for_url("https://example.com/pod.xml").unwrap(),
            feed_url: "https://example.com/pod.xml".into(),
            kind: FeedKind::Podcast,
            title: "Talks & Bytes".into(),
            custom_title: None,
            site_url: Some("https://example.com".into()),
            description: None,
            artwork_url: None,
            folder_ids: vec!["d_01".into()],
            auto_download: false,
            playback_speed_millis: None,
            etag: None,
            last_modified: None,
            last_fetched_at: None,
            subscribed_at: 100,
            updated_at: 100,
            deleted: false,
        };
        let exported = export_opml("Sough Export", &[folder], &[sub]);
        let reparsed = parse_opml(exported.as_bytes()).unwrap();
        assert_eq!(reparsed.title.as_deref(), Some("Sough Export"));
        assert_eq!(reparsed.folders, vec!["Engineering"]);
        assert_eq!(reparsed.feeds.len(), 1);
        assert_eq!(reparsed.feeds[0].title, "Talks & Bytes");
        assert_eq!(reparsed.feeds[0].kind_hint, OpmlKindHint::Podcast);
    }

    proptest! {
        #[test]
        fn arbitrary_bytes_never_panic_parse_opml(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
            let _ = parse_opml(&bytes);
        }
    }
}
