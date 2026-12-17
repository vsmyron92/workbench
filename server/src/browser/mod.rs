//! Browser slice (OWNER: browser slice).
//!
//! Web pages as tabs of Workbench: a headless Chrome on this computer shows them, the panels draw
//! its picture and send it the user's mouse, keys and touches, and agents open, read and drive the
//! same pages (MCP `browser_*`). Any site works, including those that refuse to be framed (the
//! `app` panel's iframe), and a phone sees pages the same way, because the browser runs here.
//!
//! **The browser.** Started on the first page and stopped after a few minutes without one
//! (`IDLE_BROWSER`); a page nobody looked at or used for `IDLE_PAGE` is closed. Chrome is driven
//! over a pipe (`--remote-debugging-pipe`), never a debugging port, so no other program can drive
//! it. Its user data folder is Workbench's own: `data_dir/browser/profile` (`signins = "own"`,
//! kept), or `data_dir/browser/chrome-copy` (`signins = "chrome"`: the sign-ins of the user's
//! Chrome profile, copied at each start and deleted at the stop; see `chrome`).
//!
//! **Workbench itself is out of reach.** The browser holds the user's sign-ins, maybe Workbench's
//! own device cookie and key among them: their data is cleared at start (`Storage.clearDataForOrigin`
//! for every address Workbench answers on), every page refuses requests to Workbench's port and
//! public host (`Fetch`), and a navigation there is refused. A page in this browser therefore never
//! acts as a signed-in device: an agent cannot use it to answer its own permission requests.
//!
//! Modules: `cdp` (the protocol over the pipe), `chrome` (finding the browser and profiles,
//! copying sign-ins, starting it), `tab` (one page), `keys`, `routes` (REST and the panel's
//! socket), `tools` (MCP).
//!
//! Routes: `/api/browser/**`. Events: `browser.tabs`, `browser.closed`.

// Not on Windows (`Feature::Browser`): Chrome is started with pipes on fds 3 and 4 there is no
// equivalent of, so the launch and what only it uses compile but are not reached.
#![cfg_attr(not(unix), allow(dead_code))]

pub mod autofill;
pub mod cdp;
pub mod chrome;
mod keys;
mod routes;
mod tab;
#[cfg(test)]
mod tests;
mod tools;

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::app::AppState;
use crate::error::{ApiError, ApiResult};
use crate::mcp::McpTool;
use crate::util::os::support::{self, Feature};

pub use routes::router;
pub use tab::{OpenedBy, Tab, TabInfo};

/// Pages open at once.
pub const MAX_TABS: usize = 20;
/// A page nobody watched and no agent used for this long is closed.
const IDLE_PAGE: Duration = Duration::from_secs(30 * 60);
/// The browser stops after this long without pages.
const IDLE_BROWSER: Duration = Duration::from_secs(5 * 60);
/// How long Chrome may take to answer after it started.
const START_TIMEOUT: Duration = Duration::from_secs(25);

// ---------------------------------------------------------------- config

/// `[browser]` in config.toml. Repository config never reaches it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BrowserConfig {
    /// `false`: no browser; pages open in the user's own browser. Default `true`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Whose sign-ins the browser has. Default `own`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signins: Option<Signins>,
    /// The Chrome profile folder `chrome` copies (`Default`, `Profile 1`). Default: the one the
    /// user's Chrome used last.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chrome_profile: Option<String>,
    /// The browser program. Default: the Chrome whose profile is copied, else the first Chromium
    /// browser found (Chrome, Chromium, Brave, Edge).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// Chrome's `--password-store` on Linux (`gnome-libsecret`, `kwallet5`, `basic`…), for copied
    /// sign-ins that Chrome's own choice cannot decrypt. Default: Chrome's choice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub password_store: Option<String>,
    /// `true`: pages can be filled with the saved logins and addresses of the user's Chrome
    /// profile (`chrome_profile`), read from it each time a page is filled. Default `false`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autofill: Option<bool>,
    /// Whether agents may fill them (`browser_fill`): `ask` the user each time (default),
    /// `always`, or `never`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_autofill: Option<AgentFill>,
}

