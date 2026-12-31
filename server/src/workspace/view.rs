//! The sandboxed content server: card files at `/view/{grant}/{*path}`.
//!
//! Card files are written by agents and repositories, so they are untrusted, and an
//! HTML report may run scripts. They must never run with Workbench's origin, which can
//! start shells. So:
//! * the path is public (the auth guard covers `/api` only) and an unguessable grant
//!   token is the capability: one card folder plus the scope's `_shared/`, 12 hours;
//! * every response, errors included, carries [`CSP`]. Its sandbox has no
//!   `allow-same-origin`, so a report gets an opaque origin: no Workbench cookies, no
//!   readable `/api`, no access to the parent page;
//! * dotfiles and credential names are refused and paths resolve with symlink
//!   containment;
//! * HTML gets [`PRELUDE`] inserted (a dark default look, external links handed to
//!   Workbench), everything else is streamed as is, with byte ranges.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use axum::body::{Body, Bytes};
use axum::extract::rejection::PathRejection;
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use futures::StreamExt;
use parking_lot::Mutex;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

use super::store;
use crate::app::AppState;
use crate::util;

/// How long a grant works.
pub const GRANT_TTL_MS: i64 = 12 * 60 * 60 * 1000;
/// A grant is handed out again while it has more than this left.
const REUSE_LEFT_MS: i64 = 60 * 60 * 1000;
/// Live grants kept at most (the one expiring soonest makes room).
const MAX_GRANTS: usize = 4096;
/// Bytes of an HTML file searched for the place of the prelude.
const SNIFF: usize = 64 * 1024;
/// Streaming chunk size.
const CHUNK: usize = 64 * 1024;

/// Sent with every response. Scripts may run and open popups (which stay sandboxed:
/// no `allow-popups-to-escape-sandbox`, whose popups keep `opener` and could run
/// Workbench on a URL the report chose), downloads work, and the page may load only
/// from its own server, inline, `data:` and `blob:`. No `allow-same-origin`, no
/// `allow-top-navigation`.
pub const CSP: &str = "sandbox allow-scripts allow-popups allow-downloads; default-src 'self' 'unsafe-inline' data: blob:";

/// Inserted into every UTF-8 HTML file, as early in `<head>` as it can go.
///
/// * A dark default: color scheme, background, text and thin scrollbars, at zero
///   specificity (`:where`), so any rule of the report's own wins.
/// * External links: a click (or middle click) on an http(s) link to another origin
///   is posted to Workbench (`{type: 'workbench:open-link', href}`, handled by the
///   web app's `HtmlView`) when the report is framed; in a tab of its own the link
///   simply opens in that tab, because a popup from a sandboxed page stays sandboxed.
/// * Live data: `workbench.query` (`assets/prelude-query.js`) asks the framing page.
pub const PRELUDE: &str = concat!(
    r#"<meta name="color-scheme" content="dark">"#,
    r#"<style data-workbench-chrome>"#,
    ":where(html){background:#1e1f22;color:#dfe1e5;scrollbar-color:#4e5157 transparent}",
    ":where(*){scrollbar-width:thin}",
    "::-webkit-scrollbar{width:10px;height:10px}",
    "::-webkit-scrollbar-track,::-webkit-scrollbar-corner{background:transparent}",
    "::-webkit-scrollbar-thumb{background:#4e5157;border:2px solid transparent;border-radius:8px;background-clip:padding-box}",
    "</style>",
    r#"<script data-workbench-chrome>"#,
    "(function(){",
    "function follow(e){",
    "if(e.defaultPrevented||(e.type==='auxclick'&&e.button!==1))return;",
    "var t=e.target,a=t&&t.closest?t.closest('a[href]'):null;",
    "if(!a||a.hasAttribute('download'))return;",
    "var u;try{u=new URL(a.getAttribute('href'),document.baseURI)}catch(_){return}",
    "if((u.protocol!=='http:'&&u.protocol!=='https:')||u.origin===location.origin)return;",
    "if(window.parent!==window){e.preventDefault();window.parent.postMessage({type:'workbench:open-link',href:u.href},'*')}",
    "else{a.setAttribute('target','_self')}",
    "}",
    "document.addEventListener('click',follow,true);",
    "document.addEventListener('auxclick',follow,true);",
    "})();",
    "</script>",
    "<script data-workbench-query>",
    include_str!("assets/prelude-query.js"),
    "</script>",
);

