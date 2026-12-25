//! Browsing a repository's code: `/-/api/tree/<repo path>/-/code/…` reads the Git host's
//! browsing API (walgit `web/API.md`) for the repository's location, as the forge's own client,
//! after the caller passed the forge's read check like every other `GET`.
//!
//! Only the read endpoints are reachable: `refs`, `refs/{branches,tags}`, `resolve/…`,
//! `tree/…`, `blob/…`, `commits` and `commit/{rev}`. The Git host's administration, settings,
//! policy, operations and task routes are not. Each commit the host lists or shows gains its
//! Jujutsu `change_id` when it records one.

use axum::Json;
use axum::body::Body;
use axum::extract::Query;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tartan_forge::{
    BrowseReply, ChangeRevisions, NodeInfo, ObjectNotServed, git_host_browse, git_host_conflicts,
    git_host_jj_commits, git_host_search, is_change_id, repo_handle,
};

use crate::ApiError;
use crate::gateway::GatewayState;

/// The most commits one page may ask the Git host for, so change ids stay cheap to read.
const PAGE_MAX: usize = 200;

/// The Git host's read endpoints a request may name, by first segment.
pub(crate) fn allowed(rest: &str) -> bool {
    let mut segments = rest.split('/');
    let first = segments.next().unwrap_or_default();
    let tail: Vec<&str> = segments.collect();
    if tail.iter().any(|s| matches!(*s, "." | "..")) || rest.contains('\\') {
        return false;
    }
    match first {
        "refs" => matches!(tail.as_slice(), [] | ["branches"] | ["tags"]),
        "commits" => tail.is_empty(),
        "commit" => tail.len() == 1 && !tail[0].is_empty(),
        "resolve" => true,
        "tree" | "blob" => !tail.is_empty() && !tail[0].is_empty(),
        // Answered by the forge, not the Git host: a change's recorded revisions.
        "revisions" => matches!(tail.as_slice(), [change] if is_change_id(change)),
        // Answered by the forge from its object cache: a commit's paths and text, searched.
        "search" => matches!(tail.as_slice(), [sha] if is_full_sha(sha)),
        // Answered by the forge from its object cache: the conflict Jujutsu recorded.
        "conflicts" => matches!(tail.as_slice(), [sha] if is_full_sha(sha)),
        _ => false,
    }
}

/// The longest search query, in characters.
const QUERY_MAX: usize = 200;

/// Whether `text` is a full lowercase hex object id.
pub(crate) fn is_full_sha(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn query_params(
    query: Option<&str>,
) -> Result<std::collections::HashMap<String, String>, ApiError> {
    let uri: axum::http::Uri = format!("/?{}", query.unwrap_or_default())
        .parse()
        .map_err(|_| ApiError::BadRequest("the query string is not valid".to_owned()))?;
    let Query(params) = Query::<std::collections::HashMap<String, String>>::try_from_uri(&uri)
        .map_err(|error| ApiError::BadRequest(error.to_string()))?;
    Ok(params)
}

/// The `q` of a search's query string: empty lists paths only; longer than [`QUERY_MAX`] is
/// refused.
fn search_query(query: Option<&str>) -> Result<String, ApiError> {
    let params = query_params(query)?;
    let q = params.get("q").cloned().unwrap_or_default();
    if q.chars().count() > QUERY_MAX {
        return Err(ApiError::BadRequest(format!(
            "a search is at most {QUERY_MAX} characters"
        )));
    }
    Ok(q)
}

/// Percent-encodes one path segment: everything but RFC 3986's unreserved characters.
fn encode_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub(crate) fn encode_path(rest: &str) -> String {
    rest.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

/// Where the web reads a configured image: the file's raw bytes at `image.sha`, through this
/// API, so it is served with the repository's own read check.
pub(crate) fn image_url(repo: &str, image: &tartan_forge::RepoImage) -> String {
    format!(
        "/-/api/tree/{repo}/-/code/blob/{}/{}?raw&v=2",
        encode_segment(&image.sha),
        encode_path(&image.path)
    )
}

/// Match a configured image's extension and signature. This is a media-type
/// check, not an image decoder. Leave mismatches in the host's safe raw type.
fn image_type(rest: &str, data: &[u8]) -> Option<&'static str> {
    let extension = rest.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match extension.as_str() {
        "svg" if svg_root(data) => "image/svg+xml",
        "png" if data.starts_with(b"\x89PNG\r\n\x1a\n") => "image/png",
        "jpg" | "jpeg" if data.starts_with(b"\xff\xd8\xff") => "image/jpeg",
        "gif" if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") => "image/gif",
        "webp" if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") => "image/webp",
        "avif" if avif_brand(data) => "image/avif",
        _ => return None,
    })
}

