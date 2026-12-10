//! RSS 2.0, RSS 1.0/RDF, Atom 1.0 and Podcast RSS parser + HTML sanitiser.

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::model::{
    Chapter, FeedKind, days_from_civil, feed_id_for_url, item_id_for, parse_rfc3339,
};
use crate::opml::decode_xml_entity;
use crate::{Error, Result};

/// Maximum permitted feed document size (10 MiB).
pub const MAX_FEED_BYTES: usize = 10 * 1024 * 1024;
/// Maximum permitted items extracted from a single feed fetch.
const MAX_ITEMS_PER_FEED: usize = 1000;

/// Normalised parsed feed metadata and items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedFeed {
    /// Deterministic feed ID (`f_<hex>`).
    pub feed_id: String,
    /// Feed title.
    pub title: String,
    /// Optional website URL.
    pub site_url: Option<String>,
    /// Optional feed description or subtitle.
    pub description: Option<String>,
    /// Optional feed/show artwork URL.
    pub artwork_url: Option<String>,
    /// Inferred feed kind.
    pub kind: FeedKind,
    /// Parsed items/episodes (latest first where dates are present).
    pub items: Vec<ParsedFeedItem>,
}

/// Normalised parsed item or podcast episode.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedFeedItem {
    /// Deterministic item ID (`i_<hex>`).
    pub id: String,
    /// GUID or link/title fallback.
    pub guid: String,
    /// Item or episode title.
    pub title: String,
    /// Plain-text excerpt.
    pub summary: String,
    /// Sanitised HTML body / show notes.
    pub content_html: String,
    /// Plain-text body.
    pub content_text: String,
    /// Optional item web link.
    pub link: Option<String>,
    /// Optional author or presenter.
    pub author: Option<String>,
    /// Publication timestamp in Unix seconds.
    pub published_at: i64,
    /// Optional episode artwork URL.
    pub artwork_url: Option<String>,
    /// Optional audio enclosure URL.
    pub audio_url: Option<String>,
    /// Optional enclosure MIME type.
    pub audio_mime: Option<String>,
    /// Optional enclosure byte length.
    pub audio_bytes: Option<u64>,
    /// Optional episode duration in milliseconds.
    pub duration_ms: Option<u64>,
    /// Optional season number.
    pub season: Option<u32>,
    /// Optional episode number.
    pub episode_number: Option<u32>,
    /// Optional chapter markers.
    pub chapters: Vec<Chapter>,
}