const NOT_FOUND: &str = "not found";
const EXPIRED: &str = "This link has expired. Reopen the card in Workbench.";
const PRIVATE: &str = "Private files are not served.";
const ESCAPES: &str = "Links that leave the card folder are not served.";
const UNREADABLE: &str = "cannot read this file";

// ---------------------------------------------------------------- grants

struct Grant {
    /// The directory holding card folders (a scope's, or a repository's `workspace/`).
    root: PathBuf,
    folder: String,
    expires: i64,
}

/// Grant tokens → what they open. In memory only: a restart ends every grant.
#[derive(Default)]
pub struct Grants {
    live: Mutex<HashMap<String, Grant>>,
}

impl Grants {
    /// A token for `root/folder` (plus `root/_shared`) and when it expires, in ms. A
    /// token that still has over an hour left is reused, so card URLs stay stable.
    pub fn mint(&self, root: &Path, folder: &str) -> (String, i64) {
        self.mint_at(root, folder, util::now_ms())
    }

    fn mint_at(&self, root: &Path, folder: &str, now: i64) -> (String, i64) {
        let mut live = self.live.lock();
        live.retain(|_, g| g.expires > now);
        if let Some((token, g)) = live.iter().find(|(_, g)| g.folder == folder && g.root == root && g.expires - now > REUSE_LEFT_MS) {
            return (token.clone(), g.expires);
        }
        if live.len() >= MAX_GRANTS {
            if let Some(soonest) = live.iter().min_by_key(|(_, g)| g.expires).map(|(t, _)| t.clone()) {
                live.remove(&soonest);
            }
        }
        let token = util::random_token(24);
        let expires = now + GRANT_TTL_MS;
        live.insert(token.clone(), Grant { root: root.to_path_buf(), folder: folder.to_string(), expires });
        (token, expires)
    }

    /// The root and card folder of a grant that has not expired.
    fn lookup(&self, token: &str) -> Option<(PathBuf, String)> {
        let now = util::now_ms();
        self.live.lock().get(token).filter(|g| g.expires > now).map(|g| (g.root.clone(), g.folder.clone()))
    }

    #[cfg(test)]
    fn expire_all(&self) {
        for g in self.live.lock().values_mut() {
            g.expires = 0;
        }
    }
}

// ---------------------------------------------------------------- handlers

/// `/view`, `/view/`, `/view/{grant}` and `/view/{grant}/`: nothing to serve.
pub async fn view_root() -> Response {
    plain(StatusCode::NOT_FOUND, NOT_FOUND)
}

/// `/view/{grant}/{*path}`.
pub async fn view(State(state): State<AppState>, params: Result<UrlPath<(String, String)>, PathRejection>, headers: HeaderMap) -> Response {
    // A path that does not decode (bad percent-encoding) is answered like any other miss.
    let Ok(UrlPath((token, path))) = params else { return plain(StatusCode::NOT_FOUND, NOT_FOUND) };
    let Some((root, folder)) = state.workspace.grants.lookup(&token) else { return plain(StatusCode::NOT_FOUND, EXPIRED) };
    let rel = match check_path(&path, &folder) {
        Ok(rel) => rel,
        Err(Refusal::Private) => return plain(StatusCode::FORBIDDEN, PRIVATE),
        Err(Refusal::Outside) => return plain(StatusCode::NOT_FOUND, NOT_FOUND),
    };
    let abs = match util::paths::resolve_in_root(&root, &rel) {
        Ok(abs) => abs,
        Err(_) => return plain(StatusCode::FORBIDDEN, ESCAPES),
    };
    let (file, len) = match open(&abs).await {
        Ok(opened) => opened,
        Err(resp) => return resp,
    };
    if is_html(&abs) { send_html(file, len, &abs).await } else { send_file(file, len, &abs, &headers).await }
}

#[derive(Debug, PartialEq)]
enum Refusal {
    /// 403: a private name, `..`, or characters no card path has.
    Private,
    /// 404: not inside the grant's card folder or `_shared/`.
    Outside,
}

/// Normalise a requested path (relative to the grant's root) and check it stays in
/// the grant: the card folder or `_shared/`, and a file below it.
fn check_path(path: &str, folder: &str) -> Result<String, Refusal> {
    if path.contains(['\0', '\\']) {
        return Err(Refusal::Private);
    }
    let mut parts = vec![];
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => return Err(Refusal::Private),
            s if store::is_private_name(s) => return Err(Refusal::Private),
            s => parts.push(s),
        }
    }
    match parts.first() {
        Some(first) if parts.len() > 1 && (*first == folder || *first == store::SHARED_DIR) => Ok(parts.join("/")),
        _ => Err(Refusal::Outside),
    }
}