// An AVIF may declare avif/avis as the major brand or a compatible
// brand in the first ftyp box. The minor version is not a brand.
fn avif_brand(data: &[u8]) -> bool {
    let Some(header) = data.first_chunk::<4>() else {
        return false;
    };
    let size = u32::from_be_bytes(*header) as usize;
    let Some(file_type) = data.get(8..size) else {
        return false;
    };
    let (brands, remainder) = file_type.as_chunks::<4>();
    data.get(4..8) == Some(b"ftyp")
        && remainder.is_empty()
        && brands.len() >= 2
        && brands
            .iter()
            .enumerate()
            .any(|(index, brand)| index != 1 && matches!(brand, b"avif" | b"avis"))
}

// Read the document element, allowing declarations and comments, never
// treating an embedded <svg> in a non-SVG document as an image.
fn svg_root(data: &[u8]) -> bool {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_reader(data);
    reader.config_mut().trim_text(true);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag) | Event::Empty(tag)) => return tag.name().as_ref() == b"svg",
            Ok(Event::Decl(_) | Event::Comment(_) | Event::DocType(_) | Event::PI(_)) => {}
            _ => return false,
        }
    }
}

fn raw_image_type(rest: &str, reply: &BrowseReply) -> Result<Option<&'static str>, ApiError> {
    // An older Git host may still send a JSON descriptor on the raw route.
    // Never give it a file type or the immutable cache headers of a blob.
    let media = reply
        .content_type
        .as_deref()
        .unwrap_or_default()
        .split(';')
        .next();
    if !matches!(media, Some("text/plain" | "application/octet-stream")) {
        return Err(ApiError::Unavailable(anyhow::anyhow!(
            "Git host did not return raw bytes"
        )));
    }
    Ok(image_type(rest, &reply.body))
}

/// The repository's location on the Git host, as `(owner, name)`.
pub(crate) fn location(node: &NodeInfo) -> Result<(String, String), ApiError> {
    node.git_location
        .as_deref()
        .and_then(|location| location.split_once('/'))
        .map(|(owner, name)| (owner.to_owned(), name.to_owned()))
        .ok_or_else(|| {
            ApiError::Unavailable(anyhow::anyhow!(
                "repository {} has no Git host location",
                node.path
            ))
        })
}

/// Answers one browsing request for a resolved repository node: the tree resource
/// `-/code/<rest>`, where an empty `rest` is `refs` (the default branch). `rest` must already
/// have passed [`allowed`].
pub(crate) async fn browse_node(
    state: &GatewayState,
    node: &NodeInfo,
    rest: &str,
    query: Option<&str>,
    headers: &HeaderMap,
) -> Result<Response, ApiError> {
    if let Some(change) = rest.strip_prefix("revisions/") {
        let revisions = repo_handle(&state.client, &node.id, node.pool.clone())?
            .send(ChangeRevisions {
                change_id: change.to_owned(),
            })
            .await?;
        return Ok(Json(json!({ "change_id": change, "revisions": revisions })).into_response());
    }
    let (owner, name) = location(node)?;
    if let Some(sha) = rest.strip_prefix("conflicts/") {
        let found = git_host_conflicts(&owner, &name, sha)
            .await
            .map_err(|error| match error.downcast_ref::<ObjectNotServed>() {
                Some(_) => ApiError::NotFound(format!("commit {sha}")),
                None => ApiError::Unavailable(error),
            })?;
        return Ok(Json(found).into_response());
    }
    if let Some(sha) = rest.strip_prefix("search/") {
        let q = search_query(query)?;
        let found = git_host_search(&owner, &name, sha, &q)
            .await
            .map_err(|error| match error.downcast_ref::<ObjectNotServed>() {
                Some(_) => ApiError::NotFound(format!("commit {sha}")),
                None => ApiError::Unavailable(error),
            })?;
        return Ok(Json(found).into_response());
    }
    let query = query.map(|q| cap_page(rest, q));
    let if_none_match = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok());
    let reply = git_host_browse(
        &owner,
        &name,
        &encode_path(rest),
        query.as_deref(),
        if_none_match,
    )
    .await
    .map_err(ApiError::Unavailable)?;
    let first = rest.split('/').next().unwrap_or_default();
    if reply.status == 200 && matches!(first, "commits" | "commit") {
        return with_jj(&owner, &name, first, reply).await;
    }
    let image = if reply.status == 200
        && first == "blob"
        && query_params(query.as_deref())?.contains_key("raw")
    {
        raw_image_type(rest, &reply)?
    } else {
        None
    };
    let mut response = respond(reply, None);
    if let Some(image) = image {
        // The API's `Content-Security-Policy: sandbox` keeps an SVG opened on its own inert.
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, HeaderValue::from_static(image));
    }
    Ok(response)
}