#[derive(Default)]
struct RawItem {
    guid: String,
    title: String,
    summary: String,
    content_html: String,
    link: Option<String>,
    author: Option<String>,
    published_at: i64,
    artwork_url: Option<String>,
    audio_url: Option<String>,
    audio_mime: Option<String>,
    audio_bytes: Option<u64>,
    duration_ms: Option<u64>,
    season: Option<u32>,
    episode_number: Option<u32>,
    chapters: Vec<Chapter>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FeedFlavor {
    Unknown,
    Rss,
    Atom,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextTarget {
    FeedTitle,
    FeedDescription,
    FeedLink,
    FeedImageUrl,
    ItemTitle,
    ItemGuid,
    ItemLink,
    ItemSummary,
    ItemContent,
    ItemAuthor,
    ItemPublished,
    ItemDuration,
    ItemSeason,
    ItemEpisode,
}

struct CollectedFeed {
    flavor: FeedFlavor,
    feed_title: String,
    feed_description: String,
    feed_site_url: Option<String>,
    feed_artwork_url: Option<String>,
    items: Vec<RawItem>,
}

/// Parses RSS 2.0, RSS 1.0/RDF, Atom 1.0 or Podcast RSS XML bytes.
pub fn parse_feed(bytes: &[u8], feed_url: &str) -> Result<ParsedFeed> {
    if bytes.is_empty() {
        return Err(Error::malformed("feed", "empty body"));
    }
    if bytes.len() > MAX_FEED_BYTES {
        return Err(Error::malformed(
            "feed",
            format!("exceeds {MAX_FEED_BYTES} byte limit"),
        ));
    }
    let feed_id = feed_id_for_url(feed_url)?;
    let base_url = Url::parse(feed_url).ok();
    let text = std::str::from_utf8(bytes).map_err(|e| Error::malformed("feed utf-8", e))?;
    let collected = collect_feed_events(text, base_url.as_ref())?;

    if collected.flavor == FeedFlavor::Unknown
        && collected.feed_title.trim().is_empty()
        && collected.items.is_empty()
    {
        return Err(Error::malformed("feed", "recognised neither RSS nor Atom"));
    }

    let (parsed_items, audio_count) = finalize_items(&feed_id, collected.items);
    let kind = if audio_count == 0 {
        FeedKind::Article
    } else if audio_count == parsed_items.len() {
        FeedKind::Podcast
    } else {
        FeedKind::Mixed
    };

    let clean_title = {
        let t = html_to_plain_text(&collected.feed_title);
        if t.is_empty() { feed_url.to_owned() } else { t }
    };
    let clean_desc = {
        let d = html_to_plain_text(&collected.feed_description);
        if d.is_empty() { None } else { Some(d) }
    };

    Ok(ParsedFeed {
        feed_id,
        title: clean_title,
        site_url: collected.feed_site_url,
        description: clean_desc,
        artwork_url: collected.feed_artwork_url,
        kind,
        items: parsed_items,
    })
}

fn collect_feed_events(text: &str, base_url: Option<&Url>) -> Result<CollectedFeed> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(false);

    let mut flavor = FeedFlavor::Unknown;
    let mut feed_title = String::new();
    let mut feed_description = String::new();
    let mut feed_site_url: Option<String> = None;
    let mut feed_artwork_url: Option<String> = None;
    let mut in_channel_image = false;
    let mut in_item = false;
    let mut current_item = RawItem::default();
    let mut items: Vec<RawItem> = Vec::new();
    let mut target: Option<TextTarget> = None;
    let mut text_buf = String::new();
    let mut elem_stack: Vec<String> = Vec::new();
    let mut buf = Vec::new();

    loop {
        let event = reader.read_event_into(&mut buf);
        let self_closing = matches!(event, Ok(Event::Empty(_)));
        match event {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                let qname = elem_key(&e);
                let mut open_ctx = OpenTagContext {
                    flavor: &mut flavor,
                    in_channel_image: &mut in_channel_image,
                    in_item: &mut in_item,
                    item: &mut current_item,
                    feed_site_url: &mut feed_site_url,
                    feed_artwork_url: &mut feed_artwork_url,
                    target: &mut target,
                    text_buf: &mut text_buf,
                    elem_stack: &elem_stack,
                    base: base_url,
                };
                handle_open_tag(&e, &qname, self_closing, &mut open_ctx);
                if !self_closing {
                    elem_stack.push(qname);
                }
            }
            Ok(Event::Text(t)) if target.is_some() => text_buf.push_str(&t.xml10_content()),
            Ok(Event::CData(c)) if target.is_some() => text_buf.push_str(c.as_ref()),
            Ok(Event::GeneralRef(r)) if target.is_some() => {
                if let Some(ch) = decode_xml_entity(r.as_ref()) {
                    text_buf.push(ch);
                } else {
                    text_buf.push('&');
                    text_buf.push_str(r.as_ref());
                    text_buf.push(';');
                }
            }
            Ok(Event::End(e)) => {
                let qname = e.local_name().as_ref().to_ascii_lowercase();
                let _ = elem_stack.pop();
                if let Some(active) = target.take() {
                    commit_text_target(
                        active,
                        &text_buf,
                        in_item,
                        &mut feed_title,
                        &mut feed_description,
                        &mut feed_site_url,
                        &mut feed_artwork_url,
                        &mut current_item,
                        base_url,
                    );
                    text_buf.clear();
                }
                if qname == "image" {
                    in_channel_image = false;
                } else if (qname == "item" || qname == "entry") && in_item {
                    in_item = false;
                    if items.len() < MAX_ITEMS_PER_FEED {
                        items.push(std::mem::take(&mut current_item));
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(e) => return Err(Error::malformed("feed xml", e)),
            _ => {}
        }
        buf.clear();
    }

    Ok(CollectedFeed {
        flavor,
        feed_title,
        feed_description,
        feed_site_url,
        feed_artwork_url,
        items,
    })
}

fn finalize_items(feed_id: &str, items: Vec<RawItem>) -> (Vec<ParsedFeedItem>, usize) {
    let mut parsed_items = Vec::with_capacity(items.len());
    let mut audio_count = 0usize;
    for raw in items {
        let guid = if !raw.guid.trim().is_empty() {
            raw.guid.trim().to_owned()
        } else if let Some(link) = &raw.link {
            link.clone()
        } else if let Some(audio) = &raw.audio_url {
            audio.clone()
        } else {
            format!("{}::{}", raw.title.trim(), raw.published_at)
        };
        let id = item_id_for(feed_id, &guid);
        let raw_html = if raw.content_html.trim().is_empty() {
            raw.summary.as_str()
        } else {
            raw.content_html.as_str()
        };
        let content_html = sanitize_html(raw_html);
        let content_text = html_to_plain_text(&content_html);
        let summary_plain = html_to_plain_text(if raw.summary.trim().is_empty() {
            &content_text
        } else {
            &raw.summary
        });
        let summary = truncate_summary(&summary_plain, 280);
        let title = {
            let clean = html_to_plain_text(&raw.title);
            if clean.is_empty() {
                guid.clone()
            } else {
                clean
            }
        };
        if raw.audio_url.is_some() {
            audio_count += 1;
        }
        parsed_items.push(ParsedFeedItem {
            id,
            guid,
            title,
            summary,
            content_html,
            content_text,
            link: raw.link,
            author: raw
                .author
                .map(|a| html_to_plain_text(&a))
                .filter(|a| !a.is_empty()),
            published_at: raw.published_at,
            artwork_url: raw.artwork_url,
            audio_url: raw.audio_url,
            audio_mime: raw.audio_mime,
            audio_bytes: raw.audio_bytes,
            duration_ms: raw.duration_ms,
            season: raw.season,
            episode_number: raw.episode_number,
            chapters: raw.chapters,
        });
    }
    (parsed_items, audio_count)
}

struct OpenTagContext<'a> {
    flavor: &'a mut FeedFlavor,
    in_channel_image: &'a mut bool,
    in_item: &'a mut bool,
    item: &'a mut RawItem,
    feed_site_url: &'a mut Option<String>,
    feed_artwork_url: &'a mut Option<String>,
    target: &'a mut Option<TextTarget>,
    text_buf: &'a mut String,
    elem_stack: &'a [String],
    base: Option<&'a Url>,
}

fn handle_open_tag(
    e: &BytesStart<'_>,
    qname: &str,
    self_closing: bool,
    ctx: &mut OpenTagContext<'_>,
) {
    let prefix_name = full_qname_lower(e);
    if handle_structural_or_media_tag(e, qname, &prefix_name, self_closing, ctx) {
        return;
    }
    handle_text_target_tag(qname, &prefix_name, self_closing, ctx);
}

fn handle_structural_or_media_tag(
    e: &BytesStart<'_>,
    qname: &str,
    prefix_name: &str,
    self_closing: bool,
    ctx: &mut OpenTagContext<'_>,
) -> bool {
    match qname {
        "rss" | "rdf" => {
            if *ctx.flavor == FeedFlavor::Unknown {
                *ctx.flavor = FeedFlavor::Rss;
            }
            true
        }
        "feed" => {
            *ctx.flavor = FeedFlavor::Atom;
            true
        }
        "item" | "entry" => {
            if !self_closing {
                *ctx.in_item = true;
                *ctx.item = RawItem::default();
                if *ctx.flavor == FeedFlavor::Unknown {
                    *ctx.flavor = if qname == "entry" {
                        FeedFlavor::Atom
                    } else {
                        FeedFlavor::Rss
                    };
                }
            }
            true
        }
        "image" => {
            if let Some(href) = attr_val(e, "href").and_then(|u| resolve_http_url(&u, ctx.base)) {
                if *ctx.in_item {
                    ctx.item.artwork_url.get_or_insert(href);
                } else {
                    ctx.feed_artwork_url.get_or_insert(href);
                }
            } else if !*ctx.in_item && !self_closing {
                *ctx.in_channel_image = true;
            }
            true
        }
        "enclosure" if *ctx.in_item => {
            if let Some(url) = attr_val(e, "url").and_then(|u| resolve_http_url(&u, ctx.base)) {
                let mime = attr_val(e, "type").map(|m| m.to_ascii_lowercase());
                let is_audio = mime.as_deref().is_some_and(|m| m.starts_with("audio/"))
                    || looks_like_audio_url(&url);
                if is_audio && ctx.item.audio_url.is_none() {
                    ctx.item.audio_url = Some(url);
                    ctx.item.audio_mime = mime;
                    ctx.item.audio_bytes = attr_val(e, "length").and_then(|s| s.parse().ok());
                }
            }
            true
        }
        "content" if *ctx.in_item && prefix_name == "media:content" => {
            if let Some(url) = attr_val(e, "url").and_then(|u| resolve_http_url(&u, ctx.base)) {
                let mime = attr_val(e, "type").map(|m| m.to_ascii_lowercase());
                let medium = attr_val(e, "medium").map(|m| m.to_ascii_lowercase());
                if (medium.as_deref() == Some("audio")
                    || mime.as_deref().is_some_and(|m| m.starts_with("audio/"))
                    || looks_like_audio_url(&url))
                    && ctx.item.audio_url.is_none()
                {
                    ctx.item.audio_url = Some(url);
                    ctx.item.audio_mime = mime;
                    ctx.item.audio_bytes = attr_val(e, "filesize").and_then(|s| s.parse().ok());
                }
            }
            true
        }
        "thumbnail" => {
            if let Some(url) = attr_val(e, "url").and_then(|u| resolve_http_url(&u, ctx.base)) {
                if *ctx.in_item {
                    ctx.item.artwork_url.get_or_insert(url);
                } else {
                    ctx.feed_artwork_url.get_or_insert(url);
                }
            }
            true
        }
        "chapter" if *ctx.in_item => {
            if let Some(title) = attr_val(e, "title")
                && let Some(start_raw) = attr_val(e, "start")
                && let Some(start_ms) = parse_chapter_time_ms(&start_raw)
            {
                ctx.item.chapters.push(Chapter {
                    start_ms,
                    title,
                    url: attr_val(e, "href").and_then(|u| resolve_http_url(&u, ctx.base)),
                    image_url: attr_val(e, "image").and_then(|u| resolve_http_url(&u, ctx.base)),
                });
            }
            true
        }
        "link" => {
            handle_link_tag(e, self_closing, ctx);
            true
        }
        _ => false,
    }
}

fn handle_link_tag(e: &BytesStart<'_>, self_closing: bool, ctx: &mut OpenTagContext<'_>) {
    if let Some(href) = attr_val(e, "href").and_then(|u| resolve_http_url(&u, ctx.base)) {
        let rel = attr_val(e, "rel").map_or_else(|| "alternate".into(), |r| r.to_ascii_lowercase());
        let mime = attr_val(e, "type").map(|t| t.to_ascii_lowercase());
        if *ctx.in_item {
            if rel == "enclosure"
                && (mime.as_deref().is_some_and(|m| m.starts_with("audio/"))
                    || looks_like_audio_url(&href))
            {
                ctx.item.audio_url.get_or_insert(href);
                ctx.item.audio_mime = ctx.item.audio_mime.take().or(mime);
                ctx.item.audio_bytes = ctx
                    .item
                    .audio_bytes
                    .or_else(|| attr_val(e, "length").and_then(|s| s.parse().ok()));
            } else if rel == "alternate" {
                ctx.item.link.get_or_insert(href);
            }
        } else if rel == "alternate" && *ctx.flavor == FeedFlavor::Atom {
            ctx.feed_site_url.get_or_insert(href);
        }
    } else if !self_closing && !*ctx.in_channel_image {
        *ctx.target = Some(if *ctx.in_item {
            TextTarget::ItemLink
        } else {
            TextTarget::FeedLink
        });
        ctx.text_buf.clear();
    }
}

fn handle_text_target_tag(
    qname: &str,
    prefix_name: &str,
    self_closing: bool,
    ctx: &mut OpenTagContext<'_>,
) {
    match qname {
        "logo" | "icon" if !*ctx.in_item && !self_closing => {
            *ctx.target = Some(TextTarget::FeedImageUrl);
            ctx.text_buf.clear();
        }
        "url" if *ctx.in_channel_image && !self_closing => {
            *ctx.target = Some(TextTarget::FeedImageUrl);
            ctx.text_buf.clear();
        }
        "title" if !*ctx.in_channel_image && !self_closing => {
            *ctx.target = Some(if *ctx.in_item {
                TextTarget::ItemTitle
            } else {
                TextTarget::FeedTitle
            });
            ctx.text_buf.clear();
        }
        "description" | "subtitle" | "tagline" if !*ctx.in_item && !self_closing => {
            *ctx.target = Some(TextTarget::FeedDescription);
            ctx.text_buf.clear();
        }
        "guid" | "id" if *ctx.in_item && !self_closing => {
            *ctx.target = Some(TextTarget::ItemGuid);
            ctx.text_buf.clear();
        }
        "description" | "summary" if *ctx.in_item && !self_closing => {
            if prefix_name == "itunes:summary" && !ctx.item.summary.is_empty() {
                return;
            }
            *ctx.target = Some(TextTarget::ItemSummary);
            ctx.text_buf.clear();
        }
        "encoded" | "content" if *ctx.in_item && !self_closing => {
            *ctx.target = Some(TextTarget::ItemContent);
            ctx.text_buf.clear();
        }
        "author" | "creator" if *ctx.in_item && !self_closing => {
            *ctx.target = Some(TextTarget::ItemAuthor);
            ctx.text_buf.clear();
        }
        "name"
            if *ctx.in_item
                && !self_closing
                && ctx.elem_stack.last().is_some_and(|p| p == "author") =>
        {
            *ctx.target = Some(TextTarget::ItemAuthor);
            ctx.text_buf.clear();
        }
        "pubdate" | "published" | "updated" | "date" if *ctx.in_item && !self_closing => {
            *ctx.target = Some(TextTarget::ItemPublished);
            ctx.text_buf.clear();
        }
        "duration" if *ctx.in_item && !self_closing => {
            *ctx.target = Some(TextTarget::ItemDuration);
            ctx.text_buf.clear();
        }
        "season" if *ctx.in_item && !self_closing => {
            *ctx.target = Some(TextTarget::ItemSeason);
            ctx.text_buf.clear();
        }
        "episode" if *ctx.in_item && !self_closing => {
            *ctx.target = Some(TextTarget::ItemEpisode);
            ctx.text_buf.clear();
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn commit_text_target(
    active: TextTarget,
    raw: &str,
    _in_item: bool,
    feed_title: &mut String,
    feed_description: &mut String,
    feed_site_url: &mut Option<String>,
    feed_artwork_url: &mut Option<String>,
    item: &mut RawItem,
    base: Option<&Url>,
) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    match active {
        TextTarget::FeedTitle => {
            if feed_title.is_empty() {
                trimmed.clone_into(feed_title);
            }
        }
        TextTarget::FeedDescription => {
            if feed_description.is_empty() {
                trimmed.clone_into(feed_description);
            }
        }
        TextTarget::FeedLink => {
            if feed_site_url.is_none() {
                *feed_site_url = resolve_http_url(trimmed, base);
            }
        }
        TextTarget::FeedImageUrl => {
            if feed_artwork_url.is_none() {
                *feed_artwork_url = resolve_http_url(trimmed, base);
            }
        }
        TextTarget::ItemTitle => {
            if item.title.is_empty() {
                trimmed.clone_into(&mut item.title);
            }
        }
        TextTarget::ItemGuid => {
            if item.guid.is_empty() {
                trimmed.clone_into(&mut item.guid);
            }
        }
        TextTarget::ItemLink => {
            if item.link.is_none() {
                item.link = resolve_http_url(trimmed, base);
            }
        }
        TextTarget::ItemSummary => {
            if item.summary.is_empty() {
                trimmed.clone_into(&mut item.summary);
            }
        }
        TextTarget::ItemContent => {
            if item.content_html.is_empty() || trimmed.len() > item.content_html.len() {
                trimmed.clone_into(&mut item.content_html);
            }
        }
        TextTarget::ItemAuthor => {
            if item.author.is_none() {
                item.author = Some(trimmed.to_owned());
            }
        }
        TextTarget::ItemPublished => {
            if item.published_at == 0
                && let Some(ts) = parse_feed_date(trimmed)
            {
                item.published_at = ts;
            }
        }
        TextTarget::ItemDuration => {
            if item.duration_ms.is_none() {
                item.duration_ms = parse_duration_ms(trimmed);
            }
        }
        TextTarget::ItemSeason => {
            if item.season.is_none() {
                item.season = trimmed.parse().ok();
            }
        }
        TextTarget::ItemEpisode => {
            if item.episode_number.is_none() {
                item.episode_number = trimmed.parse().ok();
            }
        }
    }
}

fn elem_key(e: &BytesStart<'_>) -> String {
    e.local_name().as_ref().to_ascii_lowercase()
}

fn full_qname_lower(e: &BytesStart<'_>) -> String {
    e.name().as_ref().to_ascii_lowercase()
}

fn attr_val(e: &BytesStart<'_>, name: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        if attr.key.local_name().as_ref().eq_ignore_ascii_case(name)
            && let Ok(v) = attr.normalized_value(XmlVersion::default())
        {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn resolve_http_url(raw: &str, base: Option<&Url>) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let url = if let Ok(abs) = Url::parse(trimmed) {
        abs
    } else {
        base?.join(trimmed).ok()?
    };
    match url.scheme() {
        "http" | "https" if url.host_str().is_some() => Some(url.to_string()),
        _ => None,
    }
}

fn looks_like_audio_url(url: &str) -> bool {
    let path_only = url.split('?').next().unwrap_or(url);
    std::path::Path::new(path_only)
        .extension()
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("mp3")
                || ext.eq_ignore_ascii_case("m4a")
                || ext.eq_ignore_ascii_case("aac")
                || ext.eq_ignore_ascii_case("ogg")
                || ext.eq_ignore_ascii_case("opus")
                || ext.eq_ignore_ascii_case("wav")
        })
}

/// Parses iTunes duration strings (`HH:MM:SS`, `MM:SS`, or integer/decimal seconds).
#[must_use]
pub fn parse_duration_ms(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let parts: Vec<&str> = s.split(':').collect();
    match parts.as_slice() {
        [secs_str] => {
            if let Ok(whole) = secs_str.parse::<u64>() {
                return Some(whole.saturating_mul(1000));
            }
            if let Some((w, f)) = secs_str.split_once('.') {
                let whole = w.parse::<u64>().ok()?;
                let millis = parse_frac_millis(f);
                return Some(whole.saturating_mul(1000).saturating_add(millis));
            }
            None
        }
        [mins_str, secs_str] => {
            let mins: u64 = mins_str.parse().ok()?;
            let secs: u64 = secs_str.split('.').next()?.parse().ok()?;
            Some((mins.saturating_mul(60) + secs).saturating_mul(1000))
        }
        [hrs_str, mins_str, secs_str] => {
            let hrs: u64 = hrs_str.parse().ok()?;
            let mins: u64 = mins_str.parse().ok()?;
            let secs: u64 = secs_str.split('.').next()?.parse().ok()?;
            Some((hrs.saturating_mul(3600) + mins.saturating_mul(60) + secs).saturating_mul(1000))
        }
        _ => None,
    }
}

fn parse_chapter_time_ms(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if let Some((base, frac)) = s.split_once('.') {
        let base_ms = parse_duration_ms(base)?;
        Some(base_ms.saturating_add(parse_frac_millis(frac)))
    } else {
        parse_duration_ms(s)
    }
}

fn parse_frac_millis(frac: &str) -> u64 {
    let digits: String = frac.chars().take(3).filter(char::is_ascii_digit).collect();
    match digits.len() {
        0 => 0,
        1 => digits.parse::<u64>().unwrap_or(0) * 100,
        2 => digits.parse::<u64>().unwrap_or(0) * 10,
        _ => digits.parse::<u64>().unwrap_or(0),
    }
}

/// Parses RFC 3339 / ISO 8601 and RFC 2822 / RSS `pubDate` strings into Unix seconds.
#[must_use]
pub fn parse_feed_date(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(ts) = parse_rfc3339(s) {
        return Some(ts);
    }
    parse_rfc2822(s)
}

fn parse_rfc2822(raw: &str) -> Option<i64> {
    let after_day = raw
        .split_once(',')
        .map_or(raw.trim(), |(_, rest)| rest.trim());
    let tokens: Vec<&str> = after_day.split_whitespace().collect();
    if tokens.len() < 4 {
        return None;
    }
    let day: i64 = tokens[0].parse().ok()?;
    let month = match tokens[1].to_ascii_lowercase().as_str() {
        "jan" | "january" => 1,
        "feb" | "february" => 2,
        "mar" | "march" => 3,
        "apr" | "april" => 4,
        "may" => 5,
        "jun" | "june" => 6,
        "jul" | "july" => 7,
        "aug" | "august" => 8,
        "sep" | "sept" | "september" => 9,
        "oct" | "october" => 10,
        "nov" | "november" => 11,
        "dec" | "december" => 12,
        _ => return None,
    };
    let mut year: i64 = tokens[2].parse().ok()?;
    if year < 100 {
        year += if year >= 70 { 1900 } else { 2000 };
    }
    let hms: Vec<&str> = tokens[3].split(':').collect();
    if hms.len() < 2 {
        return None;
    }
    let hour: i64 = hms[0].parse().ok()?;
    let minute: i64 = hms[1].parse().ok()?;
    let second: i64 = hms.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
    if !(1..=31).contains(&day) || !(0..=23).contains(&hour) || !(0..=59).contains(&minute) {
        return None;
    }

    let tz_offset_secs = tokens.get(4).map_or(0, |tz| parse_tz_offset(tz));
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second.min(59) - tz_offset_secs)
}

fn parse_tz_offset(tz: &str) -> i64 {
    match tz.to_ascii_uppercase().as_str() {
        "GMT" | "UTC" | "UT" | "Z" => 0,
        "EDT" => -4 * 3600,
        "EST" | "CDT" => -5 * 3600,
        "CST" | "MDT" => -6 * 3600,
        "MST" | "PDT" => -7 * 3600,
        "PST" => -8 * 3600,
        _ => {
            let sign = if tz.starts_with('-') {
                -1
            } else if tz.starts_with('+') {
                1
            } else {
                return 0;
            };
            let clean: String = tz[1..].chars().filter(char::is_ascii_digit).collect();
            if clean.len() < 4 {
                return 0;
            }
            let h = clean[0..2].parse::<i64>().unwrap_or(0);
            let m = clean[2..4].parse::<i64>().unwrap_or(0);
            sign * (h * 3600 + m * 60)
        }
    }
}

/// Strips dangerous tags (`script`, `style`, `iframe`, `object`, `embed`,
/// `form`, `noscript`) and `on*`/`javascript:` attributes from HTML bodies.
#[must_use]
pub fn sanitize_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    let mut skip_until_close: Option<&'static str> = None;

    while let Some(lt) = rest.find('<') {
        let before = &rest[..lt];
        if skip_until_close.is_none() {
            out.push_str(before);
        }
        rest = &rest[lt..];
        let Some(gt) = rest.find('>') else {
            if skip_until_close.is_none() {
                out.push_str(rest);
            }
            return out;
        };
        let tag_full = &rest[1..gt];
        rest = &rest[(gt + 1)..];
        let trimmed = tag_full.trim();
        if trimmed.is_empty() || trimmed.starts_with('!') || trimmed.starts_with('?') {
            continue;
        }
        let is_close = trimmed.starts_with('/');
        let name_part = if is_close { &trimmed[1..] } else { trimmed };
        let tag_name = name_part
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();

        if let Some(blocked) = skip_until_close {
            if is_close && tag_name == blocked {
                skip_until_close = None;
            }
            continue;
        }

        if let Some(blocked) = blocked_container_tag(&tag_name) {
            if !is_close && !trimmed.ends_with('/') {
                skip_until_close = Some(blocked);
            }
            continue;
        }

        if matches!(
            tag_name.as_str(),
            "link" | "meta" | "base" | "input" | "button"
        ) {
            continue;
        }

        if is_close {
            out.push_str("</");
            out.push_str(&tag_name);
            out.push('>');
            continue;
        }

        let self_close = trimmed.ends_with('/');
        out.push('<');
        out.push_str(&tag_name);
        if tag_name == "a"
            && let Some(href) = extract_safe_attr(name_part, "href", true)
        {
            out.push_str(" href=\"");
            out.push_str(&href);
            out.push('"');
        } else if tag_name == "img" {
            if let Some(src) = extract_safe_attr(name_part, "src", true) {
                out.push_str(" src=\"");
                out.push_str(&src);
                out.push('"');
            }
            if let Some(alt) = extract_safe_attr(name_part, "alt", false) {
                out.push_str(" alt=\"");
                out.push_str(&alt);
                out.push('"');
            }
        }
        if self_close {
            out.push_str(" /");
        }
        out.push('>');
    }
    if skip_until_close.is_none() {
        out.push_str(rest);
    }
    out
}

fn blocked_container_tag(tag: &str) -> Option<&'static str> {
    match tag {
        "script" => Some("script"),
        "style" => Some("style"),
        "iframe" => Some("iframe"),
        "object" => Some("object"),
        "embed" => Some("embed"),
        "form" => Some("form"),
        "svg" => Some("svg"),
        _ => None,
    }
}