/// Open a regular file and take its length. Anything that is not one (a folder, a
/// FIFO an agent left behind) is not found.
async fn open(abs: &Path) -> Result<(tokio::fs::File, u64), Response> {
    let md = tokio::fs::metadata(abs).await.map_err(|e| io_failure(abs, e))?;
    if !md.is_file() {
        return Err(plain(StatusCode::NOT_FOUND, NOT_FOUND));
    }
    let file = tokio::fs::File::open(abs).await.map_err(|e| io_failure(abs, e))?;
    Ok((file, md.len()))
}

fn io_failure(abs: &Path, e: std::io::Error) -> Response {
    match e.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => plain(StatusCode::NOT_FOUND, NOT_FOUND),
        _ => {
            tracing::debug!("workspace view: cannot read {}: {e}", abs.display());
            plain(StatusCode::INTERNAL_SERVER_ERROR, UNREADABLE)
        }
    }
}

fn is_html(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

/// Any file but HTML: streamed, one byte range honoured.
async fn send_file(mut file: tokio::fs::File, len: u64, abs: &Path, headers: &HeaderMap) -> Response {
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).map_or(RangeSpec::Full, |h| parse_range(h, len));
    let (status, start, count) = match range {
        RangeSpec::Full => (StatusCode::OK, 0, len),
        RangeSpec::Partial(start, end) => (StatusCode::PARTIAL_CONTENT, start, end - start + 1),
        RangeSpec::Unsatisfiable => {
            let mut resp = Response::new(Body::empty());
            *resp.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            let h = resp.headers_mut();
            h.insert(header::CONTENT_RANGE, value(&format!("bytes */{len}")));
            h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
            return harden(resp);
        }
    };
    if start > 0 {
        if let Err(e) = file.seek(std::io::SeekFrom::Start(start)).await {
            return io_failure(abs, e);
        }
    }
    let mut resp = Response::new(Body::from_stream(ReaderStream::with_capacity(file.take(count), CHUNK)));
    *resp.status_mut() = status;
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, value(&content_type(abs)));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(count));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    if status == StatusCode::PARTIAL_CONTENT {
        h.insert(header::CONTENT_RANGE, value(&format!("bytes {start}-{}/{len}", start + count - 1)));
    }
    harden(resp)
}

/// An HTML file, always whole: its first bytes, the prelude at [`prelude_offset`], the
/// rest of those bytes, then the rest of the file, streamed. UTF-16 goes out untouched,
/// labelled without a charset so its BOM decides.
async fn send_html(mut file: tokio::fs::File, len: u64, abs: &Path) -> Response {
    let mut head = Vec::with_capacity(len.min(SNIFF as u64) as usize);
    if let Err(e) = (&mut file).take(SNIFF as u64).read_to_end(&mut head).await {
        return io_failure(abs, e);
    }
    let rest = len.saturating_sub(head.len() as u64);
    let head = Bytes::from(head);
    let (lead, content_type) = match prelude_offset(&head) {
        Some(at) => (vec![head.slice(..at), Bytes::from_static(PRELUDE.as_bytes()), head.slice(at..)], "text/html; charset=utf-8"),
        None => (vec![head], "text/html"),
    };
    let length = lead.iter().map(|b| b.len() as u64).sum::<u64>() + rest;
    let lead = futures::stream::iter(lead.into_iter().filter(|b| !b.is_empty()).map(Ok::<Bytes, std::io::Error>));
    let body = Body::from_stream(lead.chain(ReaderStream::with_capacity(file.take(rest), CHUNK)));
    let mut resp = Response::new(body);
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    harden(resp)
}

fn value(s: &str) -> HeaderValue {
    HeaderValue::from_str(s).unwrap_or_else(|_| HeaderValue::from_static("application/octet-stream"))
}

/// The headers every `/view` response carries. `Access-Control-Allow-Origin: *`
/// because the sandboxed page has an opaque origin: fetching a file of its own folder,
/// a module script or a font is a cross-origin request to it. The grant is the
/// capability; credentials are never honoured.
fn harden(mut resp: Response) -> Response {
    let h = resp.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    resp
}