/// `[browser] agent_autofill`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentFill {
    /// The user allows each fill in the page, and chooses which login or address.
    #[default]
    Ask,
    Always,
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Signins {
    /// Workbench's own profile: the user signs in to sites there.
    Own,
    /// A copy of the user's Chrome profile's sign-ins, refreshed at each start.
    Chrome,
}

/// What a start needs: when it changes, a running browser is stopped (its pages reopen with the
/// new one).
#[derive(Debug, Clone, PartialEq)]
struct Plan {
    program: PathBuf,
    name: &'static str,
    signins: Signins,
    /// The user data folder and profile copied (`signins = chrome`).
    source: Option<(PathBuf, String)>,
    password_store: Option<String>,
}

fn plan(cfg: &BrowserConfig) -> ApiResult<Plan> {
    let installed = chrome::installed();
    let signins = cfg.signins.unwrap_or(Signins::Own);
    let with_profiles = installed.iter().find(|i| i.user_data.is_some());
    let (program, name) = match cfg.program.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => {
            let path = crate::config::expand_tilde(p);
            let path = if path.is_absolute() { Some(path) } else { crate::util::os::exe::which(p) };
            match path.filter(|p| p.is_file()) {
                Some(p) => (p, "Chrome"),
                None => return Err(ApiError::not_configured(format!("[browser] program {p:?} was not found"))),
            }
        }
        None => {
            let pick = if signins == Signins::Chrome { with_profiles.or(installed.first()) } else { installed.first() };
            match pick {
                Some(i) => (i.program.clone(), i.name),
                None => {
                    return Err(ApiError::not_configured(
                        "no Chrome or Chromium browser was found on this computer: install Google Chrome, or name one as [browser] program in config.toml",
                    ));
                }
            }
        }
    };
    let source = match signins {
        Signins::Own => None,
        Signins::Chrome => {
            let Some(ud) = with_profiles.and_then(|i| i.user_data.clone()) else {
                return Err(ApiError::not_configured(
                    "no Chrome profile was found on this computer to take sign-ins from: use Workbench's own profile (Settings › Browser)",
                ));
            };
            let (profiles, last) = chrome::profiles(&ud);
            let wanted = cfg.chrome_profile.clone().or(last).unwrap_or_else(|| "Default".into());
            if !profiles.iter().any(|p| p.dir == wanted) {
                return Err(ApiError::not_configured(format!("the Chrome profile {wanted:?} was not found (Settings › Browser)")));
            }
            Some((ud, wanted))
        }
    };
    let password_store = cfg.password_store.clone().filter(|s| chrome::PASSWORD_STORES.contains(&s.as_str()));
    Ok(Plan { program, name, signins, source, password_store })
}

// ---------------------------------------------------------------- state

/// Why a page went away, as `browser.closed` says it: `closed` (a person or an agent closed it),
/// `page` (the page closed itself), `idle`, `stopped` (the browser was stopped: idle, a settings
/// change, Workbench stopping), `exited` (the browser ended by itself).
pub type Reason = &'static str;

pub struct Browser {
    cdp: Arc<cdp::Cdp>,
    group: crate::util::os::proc::ProcGroup,
    plan: Plan,
    pub version: String,
    copy: Option<PathBuf>,
    tabs: RwLock<Vec<Arc<Tab>>>,
    /// Pages Workbench made (the others are popups of pages, adopted as tabs).
    created: Mutex<HashSet<String>>,
    /// Chrome's own first page, kept so the browser never runs out of pages.
    startup: Vec<String>,
    blocked: Vec<String>,
    empty_since: Mutex<Option<Instant>>,
    stopping: AtomicBool,
    /// Said once in the status: sign-ins that did not load, parts left out of the copy.
    note: Option<String>,
}

#[derive(Default)]
pub struct BrowserState {
    running: RwLock<Option<Arc<Browser>>>,
    launching: tokio::sync::Mutex<()>,
    dirty: Arc<AtomicBool>,
    /// The last start that failed, for the status.
    error: Mutex<Option<String>>,
}

