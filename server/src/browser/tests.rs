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
    assert_eq!(names, ["browser_open", "browser_tabs", "browser_navigate", "browser_read", "browser_screenshot", "browser_act", "browser_fill", "browser_close"]);
    let act = mcp_tools().into_iter().find(|x| x.name == "browser_act").unwrap();
    assert!(act.mutating, "a click can change things with the user's accounts");
    let fill = mcp_tools().into_iter().find(|x| x.name == "browser_fill").unwrap();
    assert!(fill.mutating, "it signs in with the user's accounts");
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

// ---------------------------------------------------------------- filling from Chrome

// Chrome's files are read with SQLite, which only Unix builds link (Windows has no browser).
#[cfg(unix)]
mod fill {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use axum::response::Html;
    use axum::routing::{get, post};
    use serde_json::json;
    use zeroize::Zeroizing;

    use super::super::autofill::{self, Pick, Source};
    use super::super::tab::{Action, ReadOpts};
    use super::super::{OpenedBy, chrome};
    use super::bare_app;

    /// "v10": the fixed key Chrome on Linux uses without a keyring.
    fn v10(plain: &str) -> Vec<u8> {
        use aes::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
        let key = hex::decode("fd621fe5a2b402539dfa147ca9272778").unwrap();
        let mut buf = vec![0u8; plain.len() + 16];
        buf[..plain.len()].copy_from_slice(plain.as_bytes());
        let ct = cbc::Encryptor::<aes::Aes128>::new_from_slices(&key, &[b' '; 16]).unwrap().encrypt_padded::<Pkcs7>(&mut buf, plain.len()).unwrap();
        [b"v10".as_slice(), ct].concat()
    }

    /// A Chrome user data folder with one profile, its saved logins (realm, username, password,
    /// times used) and addresses (guid, Chrome field type, value).
    fn fake_chrome(dir: &Path, logins: &[(&str, &str, Vec<u8>, i64)], addresses: &[(&str, &[(i64, &str)])]) {
        std::fs::create_dir_all(dir.join("Default")).unwrap();
        std::fs::write(dir.join("Local State"), json!({ "profile": { "last_used": "Default", "info_cache": { "Default": { "name": "Work" } } } }).to_string()).unwrap();
        let c = rusqlite::Connection::open(dir.join("Default/Login Data")).unwrap();
        c.execute_batch(
            "CREATE TABLE logins (id INTEGER PRIMARY KEY, origin_url TEXT, signon_realm TEXT, username_value TEXT, \
             password_value BLOB, blacklisted_by_user INTEGER DEFAULT 0, scheme INTEGER DEFAULT 0, times_used INTEGER, date_created INTEGER)",
        )
        .unwrap();
        for (realm, user, pw, used) in logins {
            c.execute(
                "INSERT INTO logins (origin_url, signon_realm, username_value, password_value, times_used, date_created) VALUES (?1, ?1, ?2, ?3, ?4, 1)",
                rusqlite::params![realm, user, pw, used],
            )
            .unwrap();
        }
        // Never saved, an app's, and an HTTP auth login: none is offered.
        c.execute_batch(
            "INSERT INTO logins (signon_realm, username_value, password_value, blacklisted_by_user) VALUES ('https://never.example/', '', x'', 1);
             INSERT INTO logins (signon_realm, username_value, password_value) VALUES ('android://hash@com.example.app/', 'app', x'');
             INSERT INTO logins (signon_realm, username_value, password_value, scheme) VALUES ('https://basic.example/Realm', 'b', x'', 1);",
        )
        .unwrap();
        let w = rusqlite::Connection::open(dir.join("Default/Web Data")).unwrap();
        w.execute_batch(
            "CREATE TABLE addresses (guid TEXT PRIMARY KEY, use_count INTEGER, use_date INTEGER);
             CREATE TABLE address_type_tokens (guid TEXT, type INTEGER, value TEXT);",
        )
        .unwrap();
        for (i, (guid, fields)) in addresses.iter().enumerate() {
            w.execute("INSERT INTO addresses VALUES (?1, ?2, 0)", rusqlite::params![guid, 10 - i as i64]).unwrap();
            for (ty, v) in *fields {
                w.execute("INSERT INTO address_type_tokens VALUES (?1, ?2, ?3)", rusqlite::params![guid, ty, v]).unwrap();
            }
        }
    }

