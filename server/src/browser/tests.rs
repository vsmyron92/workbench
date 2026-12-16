use std::time::Duration;

use axum::response::Html;
use axum::routing::get;
use serde_json::json;

use super::tab::{Action, ReadOpts, View};
use super::*;
use crate::app::{self, AppState};
use crate::config::{GlobalConfig, Paths};

/// An app without the platform's start-up (`platform::testutil::app` also watches config.toml):
/// inotify instances are few on a busy desktop, and these tests need none.
struct Bare {
    state: AppState,
    _router: axum::Router,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

async fn bare_app() -> Bare {
    let mut cfg = GlobalConfig::default();
    cfg.projects.roots.clear();
    cfg.notify.desktop = false;
    let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let paths = Paths { config_dir: dirs.0.path().to_path_buf(), data_dir: dirs.1.path().to_path_buf() };
    cfg.save(&paths).unwrap();
    let state = AppState::new(paths, cfg, "127.0.0.1:7999".parse().unwrap()).await.unwrap();
    let router = app::build_router(state.clone());
    Bare { state, _router: router, _dirs: dirs }
}

#[test]
fn typed_urls_are_normalized() {
    assert_eq!(normalize_url("example.com/x"), "https://example.com/x");
    assert_eq!(normalize_url(" localhost:5173 "), "http://localhost:5173");
    assert_eq!(normalize_url("127.0.0.1:8080/a"), "http://127.0.0.1:8080/a");
    assert_eq!(normalize_url("https://a.b/"), "https://a.b/");
    assert_eq!(normalize_url("about:blank"), "about:blank");
    assert_eq!(normalize_url("javascript:alert(1)"), "javascript:alert(1)");
    assert_eq!(normalize_url("file:///etc/passwd"), "file:///etc/passwd");
}

#[test]
fn workbench_own_addresses_are_recognised_and_blocked() {
    let u = |s: &str| reqwest::Url::parse(s).unwrap();
    for own in ["http://127.0.0.1:7777/", "http://localhost:7777/api/health", "https://192.168.1.4:7777/x", "http://[::1]:7777"] {
        assert!(is_own(7777, None, &u(own)), "{own}");
    }
    assert!(is_own(7777, Some("wb.example.com"), &u("https://wb.example.com/")));
    assert!(is_own(7777, Some("wb.example.com"), &u("https://WB.example.com:8443/")));
    for other in ["http://127.0.0.1:5173/", "https://example.com/", "https://wb.example.com.evil.net/"] {
        assert!(!is_own(7777, Some("wb.example.com"), &u(other)), "{other}");
    }
    assert_eq!(blocked_patterns(7777, None), vec!["*://*:7777/*"]);
    let p = blocked_patterns(443, Some("wb.example.com"));
    assert!(p.contains(&"*://*:443/*".to_string()) && p.contains(&"*://127.0.0.1/*".to_string()) && p.contains(&"*://wb.example.com/*".to_string()));
}

#[test]
fn pages_that_refuse_frames_are_told_apart() {
    use axum::http::{HeaderMap, HeaderValue};
    let h = |pairs: &[(&'static str, &'static str)]| {
        let mut m = HeaderMap::new();
        for (k, v) in pairs {
            m.append(*k, HeaderValue::from_static(v));
        }
        m
    };
    assert!(framing_refused(&h(&[("x-frame-options", "DENY")])));
    assert!(framing_refused(&h(&[("x-frame-options", "sameorigin")])));
    assert!(framing_refused(&h(&[("content-security-policy", "default-src 'self'; frame-ancestors 'none'")])));
    assert!(framing_refused(&h(&[("content-security-policy", "frame-ancestors 'self' https://a.example")])));
    assert!(!framing_refused(&h(&[("content-security-policy", "frame-ancestors *")])));
    assert!(!framing_refused(&h(&[("content-security-policy", "default-src 'self'")])));
    assert!(!framing_refused(&h(&[])));
}

#[test]
fn views_are_kept_within_reason() {
    let v = View { width: 10, height: 99999, dpr: f64::NAN, mobile: true }.clamped();
    assert_eq!((v.width, v.height, v.dpr, v.mobile), (200, 2400, 1.0, true));
    let v = View { width: 1200, height: 700, dpr: 2.0, mobile: false }.clamped();
    assert_eq!((v.width, v.height, v.dpr), (1200, 700, 2.0));
}

#[test]
fn a_program_that_is_not_there_is_named() {
    let cfg = BrowserConfig { program: Some("/nowhere/chrome".into()), ..Default::default() };
    let e = plan(&cfg).unwrap_err();
    assert_eq!(e.code, "not_configured");
    assert!(e.message.contains("/nowhere/chrome"), "{}", e.message);
}

#[test]
fn the_config_section_round_trips() {
    let cfg: crate::config::GlobalConfig = toml::from_str("[browser]\nsignins = \"chrome\"\nchrome_profile = \"Profile 1\"\n").unwrap();
    assert_eq!(cfg.browser.signins, Some(Signins::Chrome));
    assert_eq!(cfg.browser.chrome_profile.as_deref(), Some("Profile 1"));
    let plain = toml::to_string(&crate::config::GlobalConfig::default()).unwrap();
    assert!(!plain.contains("browser"), "{plain}");
    assert!(toml::from_str::<crate::config::GlobalConfig>("[browser]\nsignins = \"everyone\"\n").is_err());
}

#[tokio::test]
async fn urls_routes_and_tools_keep_to_their_rules() {
    let t = bare_app().await;
    let s = &t.state;

    // Only web pages that are not Workbench open.
    assert_eq!(check_url(s, "example.com").unwrap(), "https://example.com/");
    assert_eq!(check_url(s, "about:blank").unwrap(), "about:blank");
    for (bad, code) in [
        ("javascript:alert(1)", "bad_request"),
        ("file:///etc/passwd", "bad_request"),
        ("data:text/html,<b>x</b>", "bad_request"),
        ("chrome://settings", "bad_request"),
        ("https://user:pw@example.com/", "bad_request"),
        ("http://127.0.0.1:7999/", "forbidden"),
        ("localhost:7999/api/health", "forbidden"),
    ] {
        assert_eq!(check_url(s, bad).unwrap_err().code, code, "{bad}");
    }

    // The routes refuse agents and answer devices.
    let ctx = crate::mcp::McpCtx { terminal_id: Some("t1".into()), project_id: Some("p".into()) };
    let e = crate::mcp::call_api(s, axum::http::Method::GET, "/api/browser/tabs", None, &ctx).await.unwrap_err();
    assert_eq!(e.status.as_u16(), 403);
    let e = crate::mcp::call_api(s, axum::http::Method::POST, "/api/browser/tabs", Some(json!({"url": "https://example.com"})), &ctx).await.unwrap_err();
    assert_eq!(e.status.as_u16(), 403);
    assert!(s.browser.list().is_empty());
    let status = s.browser.status(s);
    assert_eq!(status["enabled"], true);
    assert!(status["running"].is_null());

    // A session gets no page of another project.
    let tool = mcp_tools().into_iter().find(|x| x.name == "browser_read").unwrap();
    let e = (tool.handler)(s.clone(), ctx, json!({ "tab": "bnope" })).await.unwrap_err();
    assert_eq!(e.code, "not_found");
    let names: Vec<String> = mcp_tools().into_iter().map(|t| t.name).collect();
    assert_eq!(names, ["browser_open", "browser_tabs", "browser_navigate", "browser_read", "browser_screenshot", "browser_act", "browser_close"]);
    let act = mcp_tools().into_iter().find(|x| x.name == "browser_act").unwrap();
    assert!(act.mutating, "a click can change things with the user's accounts");
}

// ---------------------------------------------------------------- with a real Chrome

const PAGE: &str = r#"<!doctype html><html><head><title>Test page</title></head><body>
<h1>Hello browser</h1>
<p>Some <b>text</b> here.</p>
<label>Query <input id="q" name="q"></label>
<button id="go" onclick="document.title='clicked ' + document.getElementById('q').value; document.getElementById('out').textContent='Result: ' + document.getElementById('q').value">Go</button>
<div id="out"></div>
<select id="color"><option value="r">Red</option><option value="g">Green</option></select>
<button onclick="alert('hi there')">Alert</button>
<a href="/other">Other page</a>
<a href="/other" target="_blank">Popup</a>
<div style="display:none">hidden words</div>
</body></html>"#;

/// Drives a real headless Chrome through the whole slice: open, read, type, click, select, a
/// dialog, a screenshot, a popup that becomes a tab, Workbench's own address refused, close and
/// stop. Skipped where no Chrome is installed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_real_chrome_is_driven_end_to_end() {
    if !cfg!(target_os = "linux") || chrome::installed().is_empty() {
        eprintln!("no Chrome here: skipped");
        return;
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let site = axum::Router::new()
        .route("/", get(|| async { Html(PAGE) }))
        .route("/other", get(|| async { Html("<!doctype html><title>Other</title><p>The other page</p>") }));
    tokio::spawn(async move { axum::serve(listener, site).await.unwrap() });

    let t = bare_app().await;
    let s = &t.state;
    let tab = match s.browser.open(s, &format!("http://127.0.0.1:{port}/"), None, OpenedBy::User).await {
        Ok(tab) => tab,
        Err(e) if e.message.contains("did not start") => {
            eprintln!("Chrome did not start here: {e}; skipped");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    tab.settle(Duration::from_secs(15)).await;
    let wait_for = async |f: &dyn Fn() -> bool| {
        for _ in 0..100 {
            if f() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    };
    assert!(wait_for(&|| tab.info().title == "Test page").await, "{:?}", tab.info());

    let snap = tab.read(&ReadOpts { max: 12000, ..Default::default() }).await.unwrap();
    let text = snap["text"].as_str().unwrap();
    assert!(text.contains("# Hello browser"), "{text}");
    assert!(text.contains("Some text here."), "{text}");
    assert!(!text.contains("hidden words"), "{text}");
    let r = |needle: &str| -> String {
        let line = text.split('[').find(|p| p.contains(needle)).unwrap_or_else(|| panic!("{needle} in {text}"));
        line.split_whitespace().next().unwrap().to_string()
    };
    let (q, go, color, alert, popup) = (r("textbox \"Query\""), r("button \"Go\""), r("select"), r("button \"Alert\""), r("link \"Popup\""));
    assert!(text.contains("link \"Other page\" → /other"), "{text}");

    let act = |action: &str, rf: &str| Action { action: action.into(), r#ref: Some(rf.into()), ..Default::default() };
    tab.act(&Action { text: Some("hello".into()), ..act("type", &q) }).await.unwrap();
    let done = tab.act(&act("click", &go)).await.unwrap();
    assert!(done.starts_with(&format!("Clicked {go}")), "{done}");
    assert!(wait_for(&|| tab.info().title == "clicked hello").await, "{:?}", tab.info());
    let snap = tab.read(&ReadOpts { plain: true, max: 12000, ..Default::default() }).await.unwrap();
    assert!(snap["text"].as_str().unwrap().contains("Result: hello"), "{snap}");

    // Element numbers belong to their reading: refresh them, then choose an option.
    let snap = tab.read(&ReadOpts { max: 12000, ..Default::default() }).await.unwrap();
    assert!(snap["text"].as_str().unwrap().contains(&format!("[{q} textbox \"Query\" = \"hello\"]")), "{snap}");
    let chosen = tab.act(&Action { value: Some("green".into()), ..act("select", &color) }).await.unwrap();
    assert!(chosen.contains("Green"), "{chosen}");

    tab.act(&act("click", &alert)).await.unwrap();
    assert!(wait_for(&|| tab.info().dialog.is_some()).await);
    assert_eq!(tab.info().dialog.unwrap().message, "hi there");
    assert!(tab.act(&act("click", &go)).await.unwrap_err().contains("dialog"));
    tab.act(&Action { action: "dialog".into(), accept: Some(true), ..Default::default() }).await.unwrap();
    assert!(wait_for(&|| tab.info().dialog.is_none()).await);

    let png = tab.screenshot(false).await.unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let (w, h) = (u32::from_be_bytes(png[16..20].try_into().unwrap()), u32::from_be_bytes(png[20..24].try_into().unwrap()));
    assert_eq!((w, h), (1280, 800), "one pixel per CSS pixel");

    // A popup becomes a tab of its own, opened by the page.
    tab.act(&act("click", &popup)).await.unwrap();
    assert!(wait_for(&|| s.browser.tabs().len() == 2).await, "{:?}", s.browser.list());
    let child = s.browser.tabs().into_iter().find(|x| x.id != tab.id).unwrap();
    assert_eq!(child.opened_by, OpenedBy::Page { opener: Some(tab.id.clone()) });
    assert!(wait_for(&|| child.info().title == "Other").await, "{:?}", child.info());

    // Back and forward through the history.
    tab.go(&format!("http://127.0.0.1:{port}/other")).await.unwrap();
    assert!(wait_for(&|| tab.info().can_go_back && !tab.info().loading).await);
    tab.nav("back").await.unwrap();
    // The back/forward cache may give the page back as it was left ("clicked hello").
    assert!(wait_for(&|| tab.info().url == format!("http://127.0.0.1:{port}/")).await, "{:?}", tab.info());
    assert!(wait_for(&|| tab.info().can_go_forward).await, "{:?}", tab.info());

    // Workbench's own address: refused before loading, and blocked inside the browser.
    assert_eq!(super::routes::nav(s, &tab, Some("http://127.0.0.1:7999/"), None).await.unwrap_err().code, "forbidden");
    let e = tab.go("http://127.0.0.1:7999/api/health").await.unwrap_err();
    assert!(e.contains("BLOCKED_BY_CLIENT"), "{e}");
    assert_eq!(tab.info().error.as_deref(), Some(e.as_str()));

    // The stale element numbers of a page that moved on are refused, not guessed at.
    tab.go(&format!("http://127.0.0.1:{port}/other")).await.unwrap();
    tab.settle(Duration::from_secs(10)).await;
    let e = tab.act(&act("click", &go)).await.unwrap_err();
    assert!(e == super::tab::STALE || e.contains("read it again"), "{e}");

    s.browser.close(s, &child.id, "closed").await.unwrap();
    assert_eq!(s.browser.tabs().len(), 1);
    s.browser.stop(s, "stopped").await;
    assert!(s.browser.running().is_none() && s.browser.tabs().is_empty());
    assert!(tab.closed.load(std::sync::atomic::Ordering::Relaxed));
}