fn extract_safe_attr(tag_body: &str, attr_name: &str, check_url: bool) -> Option<String> {
    let lower = tag_body.to_ascii_lowercase();
    let needle = format!("{attr_name}=");
    let pos = lower.find(&needle)?;
    let after = tag_body[(pos + needle.len())..].trim_start();
    let raw_val = if let Some(rest) = after.strip_prefix('"') {
        rest.split('"').next()?
    } else if let Some(rest) = after.strip_prefix('\'') {
        rest.split('\'').next()?
    } else {
        after.split_whitespace().next()?
    };
    let clean = raw_val.trim();
    if clean.is_empty() {
        return None;
    }
    if check_url {
        let l = clean.to_ascii_lowercase();
        if !(l.starts_with("http://") || l.starts_with("https://") || l.starts_with('/')) {
            return None;
        }
    }
    Some(clean.replace('"', "&quot;"))
}

/// Converts HTML into readable plain text, decoding common entities and
/// preserving paragraph line breaks.
#[must_use]
pub fn html_to_plain_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut chars = html.chars().peekable();
    let mut tag_buf = String::new();
    let mut in_tag = false;

    while let Some(c) = chars.next() {
        if in_tag {
            if c == '>' {
                in_tag = false;
                let tag = tag_buf
                    .trim()
                    .trim_start_matches('/')
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(
                    tag.as_str(),
                    "p" | "div" | "br" | "li" | "h1" | "h2" | "h3" | "h4" | "blockquote"
                ) && !out.ends_with("\n\n")
                {
                    if tag == "li" && !tag_buf.trim().starts_with('/') {
                        if !out.ends_with('\n') && !out.is_empty() {
                            out.push('\n');
                        }
                        out.push_str("• ");
                    } else if !out.is_empty() {
                        out.push('\n');
                    }
                }
                tag_buf.clear();
            } else {
                tag_buf.push(c);
            }
            continue;
        }
        if c == '<' {
            in_tag = true;
            tag_buf.clear();
            continue;
        }
        if c == '&' {
            let mut entity = String::new();
            let mut found_semi = false;
            for _ in 0..10 {
                match chars.peek().copied() {
                    Some(';') => {
                        let _ = chars.next();
                        found_semi = true;
                        break;
                    }
                    Some(ec) if ec.is_ascii_alphanumeric() || ec == '#' => {
                        entity.push(ec);
                        let _ = chars.next();
                    }
                    _ => break,
                }
            }
            if found_semi {
                if let Some(ch) = decode_html_entity(&entity) {
                    out.push(ch);
                } else {
                    out.push('&');
                    out.push_str(&entity);
                    out.push(';');
                }
            } else {
                out.push('&');
                out.push_str(&entity);
            }
            continue;
        }
        out.push(c);
    }

    let mut collapsed = String::with_capacity(out.len());
    let mut empty_run = 0u8;
    for line in out.lines() {
        let trimmed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if trimmed.is_empty() {
            if !collapsed.is_empty() && empty_run == 0 {
                collapsed.push('\n');
                empty_run = 1;
            }
        } else {
            if !collapsed.is_empty() {
                collapsed.push('\n');
            }
            collapsed.push_str(&trimmed);
            empty_run = 0;
        }
    }
    collapsed
}