    const ALICE: &[(i64, &str)] = &[(3, "Alice"), (5, "Example"), (9, "alice@example.com"), (14, "+49 30 1234567"), (77, "Hauptstraße 1\nHinterhaus"), (33, "Berlin"), (35, "10115"), (36, "DE"), (34, "")];

    #[test]
    fn chrome_passwords_are_decrypted_as_chrome_keeps_them() {
        // Made with openssl: AES-128-CBC, IV of spaces, key PBKDF2-HMAC-SHA1(secret, "saltysalt", 1).
        let made = [b"v10".as_slice(), &hex::decode("3fa8d9cd886735fe1c2d6c3b0ec39de7").unwrap()].concat();
        assert_eq!(autofill::decrypt(&made, || panic!("v10 needs no keyring")).unwrap().as_str(), "hunter2 ü");
        let v11 = [b"v11".as_slice(), &hex::decode("cfb0be1f1adf0eefab0798cbcdc95950").unwrap()].concat();
        let secret = || Ok(Zeroizing::new(b"test-keyring-secret".to_vec()));
        assert_eq!(autofill::decrypt(&v11, secret).unwrap().as_str(), "p@ss w0rd!");
        let e = autofill::decrypt(&v11, || Ok(Zeroizing::new(b"another secret".to_vec()))).unwrap_err();
        assert!(e.contains("does not open") || e.contains("text"), "{e}");
        let e = autofill::decrypt(&v11, || Err("the desktop keyring is locked: unlock it".into())).unwrap_err();
        assert!(e.contains("locked"), "{e}");
        assert!(autofill::decrypt(b"v20abcdefghijklmnop", || panic!()).unwrap_err().contains("cannot read"));
        assert_eq!(autofill::decrypt(b"", || panic!()).unwrap().as_str(), "");
        assert_eq!(autofill::decrypt(&v10("ok"), || panic!()).unwrap().as_str(), "ok");
    }

    #[test]
    fn logins_belong_to_their_own_site_only() {
        use autofill::{matches, origin_of, site_label};
        assert!(matches("https://github.com/", "https://github.com/login"));
        assert!(matches("https://github.com/", "https://www.github.com/session"));
        assert!(matches("http://example.com/", "https://example.com/"), "an http login on the https site");
        assert!(!matches("https://example.com/", "http://example.com/"), "never onto plain http");
        assert!(!matches("https://github.com/", "https://gist.github.com/"));
        assert!(!matches("https://github.com/", "https://github.com.evil.example/"));
        assert!(!matches("https://localhost:8080/", "https://localhost:8081/"));
        assert!(matches("http://127.0.0.1:8761/", "http://127.0.0.1:8761/x"));
        assert!(!matches("android://hash@com.example/", "https://example.com/"));
        assert!(!matches("https://example.com/", "about:blank"));
        assert_eq!(site_label("https://github.com/"), "github.com");
        assert_eq!(site_label("http://localhost:8080/x"), "localhost:8080");
        assert_eq!(origin_of("https://github.com/login?x=1").as_deref(), Some("https://github.com"));
        assert_eq!(origin_of("about:blank"), None);
    }