fn plain(status: StatusCode, message: &'static str) -> Response {
    let mut resp = Response::new(Body::from(message));
    *resp.status_mut() = status;
    resp.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/plain; charset=utf-8"));
    harden(resp)
}

// ---------------------------------------------------------------- pure parts

#[derive(Debug, PartialEq)]
pub enum RangeSpec {
    /// Send the whole file (no range, or one we do not serve as a range).
    Full,
    /// First and last byte, inclusive.
    Partial(u64, u64),
    Unsatisfiable,
}

/// One `Range: bytes=…` value against a file of `len` bytes. Several ranges and
/// malformed ones get the whole file, which a server may always answer with.
pub fn parse_range(h: &str, len: u64) -> RangeSpec {
    let Some(spec) = h.trim().strip_prefix("bytes=") else { return RangeSpec::Full };
    if spec.contains(',') {
        return RangeSpec::Full;
    }
    let Some((first, last)) = spec.split_once('-') else { return RangeSpec::Full };
    let (first, last) = (first.trim(), last.trim());
    if first.is_empty() {
        // `-N`: the last N bytes.
        let Ok(n) = last.parse::<u64>() else { return RangeSpec::Full };
        if n == 0 || len == 0 {
            return RangeSpec::Unsatisfiable;
        }
        return RangeSpec::Partial(len - n.min(len), len - 1);
    }
    let Ok(start) = first.parse::<u64>() else { return RangeSpec::Full };
    if start >= len {
        return RangeSpec::Unsatisfiable;
    }
    if last.is_empty() {
        return RangeSpec::Partial(start, len - 1);
    }
    match last.parse::<u64>() {
        Ok(end) if end >= start => RangeSpec::Partial(start, end.min(len - 1)),
        _ => RangeSpec::Full,
    }
}

/// `Content-Type` by extension; text (and JSON) is declared UTF-8.
pub fn content_type(path: &Path) -> String {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    let mime = match ext.as_str() {
        "html" | "htm" => "text/html",
        "md" | "markdown" => "text/markdown",
        "js" | "mjs" => "text/javascript",
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        "wasm" => "application/wasm",
        "json" => "application/json",
        "jsonl" | "log" | "txt" => "text/plain",
        _ => mime_guess::from_path(path).first_raw().unwrap_or("application/octet-stream"),
    };
    if mime.starts_with("text/") || mime == "application/json" { format!("{mime}; charset=utf-8") } else { mime.to_string() }
}

/// Where the prelude goes in an HTML file's first bytes: right after the `<head>` tag,
/// else after the doctype, else after a UTF-8 BOM, else at the start. `None` for
/// UTF-16 (FF FE or FE FF first), which gets no prelude. Works on bytes, so the BOM,
/// the doctype and any charset declaration stay as they are.
pub fn prelude_offset(head: &[u8]) -> Option<usize> {
    if head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]) {
        return None;
    }
    if let Some(at) = after_head_tag(head) {
        return Some(at);
    }
    let bom = if head.starts_with(&[0xEF, 0xBB, 0xBF]) { 3 } else { 0 };
    let text = bom + head[bom..].iter().take_while(|b| b.is_ascii_whitespace()).count();
    let doctype = b"<!doctype";
    if head.len() >= text + doctype.len() && head[text..text + doctype.len()].eq_ignore_ascii_case(doctype) {
        if let Some(gt) = find_byte(head, text, b'>') {
            return Some(gt + 1);
        }
    }
    Some(bom)
}

/// Just past the first `<head>` (or `<head …>`) tag, ignoring case. `<header>` and
/// `<heading>` do not count. A head tag that does not close within `head` ends the
/// search.
fn after_head_tag(head: &[u8]) -> Option<usize> {
    let tag = b"<head";
    let mut from = 0;
    while let Some(at) = find_ci(head, from, tag) {
        let next = at + tag.len();
        match head.get(next) {
            Some(b'>') => return Some(next + 1),
            Some(b) if b.is_ascii_whitespace() || *b == b'/' => return find_byte(head, next, b'>').map(|gt| gt + 1),
            _ => from = at + 1,
        }
    }
    None
}

/// First position at or after `from` where `needle` starts, ASCII case ignored.
fn find_ci(hay: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if hay.len() < needle.len() {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&i| hay[i..i + needle.len()].eq_ignore_ascii_case(needle))
}