fn decode_html_entity(raw: &str) -> Option<char> {
    if let Some(ch) = decode_xml_entity(raw) {
        return Some(ch);
    }
    match raw {
        "nbsp" => Some(' '),
        "mdash" => Some('—'),
        "ndash" => Some('–'),
        "hellip" => Some('…'),
        "rsquo" | "lsquo" => Some('\''),
        "rdquo" | "ldquo" => Some('"'),
        _ => None,
    }
}

fn truncate_summary(text: &str, max_chars: usize) -> String {
    let single_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (idx, ch) in single_line.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn parses_podcast_rss_with_itunes_and_chapters() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
        <rss version="2.0"
             xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"
             xmlns:content="http://purl.org/rss/1.0/modules/content/"
             xmlns:psc="http://podlove.org/simple-chapters">
          <channel>
            <title>Systems &amp; Sound</title>
            <link>https://podcast.example/</link>
            <description>Deep dives into systems engineering.</description>
            <itunes:image href="https://podcast.example/cover.jpg" />
            <item>
              <guid>ep-42</guid>
              <title>Episode 42: Rust &amp; ATProto</title>
              <link>https://podcast.example/ep/42</link>
              <pubDate>Thu, 10 Dec 2026 12:00:00 +0000</pubDate>
              <enclosure url="https://cdn.example/ep42.mp3" type="audio/mpeg" length="12345678" />
              <itunes:duration>01:02:03</itunes:duration>
              <itunes:season>2</itunes:season>
              <itunes:episode>42</itunes:episode>
              <itunes:image href="https://podcast.example/ep42.jpg" />
              <content:encoded><![CDATA[<p>Show notes with <script>alert(1)</script>safe <a href="https://example.com" onclick="evil()">link</a>.</p>]]></content:encoded>
              <psc:chapters>
                <psc:chapter start="00:00:00.000" title="Intro" />
                <psc:chapter start="00:15:30" title="Spaces Architecture" href="https://atproto.com" />
              </psc:chapters>
            </item>
          </channel>
        </rss>"#;

        let feed = parse_feed(xml, "https://podcast.example/feed.xml").unwrap();
        assert_eq!(feed.kind, FeedKind::Podcast);
        assert_eq!(feed.title, "Systems & Sound");
        assert_eq!(
            feed.artwork_url.as_deref(),
            Some("https://podcast.example/cover.jpg")
        );
        assert_eq!(feed.items.len(), 1);
        let ep = &feed.items[0];
        assert_eq!(ep.guid, "ep-42");
        assert_eq!(
            ep.audio_url.as_deref(),
            Some("https://cdn.example/ep42.mp3")
        );
        assert_eq!(ep.duration_ms, Some(3_723_000));
        assert_eq!(ep.season, Some(2));
        assert_eq!(ep.episode_number, Some(42));
        assert_eq!(ep.chapters.len(), 2);
        assert_eq!(ep.chapters[1].start_ms, 930_000);
        assert!(!ep.content_html.contains("script"));
        assert!(!ep.content_html.contains("onclick"));
        assert!(ep.content_html.contains("https://example.com"));
        assert!(ep.published_at > 1_700_000_000);
    }

    #[test]
    fn parses_atom_feed_articles() {
        let xml = br#"<?xml version="1.0" encoding="utf-8"?>
        <feed xmlns="http://www.w3.org/2005/Atom">
          <title>Rawkode Notes</title>
          <link rel="alternate" href="https://rawkode.academy/"/>
          <subtitle>Cloud native engineering.</subtitle>
          <entry>
            <id>tag:rawkode.academy,2026:1</id>
            <title>Material You in Flutter</title>
            <link rel="alternate" href="https://rawkode.academy/articles/material-you"/>
            <updated>2026-12-10T08:30:00Z</updated>
            <author><name>David</name></author>
            <content type="html">&lt;p&gt;Dynamic palettes rock.&lt;/p&gt;</content>
          </entry>
        </feed>"#;

        let feed = parse_feed(xml, "https://rawkode.academy/rss.xml").unwrap();
        assert_eq!(feed.kind, FeedKind::Article);
        assert_eq!(feed.site_url.as_deref(), Some("https://rawkode.academy/"));
        assert_eq!(feed.items.len(), 1);
        assert_eq!(feed.items[0].author.as_deref(), Some("David"));
        assert_eq!(feed.items[0].audio_url, None);
    }

    proptest! {
        #[test]
        fn arbitrary_bytes_never_panic_parse_feed(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
            let _ = parse_feed(&bytes, "https://example.com/feed.xml");
        }
    }
}