    #[test]
    fn addresses_get_the_fields_chrome_derives() {
        let mut f = std::collections::BTreeMap::from([("givenName", "Ann".to_string()), ("familyName", "Lee".to_string()), ("street", "1 Main St\nFlat 2\nRear".to_string())]);
        autofill::complete(&mut f);
        assert_eq!(f["name"], "Ann Lee");
        assert_eq!(f["line1"], "1 Main St");
        assert_eq!(f["line2"], "Flat 2, Rear");
        let mut g = std::collections::BTreeMap::from([("line1", "2 High St".to_string()), ("line2", "Unit 4".to_string())]);
        autofill::complete(&mut g);
        assert_eq!(g["street"], "2 High St\nUnit 4");
    }

    #[test]
    fn a_profile_s_logins_and_addresses_are_read_and_passwords_only_one_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        fake_chrome(
            dir.path(),
            &[("https://github.com/", "alice", v10("gh pass"), 3), ("https://github.com/", "bob", v10("bob pass"), 9), ("https://example.com/", "", v10("x"), 1)],
            &[("g1", ALICE), ("g2", &[(7, "Bob Builder"), (9, "bob@example.com")])],
        );
        let (profiles, last) = chrome::profiles(dir.path());
        assert_eq!((profiles.len(), last.as_deref()), (1, Some("Default")));
        let src = Source { dir: dir.path().join("Default"), profile_name: "Work".into(), app: "chrome", store: None };
        let logins = autofill::logins(&src).unwrap();
        let names: Vec<(&str, &str)> = logins.iter().map(|l| (l.site.as_str(), l.username.as_str())).collect();
        assert_eq!(names, [("github.com", "bob"), ("github.com", "alice"), ("example.com", "")], "most used first; never-saved, apps and HTTP auth left out");
        let wire = serde_json::to_string(&logins).unwrap();
        assert!(!wire.contains("pass") && !wire.contains("v10"), "no password goes out with the list: {wire}");
        let alice = logins.iter().find(|l| l.username == "alice").unwrap();
        let (login, pw) = autofill::login_with_password(&src, &alice.id).unwrap();
        assert_eq!((login.username.as_str(), pw.as_str()), ("alice", "gh pass"));
        assert!(autofill::login_with_password(&src, "p999").unwrap_err().contains("no longer"));
        assert!(autofill::login_with_password(&src, "x1").is_err());
        let addresses = autofill::addresses(&src).unwrap();
        let labels: Vec<&str> = addresses.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["Alice Example, Hauptstraße 1, Berlin", "Bob Builder, bob@example.com"]);
        assert_eq!(addresses[0].fields["line2"], "Hinterhaus");
        assert!(!addresses[0].fields.contains_key("region"), "empty values are left out");
        let wire = serde_json::to_string(&addresses).unwrap();
        assert!(!wire.contains("10115"), "only labels go out with the list: {wire}");
    }

    const LOGIN_PAGE: &str = r#"<!doctype html><html><head><title>Sign in</title></head><body>
<form method="post" action="/login">
  <label>Login <input id="login" name="login" autocomplete="username"></label>
  <label>Password <input id="pw" name="password" type="password"></label>
  <button type="button" onclick="document.getElementById('pw').type = 'text'">Show</button>
  <button id="go">Sign in</button>
</form></body></html>"#;

    const ADDRESS_PAGE: &str = r#"<!doctype html><html><head><title>Shipping</title></head><body><form>
  <label>First name <input autocomplete="shipping given-name"></label>
  <label>Last name <input name="last_name"></label>
  <label>Email <input type="email" name="mail"></label>
  <label>Phone <input name="phone"></label>
  <label>Street <input autocomplete="address-line1"></label>
  <label>More <input autocomplete="address-line2"></label>
  <label>City <input name="city"></label>
  <label>Postcode <input name="zip"></label>
  <label>Country <select name="country"><option value="">-</option><option value="US">United States</option><option value="DE">Germany</option></select></label>
  <label>Card <input autocomplete="cc-number"></label>