/// Caps a commits page's `n` at [`PAGE_MAX`]; other queries pass unchanged.
fn cap_page(rest: &str, query: &str) -> String {
    if rest != "commits" {
        return query.to_owned();
    }
    query
        .split('&')
        .map(|pair| match pair.split_once('=') {
            Some(("n", value)) => {
                let n = value.parse::<usize>().unwrap_or(PAGE_MAX).min(PAGE_MAX);
                format!("n={n}")
            }
            _ => pair.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// The commits of a `commits` page or a `commit` answer, as mutable JSON objects.
fn commits_of<'a>(kind: &str, body: &'a mut Value) -> Vec<&'a mut Value> {
    match kind {
        "commits" => body
            .get_mut("commits")
            .and_then(Value::as_array_mut)
            .map(|commits| commits.iter_mut().collect())
            .unwrap_or_default(),
        _ => body.get_mut("commit").into_iter().collect(),
    }
}

/// Adds what Jujutsu recorded to each commit: `change_id` (null for a plain Git commit) and
/// `conflicted`.
async fn with_jj(
    owner: &str,
    name: &str,
    kind: &str,
    reply: BrowseReply,
) -> Result<Response, ApiError> {
    let Ok(mut body) = serde_json::from_slice::<Value>(&reply.body) else {
        return Ok(respond(reply, None));
    };
    let shas: Vec<String> = commits_of(kind, &mut body)
        .iter()
        .filter_map(|commit| commit.get("sha").and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    // Change ids are an addition: a failure to read them leaves the commits as the host
    // listed them.
    let found = match git_host_jj_commits(owner, name, &shas).await {
        Ok(found) => found,
        Err(error) => {
            tracing::warn!(%owner, %name, error = %format!("{error:#}"), "could not read change ids");
            Default::default()
        }
    };
    for commit in commits_of(kind, &mut body) {
        let info = commit
            .get("sha")
            .and_then(Value::as_str)
            .and_then(|sha| found.get(sha))
            .cloned()
            .unwrap_or_default();
        if let Some(object) = commit.as_object_mut() {
            object.insert(
                "change_id".to_owned(),
                info.change_id.map_or(Value::Null, Value::String),
            );
            object.insert(
                "conflicted".to_owned(),
                Value::Bool(info.conflict_sides > 0),
            );
        }
    }
    let bytes = serde_json::to_vec(&body).map_err(|e| ApiError::Unavailable(e.into()))?;
    Ok(respond(reply, Some(bytes)))
}

/// The Git host's answer as the forge's, with its body replaced by `body` when given.
fn respond(reply: BrowseReply, body: Option<Vec<u8>>) -> Response {
    let status = StatusCode::from_u16(reply.status).unwrap_or(StatusCode::BAD_GATEWAY);
    if status.is_server_error() {
        let text = String::from_utf8_lossy(&reply.body)
            .chars()
            .take(300)
            .collect::<String>();
        tracing::warn!(%status, %text, "the Git host's browsing API failed");
    }
    let mut response = Response::new(Body::from(body.unwrap_or(reply.body)));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    let mut set = |name: header::HeaderName, value: Option<String>| {
        if let Some(value) = value.and_then(|v| HeaderValue::from_str(&v).ok()) {
            headers.insert(name, value);
        }
    };
    // Errors are plain text; anything else keeps the host's type.
    let content_type = reply
        .content_type
        .filter(|t| {
            t.starts_with("application/json")
                || t.starts_with("text/plain")
                || t == "application/octet-stream"
        })
        .or_else(|| Some("text/plain; charset=utf-8".to_owned()));
    set(header::CONTENT_TYPE, content_type);
    set(header::CACHE_CONTROL, reply.cache_control);
    set(header::ETAG, reply.etag);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_images_are_read_raw_through_the_api() {
        let image = tartan_forge::RepoImage {
            path: "projects/tartan/assets/tartan logo.svg".into(),
            sha: "0123abcd".into(),
        };
        assert_eq!(
            image_url("rawkode-academy", &image),
            "/-/api/tree/rawkode-academy/-/code/blob/0123abcd/projects/tartan/assets/tartan%20logo.svg?raw&v=2"
        );
    }

    #[test]
    fn raw_images_need_a_matching_signature_and_a_raw_response() {
        for (path, data, expected) in [
            (
                "logo.SVG",
                b"<?xml version=\"1.0\"?>\n<!-- logo --><svg/>".as_slice(),
                "image/svg+xml",
            ),
            ("logo.png", b"\x89PNG\r\n\x1a\n", "image/png"),
            ("cover.JPEG", b"\xff\xd8\xff\xe0", "image/jpeg"),
            ("a.gif", b"GIF89a", "image/gif"),
            ("photo.webp", b"RIFF\x00\x00\x00\x00WEBP", "image/webp"),
            (
                "photo.avif",
                b"\0\0\0\x14ftypmif1\0\0\0\0avif",
                "image/avif",
            ),
        ] {
            assert_eq!(image_type(path, data), Some(expected));
            assert_eq!(image_type(path, br#"{"binary":true}"#), None);
        }
        assert_eq!(image_type("fake.svg", b"<html><svg/></html>"), None);
        assert_eq!(image_type("fake.avif", b"\0\0\0\x10ftypmif1avif"), None);
        assert_eq!(image_type("README.md", b"GIF89a"), None);
        let descriptor = BrowseReply {
            status: 200,
            content_type: Some("application/json; charset=utf-8".into()),
            cache_control: None,
            etag: None,
            body: br#"{"binary":true}"#.to_vec(),
        };
        assert!(raw_image_type("logo.png", &descriptor).is_err());
    }

    #[test]
    fn only_read_endpoints_are_allowed() {
        for rest in [
            "refs",
            "refs/branches",
            "refs/tags",
            "resolve",
            "resolve/main/src",
            "tree/main",
            "tree/0123/src/lib.rs",
            "blob/main/README.md",
            "commits",
            "commit/abc123",
            "revisions/zzzzyyyyxxxxwwwwvvvvuuuuttttssss",
            "search/0123456789abcdef0123456789abcdef01234567",
            "conflicts/0123456789abcdef0123456789abcdef01234567",
        ] {
            assert!(allowed(rest), "{rest}");
        }
        for rest in [
            "",
            "settings",
            "policy",
            "ops/fsck",
            "tasks",
            "overview",
            "refs/heads",
            "commit",
            "commit/a/b",
            "tree",
            "tree/main/../../x",
            "blob/main/./x",
            "revisions",
            "revisions/abc",
            "revisions/zzzzyyyyxxxxwwwwvvvvuuuuttttssss/x",
            "search",
            "search/main",
            "conflicts/main",
            "conflicts/abc123",
            "search/0123456789ABCDEF0123456789abcdef01234567",
        ] {
            assert!(!allowed(rest), "{rest}");
        }
    }

    #[test]
    fn segments_are_encoded() {
        assert_eq!(
            encode_path("blob/main/a b/c#d.rs"),
            "blob/main/a%20b/c%23d.rs"
        );
        assert_eq!(encode_path("tree/feature/x"), "tree/feature/x");
    }

    #[test]
    fn commit_pages_are_capped() {
        assert_eq!(
            cap_page("commits", "ref=main&n=5000&skip=3"),
            "ref=main&n=200&skip=3"
        );
        assert_eq!(cap_page("commits", "ref=main&n=20"), "ref=main&n=20");
        assert_eq!(cap_page("refs/branches", "n=5000"), "n=5000");
    }

    #[test]
    fn change_ids_attach_to_commits() {
        let mut page = serde_json::json!({"commits": [{"sha": "a"}, {"sha": "b"}]});
        assert_eq!(commits_of("commits", &mut page).len(), 2);
        let mut one = serde_json::json!({"commit": {"sha": "a"}, "patch": ""});
        assert_eq!(commits_of("commit", &mut one).len(), 1);
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;

    #[test]
    fn search_queries_are_decoded_and_bounded() {
        assert_eq!(search_query(None).ok(), Some(String::new()));
        assert_eq!(
            search_query(Some("q=fn%20main&x=1")).ok(),
            Some("fn main".to_owned())
        );
        assert_eq!(search_query(Some("q=a+b")).ok(), Some("a b".to_owned()));
        let long = format!("q={}", "x".repeat(QUERY_MAX + 1));
        assert!(search_query(Some(&long)).is_err());
    }
}