fn new_tab_id() -> String {
    format!("b{}", &uuid::Uuid::new_v4().simple().to_string()[..10])
}

impl BrowserState {
    pub fn running(&self) -> Option<Arc<Browser>> {
        self.running.read().clone()
    }

    pub fn tabs(&self) -> Vec<Arc<Tab>> {
        self.running().map(|b| b.tabs.read().clone()).unwrap_or_default()
    }

    pub fn tab(&self, id: &str) -> Option<Arc<Tab>> {
        self.tabs().into_iter().find(|t| t.id == id)
    }

    pub fn list(&self) -> Vec<TabInfo> {
        self.tabs().iter().map(|t| t.info()).collect()
    }

    fn announce(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// The running browser, started when there is none.
    pub async fn ensure(&self, state: &AppState) -> ApiResult<Arc<Browser>> {
        if let Some(b) = self.running().filter(|b| !b.cdp.is_closed() && !b.stopping.load(Ordering::Relaxed)) {
            return Ok(b);
        }
        let _guard = self.launching.lock().await;
        if let Some(b) = self.running().filter(|b| !b.cdp.is_closed() && !b.stopping.load(Ordering::Relaxed)) {
            return Ok(b);
        }
        match launch(state).await {
            Ok(b) => {
                *self.error.lock() = None;
                *self.running.write() = Some(b.clone());
                self.announce();
                Ok(b)
            }
            Err(e) => {
                *self.error.lock() = Some(e.message.clone());
                Err(e)
            }
        }
    }

    /// Open `url` in a new page.
    pub async fn open(&self, state: &AppState, url: &str, project_id: Option<String>, opened_by: OpenedBy) -> ApiResult<Arc<Tab>> {
        let url = check_url(state, url)?;
        let b = self.ensure(state).await?;
        if b.tabs.read().len() >= MAX_TABS {
            return Err(ApiError::conflict(format!("{MAX_TABS} pages are open in Workbench's browser: close one first")));
        }
        let r = b.cdp.call("Target.createTarget", json!({ "url": "about:blank", "background": true }), None).await.map_err(browser_error)?;
        let target = r["targetId"].as_str().ok_or_else(|| ApiError::internal("the browser made no page"))?.to_string();
        b.created.lock().insert(target.clone());
        let tab = Tab::attach(b.cdp.clone(), new_tab_id(), target, project_id, opened_by, &b.blocked, self.notifier())
            .await
            .map_err(browser_error)?;
        b.tabs.write().push(tab.clone());
        *b.empty_since.lock() = None;
        self.announce();
        if url != "about:blank" {
            // A page that does not load (no such host) still opens, on Chrome's error page.
            let _ = tab.go(&url).await;
        }
        Ok(tab)
    }

    fn notifier(&self) -> Arc<dyn Fn() + Send + Sync> {
        let dirty = self.dirty.clone();
        Arc::new(move || dirty.store(true, Ordering::Relaxed))
    }

    /// Close page `id`.
    pub async fn close(&self, state: &AppState, id: &str, reason: Reason) -> ApiResult<()> {
        let b = self.running().ok_or_else(|| ApiError::not_found(format!("no page {id}")))?;
        let tab = {
            let mut tabs = b.tabs.write();
            let i = tabs.iter().position(|t| t.id == id).ok_or_else(|| ApiError::not_found(format!("no page {id}")))?;
            tabs.remove(i)
        };
        tab.close().await;
        self.closed(state, &b, &tab.id, reason);
        Ok(())
    }

    fn closed(&self, state: &AppState, b: &Browser, id: &str, reason: Reason) {
        state.events.emit("browser.closed", None, json!({ "id": id, "reason": reason }));
        if b.tabs.read().is_empty() {
            *b.empty_since.lock() = Some(Instant::now());
        }
        self.announce();
    }

    /// Stop the browser; its pages go with `reason`.
    pub async fn stop(&self, state: &AppState, reason: Reason) {
        let Some(b) = self.running.write().take() else { return };
        b.stopping.store(true, Ordering::Relaxed);
        let tabs: Vec<Arc<Tab>> = std::mem::take(&mut *b.tabs.write());
        for t in &tabs {
            t.gone();
            state.events.emit("browser.closed", None, json!({ "id": t.id, "reason": reason }));
        }
        let _ = b.cdp.call_timeout("Browser.close", json!({}), None, Duration::from_secs(3)).await;
        if tokio::time::timeout(Duration::from_secs(3), b.cdp.closed()).await.is_err() {
            b.group.terminate();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        b.group.kill();
        if let Some(copy) = &b.copy {
            let _ = std::fs::remove_dir_all(copy);
        }
        self.announce();
    }

    pub fn status(&self, state: &AppState) -> Value {
        let unsupported = support::unsupported(Feature::Browser);
        let cfg = state.config.read().browser.clone();
        let installed = chrome::installed();
        let source = installed.iter().find(|i| i.user_data.is_some());
        let (profiles, last) = source.and_then(|s| s.user_data.as_ref()).map(|d| chrome::profiles(d)).unwrap_or_default();
        let running = self.running();
        json!({
            "available": unsupported.is_none() && !installed.is_empty(),
            "unsupported": unsupported,
            "enabled": cfg.enabled != Some(false),
            "signins": cfg.signins,
            "chromeProfile": cfg.chrome_profile.clone().or(last),
            "passwordStore": cfg.password_store,
            "autofill": cfg.autofill == Some(true),
            "agentAutofill": cfg.agent_autofill.unwrap_or_default(),
            "program": cfg.program,
            "browsers": installed,
            "profileSource": source.map(|s| s.name),
            "profiles": profiles,
            "running": running.as_ref().map(|b| json!({
                "version": b.version,
                "program": b.plan.program,
                "name": b.plan.name,
                "signins": b.plan.signins,
                "profile": b.plan.source.as_ref().map(|s| &s.1),
                "note": b.note,
                "tabs": b.tabs.read().len(),
            })),
            "error": *self.error.lock(),
        })
    }
}

fn browser_error(e: String) -> ApiError {
    ApiError::upstream(format!("the browser: {e}"))
}

// ---------------------------------------------------------------- URLs

/// Normalize what a person or an agent typed: `example.com/x` becomes `https://example.com/x`,
/// `localhost:5173` becomes `http://localhost:5173/`.
pub fn normalize_url(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() || s == "about:blank" || s.contains("://") || s.starts_with("about:") || s.starts_with("javascript:") || s.starts_with("data:") || s.starts_with("file:") {
        return s.to_string();
    }
    let host = s.split(['/', ':', '?', '#']).next().unwrap_or("");
    let loopback = host == "localhost" || host.starts_with("127.") || host == "[::1]" || host == "0.0.0.0";
    format!("{}://{s}", if loopback { "http" } else { "https" })
}

/// A URL the browser may load: http(s) without credentials, or `about:blank`; never Workbench's
/// own addresses.
pub fn check_url(state: &AppState, raw: &str) -> ApiResult<String> {
    let s = normalize_url(raw);
    if s == "about:blank" {
        return Ok(s);
    }
    if s.len() > 8192 {
        return Err(ApiError::bad_request("the URL is too long"));
    }
    let url = reqwest::Url::parse(&s).map_err(|e| ApiError::bad_request(format!("not a valid URL: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ApiError::bad_request(format!("only http and https pages can be opened (got {}:)", url.scheme())));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ApiError::bad_request("URLs with credentials in them are not opened"));
    }
    if url.host_str().is_none_or(str::is_empty) {
        return Err(ApiError::bad_request("the URL has no host"));
    }
    if is_own(state.port(), public_host(state).as_deref(), &url) {
        return Err(ApiError::forbidden("Workbench's own address is not opened in its browser"));
    }
    Ok(url.to_string())
}

fn public_host(state: &AppState) -> Option<String> {
    let public = state.config.read().server.public_url.clone()?;
    reqwest::Url::parse(&public).ok()?.host_str().map(|h| h.to_ascii_lowercase())
}

/// Whether `url` reaches Workbench: its port on any host (`0.0.0.0` binds answer on every
/// address of the computer), or its public host.
pub fn is_own(port: u16, public_host: Option<&str>, url: &reqwest::Url) -> bool {
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    url.port_or_known_default() == Some(port) || public_host.is_some_and(|p| p == host)
}

/// `Fetch` patterns of Workbench's own addresses (see `is_own`).
pub fn blocked_patterns(port: u16, public_host: Option<&str>) -> Vec<String> {
    let mut p = vec![format!("*://*:{port}/*")];
    if port == 80 || port == 443 {
        for h in ["127.0.0.1", "localhost", "[::1]"] {
            p.push(format!("*://{h}/*"));
        }
    }
    if let Some(h) = public_host {
        p.push(format!("*://{h}/*"));
        p.push(format!("*://{h}:*"));
    }
    p
}

/// The origins Workbench answers on, whose stored data (its device cookie and key) the browser
/// must not hold.
fn own_origins(state: &AppState) -> Vec<String> {
    let port = state.port();
    let cfg = state.config.read().server.clone();
    let mut hosts: Vec<String> = vec!["127.0.0.1".into(), "localhost".into(), "[::1]".into()];
    let bind = state.bind_addr.ip();
    if !bind.is_unspecified() {
        hosts.push(match bind {
            std::net::IpAddr::V6(v6) => format!("[{v6}]"),
            v4 => v4.to_string(),
        });
    }
    hosts.extend(cfg.allowed_hosts.iter().map(|h| h.trim().to_ascii_lowercase()).filter(|h| !h.is_empty()));
    let mut out: Vec<String> = hosts.iter().flat_map(|h| [format!("http://{h}:{port}"), format!("https://{h}:{port}")]).collect();
    if let Some(public) = cfg.public_url.and_then(|u| reqwest::Url::parse(&u).ok()) {
        out.push(public.origin().ascii_serialization());
    }
    out
}

// ---------------------------------------------------------------- start

async fn launch(state: &AppState) -> ApiResult<Arc<Browser>> {
    support::require(Feature::Browser)?;
    let cfg = state.config.read().browser.clone();
    if cfg.enabled == Some(false) {
        return Err(ApiError::forbidden("Workbench's browser is switched off (Settings › Browser)"));
    }
    let plan = plan(&cfg)?;
    launch_with(state, plan).await
}

#[cfg(not(unix))]
async fn launch_with(_state: &AppState, _plan: Plan) -> ApiResult<Arc<Browser>> {
    Err(ApiError::unsupported(Feature::Browser.key(), support::unsupported(Feature::Browser).unwrap_or("not supported here")))
}

#[cfg(unix)]
async fn launch_with(state: &AppState, plan: Plan) -> ApiResult<Arc<Browser>> {
    let root = state.paths.data_dir.join("browser");
    crate::util::os::perm::create_dir_private(&root).map_err(|e| ApiError::internal(format!("{}: {e}", root.display())))?;
    let mut notes = vec![];
    let (user_data, copy, cookie_bytes) = match &plan.source {
        None => (root.join("profile"), None, 0),
        Some((ud, profile)) => {
            let dest = root.join("chrome-copy");
            let (ud, profile, d) = (ud.clone(), profile.clone(), dest.clone());
            let copied = tokio::task::spawn_blocking(move || chrome::copy_profile(&ud, &profile, &d))
                .await
                .map_err(|e| ApiError::internal(e.to_string()))?
                .map_err(|e| ApiError::internal(format!("copying the Chrome profile's sign-ins: {e}")))?;
            if !copied.skipped.is_empty() {
                notes.push(format!("left out of the copy: {}", copied.skipped.join(", ")));
            }
            (dest.clone(), Some(dest), copied.cookie_bytes)
        }
    };
    crate::util::os::perm::create_dir_private(&user_data).map_err(|e| ApiError::internal(e.to_string()))?;
    let args = chrome::args(&user_data, plan.password_store.as_deref());
    let launched = chrome::spawn(&plan.program, &args, &root.join("chrome.log"))
        .map_err(|e| ApiError::internal(format!("starting {}: {e}", plan.program.display())))?;
    let chrome::Launched { child, group, read, write } = launched;
    let (cdp, events) = cdp::Cdp::start(read, write);
    let fail = |what: String| {
        group.kill();
        if let Some(c) = &copy {
            let _ = std::fs::remove_dir_all(c);
        }
        let log = std::fs::read_to_string(root.join("chrome.log")).unwrap_or_default();
        let tail: Vec<&str> = log.lines().filter(|l| l.contains("ERROR") || l.contains("FATAL")).rev().take(2).collect();
        let more = if tail.is_empty() { String::new() } else { format!(" ({})", tail.join("; ")) };
        ApiError::upstream(format!("{} did not start: {what}{more}", plan.name))
    };
    let version = match cdp.call_timeout("Browser.getVersion", json!({}), None, START_TIMEOUT).await {
        Ok(v) => v["product"].as_str().unwrap_or("Chrome").to_string(),
        Err(e) => return Err(fail(e)),
    };
    let _ = cdp.call("Target.setDiscoverTargets", json!({ "discover": true }), None).await;
    let _ = cdp.call("Browser.setDownloadBehavior", json!({ "behavior": "deny" }), None).await;
    for origin in own_origins(state) {
        let _ = cdp.call("Storage.clearDataForOrigin", json!({ "origin": origin, "storageTypes": "all" }), None).await;
    }
    // Workbench's session cookies by name too, whatever host they were set for.
    if let Ok(r) = cdp.call("Storage.getCookies", json!({}), None).await {
        let cookies = r["cookies"].as_array().cloned().unwrap_or_default();
        let own: Vec<Value> = cookies
            .iter()
            .filter(|c| c["name"].as_str().is_some_and(|n| n.starts_with("wb_session_") || n.starts_with("wb_preview_")))
            .map(|c| json!({ "name": c["name"], "value": "", "domain": c["domain"], "path": c["path"], "expires": 1 }))
            .collect();
        if !own.is_empty() {
            let _ = cdp.call("Storage.setCookies", json!({ "cookies": own }), None).await;
        }
        if plan.source.is_some() && cookie_bytes > 16 * 1024 && cookies.is_empty() {
            notes.push(
                "Chrome loaded none of the copied sign-ins: it could not decrypt them here. Set [browser] password_store to the store your Chrome uses (gnome-libsecret, kwallet5…)"
                    .into(),
            );
        }
    }
    let startup: Vec<String> = cdp
        .call("Target.getTargets", json!({}), None)
        .await
        .ok()
        .and_then(|r| r["targetInfos"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter(|t| t["type"] == "page")
        .filter_map(|t| t["targetId"].as_str().map(str::to_string))
        .collect();
    let b = Arc::new(Browser {
        cdp,
        group,
        version,
        copy,
        tabs: RwLock::new(vec![]),
        created: Mutex::new(HashSet::new()),
        startup,
        blocked: blocked_patterns(state.port(), public_host(state).as_deref()),
        empty_since: Mutex::new(Some(Instant::now())),
        stopping: AtomicBool::new(false),
        note: (!notes.is_empty()).then(|| notes.join("; ")),
        plan,
    });
    tracing::info!(version = %b.version, signins = ?b.plan.signins, "browser started");
    tokio::spawn(run_browser(state.clone(), b.clone(), events, child));
    Ok(b)
}

#[cfg(unix)]
async fn run_browser(state: AppState, b: Arc<Browser>, mut events: tokio::sync::mpsc::UnboundedReceiver<cdp::Event>, mut child: tokio::process::Child) {
    loop {
        tokio::select! {
            ev = events.recv() => match ev {
                Some(ev) => on_browser_event(&state, &b, ev),
                None => break,
            },
            _ = child.wait() => break,
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    b.group.kill();
    if b.stopping.load(Ordering::Relaxed) {
        return;
    }
    // It ended by itself.
    tracing::warn!("the browser exited");
    {
        let mut running = state.browser.running.write();
        if running.as_ref().is_some_and(|r| Arc::ptr_eq(r, &b)) {
            *running = None;
        }
    }
    let tabs: Vec<Arc<Tab>> = std::mem::take(&mut *b.tabs.write());
    for t in &tabs {
        t.gone();
        state.events.emit("browser.closed", None, json!({ "id": t.id, "reason": "exited" }));
    }
    if let Some(copy) = &b.copy {
        let _ = std::fs::remove_dir_all(copy);
    }
    state.browser.announce();
}

fn on_browser_event(state: &AppState, b: &Arc<Browser>, ev: cdp::Event) {
    let info = &ev.params["targetInfo"];
    let target = info["targetId"].as_str().or(ev.params["targetId"].as_str()).unwrap_or_default().to_string();
    let tab = || b.tabs.read().iter().find(|t| t.target_id == target).cloned();
    match ev.method.as_str() {
        "Target.targetInfoChanged" => {
            if let Some(t) = tab() {
                if t.set_target_info(info["url"].as_str().unwrap_or_default(), info["title"].as_str().unwrap_or_default()) {
                    state.browser.announce();
                }
            }
        }
        "Target.targetCreated" if info["type"] == "page" => {
            // Workbench's own pages are known once `createTarget` answers: decide a moment later.
            let (state, b, info) = (state.clone(), b.clone(), info.clone());
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(400)).await;
                adopt(&state, &b, &info).await;
            });
        }
        "Target.targetDestroyed" => {
            let removed = {
                let mut tabs = b.tabs.write();
                tabs.iter().position(|t| t.target_id == target).map(|i| tabs.remove(i))
            };
            if let Some(t) = removed {
                t.gone();
                state.browser.closed(state, b, &t.id, "page");
            }
        }
        "Target.targetCrashed" => {
            if let Some(t) = tab() {
                t.st.lock().crashed = true;
                t.changed.send_modify(|n| *n += 1);
                state.browser.announce();
            }
        }
        _ => {}
    }
}

/// A page a page opened (a link with `target=_blank`, `window.open`): a tab beside its opener.
async fn adopt(state: &AppState, b: &Arc<Browser>, info: &Value) {
    let Some(target) = info["targetId"].as_str() else { return };
    if b.stopping.load(Ordering::Relaxed)
        || b.startup.iter().any(|s| s == target)
        || b.created.lock().contains(target)
        || b.tabs.read().iter().any(|t| t.target_id == target)
    {
        return;
    }
    let opener = info["openerId"].as_str().and_then(|o| b.tabs.read().iter().find(|t| t.target_id == o).cloned());
    if b.tabs.read().len() >= MAX_TABS {
        let _ = b.cdp.call("Target.closeTarget", json!({ "targetId": target }), None).await;
        return;
    }
    let project = opener.as_ref().and_then(|o| o.project_id.clone());
    let opened_by = OpenedBy::Page { opener: opener.as_ref().map(|o| o.id.clone()) };
    let Ok(tab) = Tab::attach(b.cdp.clone(), new_tab_id(), target.to_string(), project.clone(), opened_by, &b.blocked, state.browser.notifier()).await else {
        return;
    };
    tab.set_target_info(info["url"].as_str().unwrap_or_default(), info["title"].as_str().unwrap_or_default());
    b.tabs.write().push(tab.clone());
    *b.empty_since.lock() = None;
    state.browser.announce();
    ui_open(state, &tab);
}

/// Whether the page at `url` refuses to be shown in a frame of another site (`X-Frame-Options`,
/// CSP `frame-ancestors`), so the `app` panel's iframe would stay empty. Asked of the site once,
/// without credentials; a site that does not answer in time counts as framable.
pub async fn refuses_frames(state: &AppState, url: &str) -> bool {
    let Ok(resp) = state.http.get(url).timeout(Duration::from_secs(4)).send().await else { return false };
    framing_refused(resp.headers())
}

pub fn framing_refused(h: &axum::http::HeaderMap) -> bool {
    let refused = |v: &str| matches!(v.trim().to_ascii_lowercase().as_str(), "deny" | "sameorigin");
    if h.get_all("x-frame-options").iter().filter_map(|v| v.to_str().ok()).any(refused) {
        return true;
    }
    h.get_all("content-security-policy").iter().filter_map(|v| v.to_str().ok()).any(|csp| {
        csp.split(';').filter_map(|d| d.trim().strip_prefix("frame-ancestors")).any(|sources| !sources.split_whitespace().any(|s| s == "*"))
    })
}

/// Workbench's browser can open pages here: the OS supports it, it is not switched off, and a
/// Chromium browser is installed.
pub fn available(state: &AppState) -> bool {
    support::unsupported(Feature::Browser).is_none() && state.config.read().browser.enabled != Some(false) && !chrome::installed().is_empty()
}

/// Show page `tab` in the UI (a panel on the desktop; on a phone, a toast that opens it).
pub fn ui_open(state: &AppState, tab: &Tab) {
    let info = tab.info();
    let title = if info.title.is_empty() { info.url.clone() } else { info.title.clone() };
    // `asks`: an agent's request to fill the page waits for the user (a phone says so).
    state.events.ui_open_id(
        "browser",
        &format!("browser:{}", tab.id),
        json!({ "tabId": tab.id, "projectId": tab.project_id, "url": info.url, "asks": info.ask.as_ref().map(|a| a.kind) }),
        Some(&crate::platform::truncate_chars(&title, 80)),
    );
}

/// The title of an agent session, as its tab shows it.
pub fn session_title(state: &AppState, terminal_id: Option<&str>) -> Option<String> {
    let info = state.terminals.info(terminal_id?)?;
    if !info.title.trim().is_empty() {
        return Some(info.title);
    }
    info.agent.and_then(|a| a.title).filter(|t| !t.trim().is_empty())
}

pub async fn start(state: &AppState) {
    // Announce changes of the pages, at most every 150 ms.
    let s = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(150));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            if s.browser.dirty.swap(false, Ordering::Relaxed) {
                s.events.emit("browser.tabs", None, json!({ "tabs": s.browser.list() }));
            }
        }
    });
    // Close idle pages, stop an idle browser.
    let s = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        loop {
            tick.tick().await;
            let Some(b) = s.browser.running() else { continue };
            let now = crate::util::now_ms();
            let idle: Vec<String> = b
                .tabs
                .read()
                .iter()
                .filter(|t| t.viewers() == 0 && now - t.st.lock().active_at > IDLE_PAGE.as_millis() as i64)
                .map(|t| t.id.clone())
                .collect();
            for id in idle {
                let _ = s.browser.close(&s, &id, "idle").await;
            }
            let empty_for = b.empty_since.lock().map(|t| t.elapsed());
            if b.tabs.read().is_empty() && empty_for.is_some_and(|d| d > IDLE_BROWSER) {
                s.browser.stop(&s, "stopped").await;
            }
        }
    });
    // A change of the settings a start depends on stops the browser: its pages reopen with the new ones.
    let s = state.clone();
    tokio::spawn(async move {
        let mut rx = s.events.subscribe();
        loop {
            match rx.recv().await {
                Ok(ev) if ev.kind == "settings.changed" => {
                    let Some(b) = s.browser.running() else { continue };
                    let cfg = s.config.read().browser.clone();
                    let wanted = plan(&cfg).ok();
                    if cfg.enabled == Some(false) || wanted.as_ref() != Some(&b.plan) {
                        s.browser.stop(&s, "stopped").await;
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            }
        }
    });
}

pub async fn shutdown(state: &AppState) {
    state.browser.stop(state, "stopped").await;
}

pub fn mcp_tools() -> Vec<McpTool> {
    tools::tools()
}