</form></body></html>"#;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn saved_logins_and_addresses_are_filled_into_pages_never_into_agents() {
        if !cfg!(target_os = "linux") || chrome::installed().is_empty() {
            eprintln!("no Chrome here: skipped");
            return;
        }
        let posted: Arc<parking_lot::Mutex<Option<String>>> = Arc::default();
        let got = posted.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let site = axum::Router::new()
            .route("/", get(|| async { Html(LOGIN_PAGE) }))
            .route("/address", get(|| async { Html(ADDRESS_PAGE) }))
            .route(
                "/login",
                post(move |body: String| async move {
                    *got.lock() = Some(body);
                    Html("<!doctype html><title>Signed in</title><p>Welcome")
                }),
            );
        tokio::spawn(async move { axum::serve(listener, site).await.unwrap() });
        let base = format!("http://127.0.0.1:{port}/");
        let data = tempfile::tempdir().unwrap();
        fake_chrome(
            data.path(),
            &[(base.as_str(), "alice", v10("s3cret pass"), 5), ("https://github.com/", "gh-user", v10("other"), 50)],
            &[("g1", ALICE)],
        );
        *autofill::TEST_USER_DATA.lock() = Some(data.path().to_path_buf());

        let t = bare_app().await;
        let s = &t.state;
        let ctx = crate::mcp::McpCtx { terminal_id: Some("t1".into()), project_id: None };
        let tab = match s.browser.open(s, &base, None, OpenedBy::User).await {
            Ok(tab) => tab,
            Err(e) if e.message.contains("did not start") => {
                eprintln!("Chrome did not start here: {e}; skipped");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        tab.settle(Duration::from_secs(15)).await;

        // Off until the user turns it on.
        let e = autofill::agent_fill(s, &ctx, &tab, "login", None, None).await.unwrap_err();
        assert_eq!(e.code, "not_configured", "{e}");
        s.config.write().browser.autofill = Some(true);

        // An agent asks; the user is offered the login of this site only, and allows it.
        let (s2, c2, t2) = (s.clone(), ctx.clone(), tab.clone());
        let agent = tokio::spawn(async move { autofill::agent_fill(&s2, &c2, &t2, "login", None, None).await });
        let mut ask = None;
        for _ in 0..50 {
            ask = tab.info().ask;
            if ask.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let ask = ask.expect("the request is shown on the page");
        let offered: Vec<&str> = ask.choices.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(offered, ["alice"], "only the login saved for this site");
        let e = autofill::agent_fill(s, &ctx, &tab, "login", None, None).await.unwrap_err();
        assert!(e.message.contains("waiting"), "one request at a time: {e}");
        let said = autofill::answer(s, &tab, &ask.id, Some(Pick::Login(ask.choices[0].id.clone())), false).await.unwrap().unwrap();
        assert!(said.contains("alice"), "{said}");
        let back = agent.await.unwrap().unwrap();
        assert!(back.contains("Filled the saved login (alice)") && !back.contains("s3cret"), "{back}");
        assert!(tab.info().ask.is_none());
        assert!(autofill::answer(s, &tab, &ask.id, None, true).await.is_err(), "answered once");

        // The agent sees the username, never the password: not when the page shows it as text,
        // not as the selection, not as the page's text.
        let read = |tab: Arc<super::super::tab::Tab>| async move { tab.read(&ReadOpts { max: 12000, ..Default::default() }).await.unwrap()["text"].as_str().unwrap().to_string() };
        let text = read(tab.clone()).await;
        assert!(text.contains("= \"alice\"") && text.contains("\"••••\"") && !text.contains("s3cret"), "{text}");
        let show = text.split('[').find(|p| p.contains("button \"Show\"")).unwrap().split_whitespace().next().unwrap().to_string();
        tab.act(&Action { action: "click".into(), r#ref: Some(show), ..Default::default() }).await.unwrap();
        let text = read(tab.clone()).await;
        assert!(text.contains("\"••••\"") && !text.contains("s3cret"), "shown as text, still masked: {text}");
        let pw = text.split('[').find(|p| p.contains("textbox \"Password\"")).unwrap().split_whitespace().next().unwrap().to_string();
        tab.act(&Action { action: "click".into(), r#ref: Some(pw), ..Default::default() }).await.unwrap();
        tab.press("Control+A").await.unwrap();
        assert_eq!(tab.selection().await.unwrap(), "", "a filled password is not copied");
        assert!(!tab.read(&ReadOpts { plain: true, max: 12000, ..Default::default() }).await.unwrap().to_string().contains("s3cret"));

        // The site gets it.
        let text = read(tab.clone()).await;
        let go = text.split('[').find(|p| p.contains("button \"Sign in\"")).unwrap().split_whitespace().next().unwrap().to_string();
        tab.act(&Action { action: "click".into(), r#ref: Some(go), ..Default::default() }).await.unwrap();
        for _ in 0..50 {
            if posted.lock().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(posted.lock().as_deref(), Some("login=alice&password=s3cret+pass"));

        // A refusal is the agent's answer; `never` and `always` need no question.
        tab.go(&base).await.unwrap();
        tab.settle(Duration::from_secs(10)).await;
        let (s2, c2, t2) = (s.clone(), ctx.clone(), tab.clone());
        let agent = tokio::spawn(async move { autofill::agent_fill(&s2, &c2, &t2, "login", None, None).await });
        let mut ask = None;
        for _ in 0..50 {
            ask = tab.info().ask;
            if ask.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        autofill::answer(s, &tab, &ask.unwrap().id, None, true).await.unwrap();
        assert_eq!(agent.await.unwrap().unwrap_err().code, "forbidden");
        assert!(!read(tab.clone()).await.contains("= \"alice\""), "nothing was filled");
        s.config.write().browser.agent_autofill = Some(super::super::AgentFill::Never);
        assert_eq!(autofill::agent_fill(s, &ctx, &tab, "login", None, None).await.unwrap_err().code, "forbidden");
        s.config.write().browser.agent_autofill = Some(super::super::AgentFill::Always);
        let e = autofill::agent_fill(s, &ctx, &tab, "login", Some("gh-user"), None).await.unwrap_err();
        assert_eq!(e.code, "not_found", "a login of another site is not filled: {e}");
        autofill::agent_fill(s, &ctx, &tab, "login", Some("ALICE"), None).await.unwrap();
        assert!(read(tab.clone()).await.contains("= \"alice\""));

        // Only where it was chosen for: a page that moved on gets nothing.
        let r = tab.fill_login("https://github.com", "x", "y").await.unwrap();
        assert_eq!(r["error"], "origin");

        // The user fills an address: empty fields of the form, a country by its code, no card.
        tab.go(&format!("{base}address")).await.unwrap();
        tab.settle(Duration::from_secs(10)).await;
        let origin = autofill::origin_of(&base).unwrap();
        let said = autofill::fill(s, &tab, &origin, &Pick::Address("g1".into())).await.unwrap();
        assert!(said.contains("Alice Example") && said.contains("first name, last name, email, phone"), "{said}");
        let text = read(tab.clone()).await;
        for want in ["= \"Alice\"", "= \"Example\"", "= \"alice@example.com\"", "= \"+49 30 1234567\"", "= \"Hauptstraße 1\"", "= \"Hinterhaus\"", "= \"Berlin\"", "= \"10115\"", "= \"Germany\""] {
            assert!(text.contains(want), "{want} in {text}");
        }
        assert!(!text.contains("textbox \"Card\" ="), "{text}");
        // And a login on a page without login fields fills nothing.
        let e = autofill::fill(s, &tab, &origin, &Pick::Login(autofill::logins(&autofill::source(&s.config.read().browser).unwrap()).unwrap().iter().find(|l| l.username == "alice").unwrap().id.clone())).await;
        assert!(e.is_ok() || e.as_ref().unwrap_err().code == "not_found", "{e:?}");

        *autofill::TEST_USER_DATA.lock() = None;
        s.browser.stop(s, "stopped").await;
    }
}