fn find_byte(hay: &[u8], from: usize, b: u8) -> Option<usize> {
    hay.get(from..)?.iter().position(|x| *x == b).map(|i| from + i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grants_are_reused_per_folder_and_end() {
        let grants = Grants::default();
        let (a, exp) = grants.mint(Path::new("/data/ws/home"), "2026-09-15_x");
        let left = exp - util::now_ms();
        assert!(left > GRANT_TTL_MS - 60_000 && left <= GRANT_TTL_MS);
        assert_eq!(grants.mint(Path::new("/data/ws/home"), "2026-09-15_x"), (a.clone(), exp));
        let (other_folder, _) = grants.mint(Path::new("/data/ws/home"), "2026-09-15_y");
        let (other_root, _) = grants.mint(Path::new("/data/ws/shop"), "2026-09-15_x");
        assert!(other_folder != a && other_root != a && other_folder != other_root);
        assert_eq!(grants.lookup(&a), Some((PathBuf::from("/data/ws/home"), "2026-09-15_x".to_string())));
        assert_eq!(grants.lookup("nope"), None);

        grants.expire_all();
        assert_eq!(grants.lookup(&a), None);
        let (fresh, _) = grants.mint(Path::new("/data/ws/home"), "2026-09-15_x");
        assert_ne!(fresh, a);
        assert_eq!(grants.live.lock().len(), 1, "expired grants are dropped");
    }

    #[test]
    fn grants_near_their_end_are_replaced_and_the_map_is_capped() {
        let grants = Grants::default();
        let root = Path::new("/r");
        let now = util::now_ms();
        let (a, _) = grants.mint_at(root, "f", now);
        // Just under an hour left: a new one.
        let (b, _) = grants.mint_at(root, "f", now + GRANT_TTL_MS - REUSE_LEFT_MS + 1);
        assert_ne!(a, b);
        {
            let mut live = grants.live.lock();
            live.clear();
            for i in 0..MAX_GRANTS {
                live.insert(format!("t{i}"), Grant { root: root.into(), folder: format!("f{i}"), expires: now + 1000 + i as i64 });
            }
        }
        grants.mint_at(root, "new", now);
        let live = grants.live.lock();
        assert_eq!(live.len(), MAX_GRANTS);
        assert!(!live.contains_key("t0") && live.contains_key("t1"), "the one expiring soonest made room");
    }

    #[test]
    fn paths_stay_inside_the_grant() {
        let f = "2026-09-15_x";
        let ok = |p: &str| check_path(p, f);
        assert_eq!(ok("2026-09-15_x/report.html"), Ok("2026-09-15_x/report.html".into()));
        assert_eq!(ok("2026-09-15_x//img/./a.png"), Ok("2026-09-15_x/img/a.png".into()));
        assert_eq!(ok("_shared/report.css"), Ok("_shared/report.css".into()));
        assert_eq!(ok("_shared/chart.umd.js"), Ok("_shared/chart.umd.js".into()));
        for outside in ["other-card/report.html", "workspace.json", "2026-09-15_x", "2026-09-15_x/", "", "_shared"] {
            assert_eq!(ok(outside), Err(Refusal::Outside), "{outside}");
        }
        for private in ["2026-09-15_x/../other/x", "2026-09-15_x/.env", "2026-09-15_x/keys/id_rsa", "2026-09-15_x/a\\b", "2026-09-15_x/a\0b", "../x"] {
            assert_eq!(ok(private), Err(Refusal::Private), "{private}");
        }
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-9", 100), RangeSpec::Partial(0, 9));
        assert_eq!(parse_range("bytes=90-", 100), RangeSpec::Partial(90, 99));
        assert_eq!(parse_range("bytes=-10", 100), RangeSpec::Partial(90, 99));
        assert_eq!(parse_range("bytes=-500", 100), RangeSpec::Partial(0, 99));
        assert_eq!(parse_range("bytes=50-500", 100), RangeSpec::Partial(50, 99));
        assert_eq!(parse_range("bytes=100-", 100), RangeSpec::Unsatisfiable);
        assert_eq!(parse_range("bytes=-0", 100), RangeSpec::Unsatisfiable);
        assert_eq!(parse_range("bytes=-5", 0), RangeSpec::Unsatisfiable);
        assert_eq!(parse_range("bytes=0-1,5-6", 100), RangeSpec::Full);
        assert_eq!(parse_range("items=0-1", 100), RangeSpec::Full);
        assert_eq!(parse_range("bytes=9-3", 100), RangeSpec::Full);
        assert_eq!(parse_range("bytes=x-3", 100), RangeSpec::Full);
        assert_eq!(parse_range("bytes=5", 100), RangeSpec::Full);
    }

    #[test]
    fn content_types() {
        let ct = |p: &str| content_type(Path::new(p));
        assert_eq!(ct("a.HTML"), "text/html; charset=utf-8");
        assert_eq!(ct("m.glb"), "model/gltf-binary");
        assert_eq!(ct("x.png"), "image/png");
        assert_eq!(ct("x.css"), "text/css; charset=utf-8");
        assert_eq!(ct("noext"), "application/octet-stream");
        assert_eq!(ct("data.json"), "application/json; charset=utf-8");
        assert_eq!(ct("run.log"), "text/plain; charset=utf-8");
        assert_eq!(ct("app.mjs"), "text/javascript; charset=utf-8");
        assert_eq!(ct("scene.gltf"), "model/gltf+json");
    }

    #[test]
    fn the_prelude_goes_after_head_doctype_or_bom() {
        let bom = |s: &str| [&[0xEF, 0xBB, 0xBF][..], s.as_bytes()].concat();
        assert_eq!(prelude_offset(b"<!DOCTYPE html><html><head><title>x"), Some(27));
        assert_eq!(prelude_offset(b"<html><HEAD lang=\"en\">x"), Some(22));
        assert_eq!(prelude_offset(b"<!doctype html><body><header>x</header>"), Some(15));
        assert_eq!(prelude_offset(&bom("<!doctype html><p>")), Some(18));
        assert_eq!(prelude_offset(&bom("<p>hi")), Some(3));
        assert_eq!(prelude_offset(b"  \n<!DOCTYPE html>\n<p>"), Some(18));
        assert_eq!(prelude_offset(b"<p>fragment"), Some(0));
        assert_eq!(prelude_offset(&[0xFF, 0xFE, b'<', 0, b'h', 0]), None);
        assert_eq!(prelude_offset(&[0xFE, 0xFF, 0, b'<']), None);
        assert_eq!(prelude_offset(b""), Some(0));
        // A head tag cut off by the sniff window: fall back to the doctype.
        assert_eq!(prelude_offset(b"<!doctype html><head lang=\"en"), Some(15));
        assert_eq!(prelude_offset(b"<heading>x</heading><head/>"), Some(27));
        assert_eq!(prelude_offset(b"<!doctype html"), Some(0));
    }

    #[test]
    fn the_sandbox_and_prelude_hold() {
        assert!(CSP.starts_with("sandbox allow-scripts allow-popups allow-downloads;"));
        for loose in ["allow-same-origin", "escape-sandbox", "allow-top-navigation"] {
            assert!(!CSP.contains(loose), "{loose}");
        }
        assert!(PRELUDE.starts_with("<meta name=\"color-scheme\" content=\"dark\">"));
        assert!(PRELUDE.contains("workbench:open-link") && PRELUDE.contains("postMessage"));
        assert!(!PRELUDE.contains("_blank"));
        assert!(PRELUDE.contains("<style data-workbench-chrome>") && PRELUDE.contains("<script data-workbench-chrome>"));
    }

    #[test]
    fn every_report_can_ask_the_framing_page_for_live_data() {
        // The messages web/src/features/workspace/bridge/ (parseRequest, useReportBridge) speaks.
        for part in ["window.workbench", "parent.postMessage({ type: 'workbench:query', id, kind: String(kind)", "d.type !== 'workbench:result'", "e.source !== parent"] {
            assert!(PRELUDE.contains(part), "{part}");
        }
        // The kinds it lists are the ones the page answers (KINDS and runQuery in bridge/kinds.ts).
        for kind in ["sessions", "git.repos", "ci.runs", "data.series", "data.view", "data.stats"] {
            assert!(PRELUDE.contains(&format!("'{kind}'")), "{kind}");
        }
        // A report outside Workbench gets a plain refusal; no network is involved either way.
        assert!(PRELUDE.contains("framed") && !PRELUDE.contains("fetch(") && !PRELUDE.contains("XMLHttpRequest"));
        assert_eq!(PRELUDE.matches("<script").count(), PRELUDE.matches("</script>").count());
    }
}
