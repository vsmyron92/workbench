//! One page of Workbench's browser: what it shows (url, title, loading, history, an open
//! dialog), the picture the panels draw (a screencast at the viewer's size), the input they
//! send, and what agents do with it (read, act, screenshot).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use base64::Engine;
use bytes::Bytes;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot, watch};

use super::autofill::{Answer, FillAsk};
use super::cdp::{Cdp, Event};
use super::keys;

/// The script installed in the page's isolated world (see page.js).
const PAGE_JS: &str = include_str!("page.js");
/// The isolated world's name, as Chrome lists it.
const WORLD: &str = "workbench";
/// Screencast frames are acknowledged (and so sent) at most this often.
const FRAME_INTERVAL: Duration = Duration::from_millis(33);

/// Who opened a page.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum OpenedBy {
    /// From a device: the URL bar, a palette command, the phone.
    User,
    /// An agent session, through `browser_open` or `workbench_open_url`.
    #[serde(rename_all = "camelCase")]
    Agent { terminal_id: String, title: Option<String> },
    /// The page of another tab (a link with `target=_blank`, `window.open`).
    #[serde(rename_all = "camelCase")]
    Page { opener: Option<String> },
}

/// The last time an agent used the page, shown beside its URL.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentUse {
    pub terminal_id: String,
    pub title: Option<String>,
    /// What it did: "read", "clicked e12"…
    pub action: String,
    pub at: i64,
}

/// A JavaScript dialog the page opened (alert, confirm, prompt, beforeunload).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dialog {
    pub kind: String,
    pub message: String,
    pub default_prompt: String,
}

#[derive(Debug, Clone, Default)]
pub struct TabState {
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub dialog: Option<Dialog>,
    pub crashed: bool,
    pub agent: Option<AgentUse>,
    /// Last time someone looked at the page or an agent used it (ms): idle pages are closed.
    pub active_at: i64,
    /// What Chrome answered to the last navigation that failed (`net::ERR_NAME_NOT_RESOLVED`).
    pub error: Option<String>,
    /// An agent's request to fill the page from Chrome, waiting for the user.
    pub ask: Option<FillAsk>,
}

/// What the UI and the tools see of a page.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabInfo {
    pub id: String,
    pub project_id: Option<String>,
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub opened_by: OpenedBy,
    pub created_at: i64,
    pub agent: Option<AgentUse>,
    pub dialog: Option<Dialog>,
    pub crashed: bool,
    pub error: Option<String>,
    pub viewers: usize,
    pub ask: Option<FillAsk>,
}

/// A screencast picture: JPEG, of a viewport `width`×`height` CSS pixels.
pub struct Frame {
    pub jpeg: Bytes,
    pub width: u32,
    pub height: u32,
}

/// The size the page is laid out at: the last viewer's panel.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub width: u32,
    pub height: u32,
    #[serde(default = "one")]
    pub dpr: f64,
    #[serde(default)]
    pub mobile: bool,
}

fn one() -> f64 {
    1.0
}

impl Default for View {
    fn default() -> Self {
        View { width: 1280, height: 800, dpr: 1.0, mobile: false }
    }
}

impl View {
    /// Within what a page can sensibly be laid out at.
    pub fn clamped(self) -> View {
        View {
            width: self.width.clamp(200, 3840),
            height: self.height.clamp(150, 2400),
            dpr: if self.dpr.is_finite() { self.dpr.clamp(1.0, 3.0) } else { 1.0 },
            mobile: self.mobile,
        }
    }
}

/// Input from a viewer, as the panel sends it.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase")]
pub enum Input {
    #[serde(rename_all = "camelCase")]
    Mouse {
        #[serde(rename = "type")]
        kind: String,
        x: f64,
        y: f64,
        #[serde(default)]
        button: Option<String>,
        #[serde(default)]
        buttons: Option<u32>,
        #[serde(default)]
        click_count: Option<u32>,
        #[serde(default)]
        modifiers: Option<u32>,
        #[serde(default)]
        delta_x: Option<f64>,
        #[serde(default)]
        delta_y: Option<f64>,
    },
    #[serde(rename_all = "camelCase")]
    Key {
        #[serde(rename = "type")]
        kind: String,
        key: String,
        #[serde(default)]
        code: String,
        #[serde(default)]
        key_code: Option<u32>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        modifiers: Option<u32>,
        #[serde(default)]
        location: Option<u32>,
        #[serde(default)]
        auto_repeat: Option<bool>,
    },
    Text { text: String },
}

pub struct Tab {
    pub id: String,
    pub target_id: String,
    pub session: String,
    pub project_id: Option<String>,
    pub opened_by: OpenedBy,
    pub created_at: i64,
    cdp: Arc<Cdp>,
    pub st: Mutex<TabState>,
    /// Bumped on every change of `st`.
    pub changed: watch::Sender<u64>,
    /// The newest screencast picture.
    pub frame: watch::Sender<Option<Arc<Frame>>>,
    viewers: AtomicUsize,
    view: Mutex<View>,
    casting: Mutex<bool>,
    world: tokio::sync::Mutex<Option<i64>>,
    input: mpsc::UnboundedSender<Input>,
    pub closed: AtomicBool,
    last_frame: Mutex<std::time::Instant>,
    /// Where the user's answer to `st.ask` goes.
    asking: Mutex<Option<(String, oneshot::Sender<Answer>)>>,
}

impl Tab {
    /// Attach to page `target_id` and set it up: its events, the requests it may not make
    /// (`blocked`: Fetch patterns of Workbench's own addresses), its size.
    pub async fn attach(
        cdp: Arc<Cdp>,
        id: String,
        target_id: String,
        project_id: Option<String>,
        opened_by: OpenedBy,
        blocked: &[String],
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Arc<Tab>, String> {
        let r = cdp.call("Target.attachToTarget", json!({ "targetId": target_id, "flatten": true }), None).await?;
        let session = r["sessionId"].as_str().ok_or("no session")?.to_string();
        let events = cdp.subscribe(&session);
        let (input_tx, input_rx) = mpsc::unbounded_channel();
        let tab = Arc::new(Tab {
            id,
            target_id,
            session: session.clone(),
            project_id,
            opened_by,
            created_at: crate::util::now_ms(),
            cdp: cdp.clone(),
            st: Mutex::new(TabState { active_at: crate::util::now_ms(), ..Default::default() }),
            changed: watch::channel(0).0,
            frame: watch::channel(None).0,
            viewers: AtomicUsize::new(0),
            view: Mutex::new(View::default()),
            casting: Mutex::new(false),
            world: tokio::sync::Mutex::new(None),
            input: input_tx,
            closed: AtomicBool::new(false),
            last_frame: Mutex::new(std::time::Instant::now()),
            asking: Mutex::new(None),
        });
        let s = Some(session.as_str());
        cdp.call("Page.enable", json!({}), s).await?;
        if !blocked.is_empty() {
            let patterns: Vec<Value> = blocked.iter().map(|p| json!({ "urlPattern": p, "requestStage": "Request" })).collect();
            cdp.call("Fetch.enable", json!({ "patterns": patterns }), s).await?;
        }
        cdp.call("Emulation.setFocusEmulationEnabled", json!({ "enabled": true }), s).await?;
        tab.apply_view(View::default()).await;
        tokio::spawn(run_events(tab.clone(), events, on_change.clone()));
        tokio::spawn(run_titles(tab.clone(), on_change));
        tokio::spawn(run_input(tab.clone(), input_rx));
        Ok(tab)
    }

    pub fn info(&self) -> TabInfo {
        let st = self.st.lock();
        TabInfo {
            id: self.id.clone(),
            project_id: self.project_id.clone(),
            url: st.url.clone(),
            title: st.title.clone(),
            loading: st.loading,
            can_go_back: st.can_go_back,
            can_go_forward: st.can_go_forward,
            opened_by: self.opened_by.clone(),
            created_at: self.created_at,
            agent: st.agent.clone(),
            dialog: st.dialog.clone(),
            crashed: st.crashed,
            error: st.error.clone(),
            viewers: self.viewers.load(Ordering::Relaxed),
            ask: st.ask.clone(),
        }
    }

    fn update(&self, f: impl FnOnce(&mut TabState) -> bool) -> bool {
        let changed = f(&mut self.st.lock());
        if changed {
            self.changed.send_modify(|n| *n += 1);
        }
        changed
    }

    pub fn set_target_info(&self, url: &str, title: &str) -> bool {
        self.update(|st| {
            let c = st.url != url || st.title != title;
            st.url = url.to_string();
            st.title = title.to_string();
            c
        })
    }

    /// Chrome announces a new URL but not a new title (`document.title = …`): ask for both.
    pub async fn refresh(&self) -> bool {
        let Ok(r) = self.cdp.call("Target.getTargetInfo", json!({ "targetId": self.target_id }), None).await else { return false };
        let i = &r["targetInfo"];
        self.set_target_info(i["url"].as_str().unwrap_or_default(), i["title"].as_str().unwrap_or_default())
    }

    pub fn touch(&self) {
        self.st.lock().active_at = crate::util::now_ms();
    }

    pub fn note_agent(&self, terminal_id: Option<&str>, title: Option<String>, action: &str) {
        let Some(t) = terminal_id else {
            self.touch();
            return;
        };
        self.update(|st| {
            st.active_at = crate::util::now_ms();
            st.agent = Some(AgentUse { terminal_id: t.to_string(), title, action: action.to_string(), at: st.active_at });
            true
        });
    }

    pub fn viewers(&self) -> usize {
        self.viewers.load(Ordering::Relaxed)
    }

    // ------------------------------------------------------------------ viewing

    /// A viewer arrived: the screencast runs while anyone watches.
    pub async fn add_viewer(&self) {
        self.touch();
        if self.viewers.fetch_add(1, Ordering::SeqCst) == 0 {
            self.start_cast().await;
        }
        self.changed.send_modify(|n| *n += 1);
    }

    pub async fn remove_viewer(&self) {
        self.touch();
        if self.viewers.fetch_sub(1, Ordering::SeqCst) == 1 {
            *self.casting.lock() = false;
            let _ = self.cdp.call("Page.stopScreencast", json!({}), Some(&self.session)).await;
        }
        self.changed.send_modify(|n| *n += 1);
    }

    async fn start_cast(&self) {
        let v = *self.view.lock();
        *self.casting.lock() = true;
        let px = |n: u32| ((n as f64) * v.dpr).round() as u32;
        let _ = self
            .cdp
            .call(
                "Page.startScreencast",
                json!({ "format": "jpeg", "quality": if v.mobile { 60 } else { 75 }, "maxWidth": px(v.width), "maxHeight": px(v.height), "everyNthFrame": 1 }),
                Some(&self.session),
            )
            .await;
    }

    /// Lay the page out at `view` (the viewer's panel), and restart the screencast at that size.
    pub async fn set_view(&self, view: View) {
        let view = view.clamped();
        if *self.view.lock() == view {
            return;
        }
        self.apply_view(view).await;
        if *self.casting.lock() {
            let _ = self.cdp.call("Page.stopScreencast", json!({}), Some(&self.session)).await;
            self.start_cast().await;
        }
    }

    async fn apply_view(&self, view: View) {
        *self.view.lock() = view;
        let _ = self
            .cdp
            .call(
                "Emulation.setDeviceMetricsOverride",
                json!({
                    "width": view.width, "height": view.height, "deviceScaleFactor": view.dpr, "mobile": view.mobile,
                    "screenWidth": view.width, "screenHeight": view.height,
                }),
                Some(&self.session),
            )
            .await;
    }

    pub fn view(&self) -> View {
        *self.view.lock()
    }

    /// Queue input from a viewer; it is sent to the page in order.
    pub fn send_input(&self, input: Input) {
        self.touch();
        let _ = self.input.send(input);
    }

    // ------------------------------------------------------------------ navigation

    /// Load `url` (already checked). Chrome's refusal (`net::ERR_…`) comes back as the error.
    pub async fn go(&self, url: &str) -> Result<(), String> {
        self.update(|st| {
            st.error = None;
            true
        });
        let r = self.cdp.call("Page.navigate", json!({ "url": url }), Some(&self.session)).await?;
        if let Some(e) = r.get("errorText").and_then(Value::as_str).filter(|e| !e.is_empty()) {
            let e = e.to_string();
            self.update(|st| {
                st.error = Some(e.clone());
                true
            });
            return Err(e);
        }
        Ok(())
    }

    /// `back`, `forward`, `reload` or `stop`.
    pub async fn nav(&self, action: &str) -> Result<(), String> {
        let s = Some(self.session.as_str());
        match action {
            "reload" => self.cdp.call("Page.reload", json!({}), s).await.map(|_| ()),
            "stop" => self.cdp.call("Page.stopLoading", json!({}), s).await.map(|_| ()),
            "back" | "forward" => {
                let h = self.cdp.call("Page.getNavigationHistory", json!({}), s).await?;
                let i = h["currentIndex"].as_i64().unwrap_or(0) + if action == "back" { -1 } else { 1 };
                let entry = usize::try_from(i).ok().and_then(|i| h["entries"].get(i)).ok_or(if action == "back" {
                    "there is no page to go back to"
                } else {
                    "there is no page to go forward to"
                })?;
                let id = entry["id"].as_i64().unwrap_or_default();
                self.cdp.call("Page.navigateToHistoryEntry", json!({ "entryId": id }), s).await.map(|_| ())
            }
            other => Err(format!("unknown navigation {other:?}")),
        }
    }

    async fn refresh_history(&self) {
        let Ok(h) = self.cdp.call("Page.getNavigationHistory", json!({}), Some(&self.session)).await else { return };
        let i = h["currentIndex"].as_i64().unwrap_or(0);
        let n = h["entries"].as_array().map_or(0, |e| e.len() as i64);
        self.update(|st| {
            let (b, f) = (i > 0, i + 1 < n);
            let c = st.can_go_back != b || st.can_go_forward != f;
            st.can_go_back = b;
            st.can_go_forward = f;
            c
        });
    }

    /// Wait until the main frame is not loading, at most `timeout`; whether it settled.
    pub async fn settle(&self, timeout: Duration) -> bool {
        let mut rx = self.changed.subscribe();
        let done = tokio::time::timeout(timeout, async {
            loop {
                if !self.st.lock().loading || self.closed.load(Ordering::Relaxed) {
                    return;
                }
                if rx.changed().await.is_err() {
                    return;
                }
            }
        })
        .await;
        done.is_ok()
    }

    /// After an action: give the page a moment to react, and when it started loading another
    /// page, wait for that (at most `timeout`).
    pub async fn settle_after(&self, timeout: Duration) {
        tokio::time::sleep(Duration::from_millis(250)).await;
        if self.st.lock().loading {
            self.settle(timeout).await;
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        self.refresh().await;
    }

    pub async fn answer_dialog(&self, accept: bool, text: Option<&str>) -> Result<(), String> {
        let mut p = json!({ "accept": accept });
        if let Some(t) = text {
            p["promptText"] = json!(t);
        }
        self.cdp.call("Page.handleJavaScriptDialog", p, Some(&self.session)).await.map(|_| ())
    }

    // ------------------------------------------------------------------ the page's isolated world

    async fn main_frame(&self) -> Result<String, String> {
        let t = self.cdp.call("Page.getFrameTree", json!({}), Some(&self.session)).await?;
        t.pointer("/frameTree/frame/id").and_then(Value::as_str).map(str::to_string).ok_or_else(|| "the page has no frame".into())
    }

    /// The world's context, made (and page.js installed) when there is none.
    async fn world(&self, fresh: bool) -> Result<i64, String> {
        let mut w = self.world.lock().await;
        if let (Some(id), false) = (*w, fresh) {
            return Ok(id);
        }
        let frame = self.main_frame().await?;
        let r = self.cdp.call("Page.createIsolatedWorld", json!({ "frameId": frame, "worldName": WORLD }), Some(&self.session)).await?;
        let id = r["executionContextId"].as_i64().ok_or("no context")?;
        self.raw_eval(id, PAGE_JS).await?;
        *w = Some(id);
        Ok(id)
    }

    async fn raw_eval(&self, ctx: i64, expr: &str) -> Result<Value, String> {
        let r = self
            .cdp
            .call(
                "Runtime.evaluate",
                json!({ "expression": expr, "contextId": ctx, "returnByValue": true, "awaitPromise": true }),
                Some(&self.session),
            )
            .await?;
        if let Some(ex) = r.get("exceptionDetails") {
            let msg = ex.pointer("/exception/description").or_else(|| ex.get("text")).and_then(Value::as_str).unwrap_or("script error");
            return Err(msg.lines().next().unwrap_or(msg).to_string());
        }
        Ok(r.pointer("/result/value").cloned().unwrap_or(Value::Null))
    }

    /// Evaluate `expr` in the world. With `keep_refs` a world that is gone (the page changed) is
    /// an error, since the element numbers the agent holds belong to it; without, a new world is
    /// made.
    async fn eval(&self, expr: &str, keep_refs: bool) -> Result<Value, String> {
        let ctx = self.world(false).await?;
        match self.raw_eval(ctx, expr).await {
            Err(e) if e.contains("context") || e.contains("__wb") => {
                if keep_refs {
                    *self.world.lock().await = None;
                    return Err(STALE.into());
                }
                let ctx = self.world(true).await?;
                self.raw_eval(ctx, expr).await
            }
            r => r,
        }
    }

    /// The page as text with its interactive elements numbered (`snapshot`), or its plain text.
    pub async fn read(&self, opts: &ReadOpts) -> Result<Value, String> {
        let fun = if opts.plain { "plainText" } else { "snapshot" };
        let arg = json!({ "selector": opts.selector, "offset": opts.offset, "max": opts.max, "images": opts.images });
        let v = self.eval(&format!("__wb.{fun}({arg})"), false).await?;
        if let Some(e) = v.get("error").and_then(Value::as_str) {
            return Err(e.to_string());
        }
        Ok(v)
    }

    /// What is selected in the page, for Copy.
    pub async fn selection(&self) -> Result<String, String> {
        Ok(self.eval("__wb.selection()", false).await?.as_str().unwrap_or_default().to_string())
    }

    async fn locate(&self, r: &str) -> Result<Located, String> {
        let v = self.eval(&format!("__wb.locate({})", json!(r)), true).await?;
        match v.get("error").and_then(Value::as_str) {
            Some("unknown") => Err(format!("there is no element {r} in the last browser_read of this page; read it again")),
            Some("gone") => Err(format!("element {r} is no longer on the page; read it again")),
            Some(e) => Err(e.to_string()),
            None => serde_json::from_value(v).map_err(|e| e.to_string()),
        }
    }

    // ------------------------------------------------------------------ filling from Chrome

    /// Show an agent's request to fill the page; the receiver gets the user's answer. One at a
    /// time.
    pub fn begin_ask(&self, ask: FillAsk) -> Result<oneshot::Receiver<Answer>, String> {
        let mut asking = self.asking.lock();
        if asking.is_some() {
            return Err("another request to fill this page is waiting for the user".into());
        }
        let (tx, rx) = oneshot::channel();
        *asking = Some((ask.id.clone(), tx));
        drop(asking);
        self.update(|st| {
            st.ask = Some(ask);
            true
        });
        Ok(rx)
    }

    /// The request `id` and where its answer goes, taken off the page.
    pub fn take_ask(&self, id: &str) -> Option<(FillAsk, oneshot::Sender<Answer>)> {
        let mut asking = self.asking.lock();
        if asking.as_ref().is_none_or(|(a, _)| a != id) {
            return None;
        }
        let (_, tx) = asking.take()?;
        drop(asking);
        let mut ask = None;
        self.update(|st| {
            ask = st.ask.take();
            true
        });
        Some((ask?, tx))
    }

    fn end_ask(&self) {
        if let Some((_, tx)) = self.asking.lock().take() {
            let _ = tx.send(Answer::Failed("the page was closed".into()));
        }
        self.st.lock().ask = None;
    }

    /// Fill the page's login form (username, password), if the page is still at `origin`.
    pub async fn fill_login(&self, origin: &str, username: &str, password: &str) -> Result<Value, String> {
        self.call_world("fillLogin", json!({ "origin": origin, "username": username, "password": password })).await
    }

    /// Fill the page's address fields, if the page is still at `origin`.
    pub async fn fill_address(&self, origin: &str, fields: &std::collections::BTreeMap<&str, String>) -> Result<Value, String> {
        self.call_world("fillAddress", json!({ "origin": origin, "fields": fields })).await
    }

    /// Call page.js's `fun` with `arg` (passed as a value, never written into script text). The
    /// answer of a failed call does not repeat `arg`.
    async fn call_world(&self, fun: &str, arg: Value) -> Result<Value, String> {
        let declaration = format!("function (a) {{ return globalThis.__wb.{fun}(a) }}");
        for fresh in [false, true] {
            let ctx = self.world(fresh).await?;
            let params = json!({
                "functionDeclaration": declaration,
                "executionContextId": ctx,
                "arguments": [{ "value": arg }],
                "returnByValue": true,
                "awaitPromise": true,
            });
            match self.cdp.call("Runtime.callFunctionOn", params, Some(&self.session)).await {
                Err(e) if !fresh && e.to_lowercase().contains("context") => continue,
                Err(e) => return Err(e),
                Ok(r) if r.get("exceptionDetails").is_some() => {
                    let text = r.pointer("/exceptionDetails/exception/description").and_then(Value::as_str).unwrap_or_default();
                    if !fresh && text.contains("__wb") {
                        continue;
                    }
                    return Err("a script of the page got in the way".into());
                }
                Ok(r) => return Ok(r.pointer("/result/value").cloned().unwrap_or(Value::Null)),
            }
        }
        Err("the page changed".into())
    }

    // ------------------------------------------------------------------ acting

    /// Send input to the page. Chrome answers input once the page handled it, and a handler that
    /// opens a dialog (`alert`) only returns when the dialog is answered: such a call counts as
    /// done once the dialog is open.
    pub async fn input_call(&self, method: &str, params: Value) -> Result<(), String> {
        let mut changes = self.changed.subscribe();
        let call = self.cdp.call(method, params, Some(&self.session));
        tokio::pin!(call);
        loop {
            tokio::select! {
                r = &mut call => return r.map(|_| ()),
                c = changes.changed() => {
                    if c.is_err() || self.st.lock().dialog.is_some() {
                        return Ok(());
                    }
                }
            }
        }
    }

    async fn mouse(&self, kind: &str, x: f64, y: f64, button: &str, clicks: u32, modifiers: u32) -> Result<(), String> {
        let buttons = match (kind, button) {
            ("mousePressed", "left") => 1,
            ("mousePressed", "right") => 2,
            ("mousePressed", "middle") => 4,
            _ => 0,
        };
        self.input_call(
            "Input.dispatchMouseEvent",
            json!({ "type": kind, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": clicks, "modifiers": modifiers }),
        )
        .await
    }

    async fn click_at(&self, x: f64, y: f64, button: &str, count: u32) -> Result<(), String> {
        self.mouse("mouseMoved", x, y, "none", 0, 0).await?;
        for n in 1..=count.max(1) {
            self.mouse("mousePressed", x, y, button, n, 0).await?;
            self.mouse("mouseReleased", x, y, button, n, 0).await?;
            if self.st.lock().dialog.is_some() {
                break;
            }
        }
        Ok(())
    }

    async fn key(&self, k: &keys::Key, modifiers: u32) -> Result<(), String> {
        let text = if modifiers & (keys::CTRL | keys::ALT | keys::META) != 0 { None } else { k.text.clone() };
        let mut down = json!({
            "type": if text.is_some() { "keyDown" } else { "rawKeyDown" },
            "key": k.key, "code": k.code, "windowsVirtualKeyCode": k.key_code, "modifiers": modifiers,
        });
        if let Some(t) = &text {
            down["text"] = json!(t);
            down["unmodifiedText"] = json!(t);
        }
        self.input_call("Input.dispatchKeyEvent", down).await?;
        if self.st.lock().dialog.is_some() {
            return Ok(());
        }
        self.input_call("Input.dispatchKeyEvent", json!({ "type": "keyUp", "key": k.key, "code": k.code, "windowsVirtualKeyCode": k.key_code, "modifiers": modifiers }))
            .await
    }

    /// Press a key or a combination (`Enter`, `Control+A`, `Shift+Tab`).
    pub async fn press(&self, combo: &str) -> Result<(), String> {
        let (k, mods) = keys::parse_combo(combo)?;
        self.key(&k, mods).await
    }

    pub async fn insert_text(&self, text: &str) -> Result<(), String> {
        self.input_call("Input.insertText", json!({ "text": text })).await
    }

    /// Carry out an agent's action; the answer says what happened.
    pub async fn act(&self, a: &Action) -> Result<String, String> {
        if self.st.lock().dialog.is_some() && a.action != "dialog" {
            return Err("a dialog of the page is open: answer it first (action \"dialog\" with accept true or false)".into());
        }
        let point = async |r: &Option<String>, x: Option<f64>, y: Option<f64>| -> Result<(f64, f64, Option<Located>), String> {
            match (r, x, y) {
                (Some(r), _, _) => {
                    let l = self.locate(r).await?;
                    Ok((l.x, l.y, Some(l)))
                }
                (None, Some(x), Some(y)) => Ok((x, y, None)),
                _ => Err("name an element (ref, from browser_read) or a point (x and y, CSS pixels of the screenshot)".into()),
            }
        };
        let target = |r: &Option<String>, l: &Option<Located>, x: f64, y: f64| -> String {
            match (r, l) {
                (Some(r), Some(l)) => {
                    let mut s = format!("{r} ({})", l.tag);
                    if let Some(c) = &l.covered {
                        s.push_str(&format!("; note: at its centre the page shows {c} on top of it, which got the click"));
                    }
                    s
                }
                _ => format!("({x:.0}, {y:.0})"),
            }
        };
        match a.action.as_str() {
            "click" | "doubleClick" | "rightClick" | "hover" => {
                let (x, y, l) = point(&a.r#ref, a.x, a.y).await?;
                let what = target(&a.r#ref, &l, x, y);
                match a.action.as_str() {
                    "hover" => {
                        self.mouse("mouseMoved", x, y, "none", 0, 0).await?;
                        Ok(format!("Hovered over {what}."))
                    }
                    "doubleClick" => {
                        self.click_at(x, y, "left", 2).await?;
                        Ok(format!("Double-clicked {what}."))
                    }
                    "rightClick" => {
                        self.click_at(x, y, "right", 1).await?;
                        Ok(format!("Right-clicked {what}."))
                    }
                    _ => {
                        self.click_at(x, y, "left", 1).await?;
                        Ok(format!("Clicked {what}."))
                    }
                }
            }
            "type" => {
                let text = a.text.as_deref().ok_or("type needs text")?;
                let mut what = "the focused element".to_string();
                if a.r#ref.is_some() || (a.x.is_some() && a.y.is_some()) {
                    let (x, y, l) = point(&a.r#ref, a.x, a.y).await?;
                    what = target(&a.r#ref, &l, x, y);
                    self.click_at(x, y, "left", 1).await?;
                    if a.replace.unwrap_or(true) {
                        if let Some(r) = &a.r#ref {
                            self.eval(&format!("__wb.selectContents({})", json!(r)), true).await?;
                        } else {
                            self.press("Control+A").await?;
                        }
                    }
                }
                if text.is_empty() {
                    self.press("Backspace").await?;
                } else {
                    self.insert_text(text).await?;
                }
                if a.submit.unwrap_or(false) {
                    self.press("Enter").await?;
                    return Ok(format!("Typed {} characters into {what} and pressed Enter.", text.chars().count()));
                }
                Ok(format!("Typed {} characters into {what}.", text.chars().count()))
            }
            "press" => {
                let key = a.key.as_deref().or(a.text.as_deref()).ok_or("press needs key")?;
                for _ in 0..a.times.unwrap_or(1).clamp(1, 50) {
                    self.press(key).await?;
                }
                Ok(format!("Pressed {key}."))
            }
            "select" => {
                let r = a.r#ref.as_deref().ok_or("select needs ref (a select element)")?;
                let value = a.value.as_deref().or(a.text.as_deref()).ok_or("select needs value")?;
                let v = self.eval(&format!("__wb.choose({}, {})", json!(r), json!(value)), true).await?;
                if let Some(e) = v.get("error").and_then(Value::as_str) {
                    return Err(match e {
                        "no option" => format!("{r} has no option {value:?}; its options: {}", v["options"]),
                        "not a select" => format!("{r} is not a <select>: click it and then the option instead"),
                        _ => format!("element {r} is no longer on the page; read it again"),
                    });
                }
                Ok(format!("Chose {} in {r}.", v["chosen"]))
            }
            "scroll" => {
                let v = self.view();
                let (x, y) = match &a.r#ref {
                    Some(r) => {
                        let l = self.locate(r).await?;
                        return Ok(format!("Scrolled {r} into view ({:.0}, {:.0}).", l.x, l.y));
                    }
                    None => (a.x.unwrap_or(v.width as f64 / 2.0), a.y.unwrap_or(v.height as f64 / 2.0)),
                };
                let amount = a.amount.unwrap_or(v.height as f64 * 0.8);
                let (dx, dy) = match a.direction.as_deref().unwrap_or("down") {
                    "down" => (0.0, amount),
                    "up" => (0.0, -amount),
                    "right" => (amount, 0.0),
                    "left" => (-amount, 0.0),
                    other => return Err(format!("direction must be up, down, left or right (got {other:?})")),
                };
                self.input_call("Input.dispatchMouseEvent", json!({ "type": "mouseWheel", "x": x, "y": y, "deltaX": dx, "deltaY": dy })).await?;
                tokio::time::sleep(Duration::from_millis(200)).await;
                Ok(format!("Scrolled {} by {amount:.0} px.", a.direction.as_deref().unwrap_or("down")))
            }
            "dialog" => {
                let d = self.st.lock().dialog.clone().ok_or("no dialog is open")?;
                let accept = a.accept.unwrap_or(true);
                self.answer_dialog(accept, a.text.as_deref()).await?;
                Ok(format!("{} the {} “{}”.", if accept { "Accepted" } else { "Dismissed" }, d.kind, d.message))
            }
            "wait" => {
                let secs = a.seconds.unwrap_or(10.0).clamp(0.1, 30.0);
                match a.text.as_deref() {
                    Some(t) => {
                        let deadline = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
                        loop {
                            if self.eval(&format!("__wb.hasText({})", json!(t)), false).await?.as_bool() == Some(true) {
                                return Ok(format!("The page shows {t:?}."));
                            }
                            if tokio::time::Instant::now() >= deadline {
                                return Err(format!("the page did not show {t:?} within {secs} s"));
                            }
                            tokio::time::sleep(Duration::from_millis(300)).await;
                        }
                    }
                    None => {
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        if self.settle(Duration::from_secs_f64(secs)).await {
                            Ok("The page has loaded.".into())
                        } else {
                            Ok(format!("The page was still loading after {secs} s."))
                        }
                    }
                }
            }
            other => Err(format!("unknown action {other:?}")),
        }
    }

    /// A PNG of the viewport, or of the whole page (at most `MAX_FULL` pixels tall), in CSS
    /// pixels: a point of the picture is a point `act` takes.
    pub async fn screenshot(&self, full: bool) -> Result<Vec<u8>, String> {
        const MAX_FULL: f64 = 8000.0;
        let s = Some(self.session.as_str());
        let m = self.cdp.call("Page.getLayoutMetrics", json!({}), s).await?;
        let dpr = self.view().dpr;
        let vv = &m["cssVisualViewport"];
        let f = |v: &Value, k: &str| v[k].as_f64().unwrap_or(0.0);
        let clip = if full {
            let cs = &m["cssContentSize"];
            json!({ "x": 0, "y": 0, "width": f(cs, "width").max(1.0), "height": f(cs, "height").clamp(1.0, MAX_FULL), "scale": 1.0 / dpr })
        } else {
            json!({ "x": f(vv, "pageX"), "y": f(vv, "pageY"), "width": f(vv, "clientWidth").max(1.0), "height": f(vv, "clientHeight").max(1.0), "scale": 1.0 / dpr })
        };
        let r = self
            .cdp
            .call("Page.captureScreenshot", json!({ "format": "png", "clip": clip, "captureBeyondViewport": full }), s)
            .await?;
        let data = r["data"].as_str().ok_or("no picture")?;
        base64::engine::general_purpose::STANDARD.decode(data).map_err(|e| e.to_string())
    }

    pub async fn close(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.end_ask();
        let _ = self.cdp.call("Target.closeTarget", json!({ "targetId": self.target_id }), None).await;
        self.cdp.unsubscribe(&self.session);
        self.changed.send_modify(|n| *n += 1);
    }

    /// Chrome took the page away (closed, crashed beyond recovery, the browser exited).
    pub fn gone(&self) {
        self.closed.store(true, Ordering::Relaxed);
        self.end_ask();
        self.cdp.unsubscribe(&self.session);
        self.changed.send_modify(|n| *n += 1);
    }
}

pub const STALE: &str = "the page changed since it was read (it navigated or reloaded): call browser_read again for new element numbers";

#[derive(Debug, Deserialize)]
struct Located {
    x: f64,
    y: f64,
    tag: String,
    #[serde(default)]
    covered: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct ReadOpts {
    pub plain: bool,
    pub selector: Option<String>,
    pub offset: usize,
    pub max: usize,
    pub images: bool,
}

/// An agent's action on a page (`browser_act`).
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    pub action: String,
    #[serde(default)]
    pub r#ref: Option<String>,
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub replace: Option<bool>,
    #[serde(default)]
    pub submit: Option<bool>,
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default)]
    pub amount: Option<f64>,
    #[serde(default)]
    pub accept: Option<bool>,
    #[serde(default)]
    pub seconds: Option<f64>,
    #[serde(default)]
    pub times: Option<u32>,
}

// ---------------------------------------------------------------------- event and input loops

async fn run_events(tab: Arc<Tab>, mut events: mpsc::UnboundedReceiver<Event>, on_change: Arc<dyn Fn() + Send + Sync>) {
    let mut seen = *tab.changed.borrow();
    while let Some(ev) = events.recv().await {
        let p = &ev.params;
        let main = |frame: Option<&str>| frame == Some(tab.target_id.as_str());
        match ev.method.as_str() {
            "Page.screencastFrame" => {
                let session_id = p["sessionId"].as_i64().unwrap_or_default();
                if let Some(jpeg) = p["data"].as_str().and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok()) {
                    let md = &p["metadata"];
                    let frame = Frame {
                        jpeg: Bytes::from(jpeg),
                        width: md["deviceWidth"].as_f64().unwrap_or(0.0).round() as u32,
                        height: md["deviceHeight"].as_f64().unwrap_or(0.0).round() as u32,
                    };
                    tab.frame.send_replace(Some(Arc::new(frame)));
                }
                // Chrome sends the next frame once this one is acknowledged: pace it.
                let wait = {
                    let mut last = tab.last_frame.lock();
                    let since = last.elapsed();
                    *last = std::time::Instant::now();
                    FRAME_INTERVAL.saturating_sub(since)
                };
                let (cdp, session) = (tab.cdp.clone(), tab.session.clone());
                tokio::spawn(async move {
                    if !wait.is_zero() {
                        tokio::time::sleep(wait).await;
                    }
                    cdp.send("Page.screencastFrameAck", json!({ "sessionId": session_id }), Some(&session));
                });
            }
            "Page.frameStartedLoading" if main(p["frameId"].as_str()) => {
                tab.update(|st| {
                    let c = !st.loading;
                    st.loading = true;
                    c
                });
            }
            "Page.frameStoppedLoading" if main(p["frameId"].as_str()) => {
                tab.update(|st| {
                    let c = st.loading;
                    st.loading = false;
                    c
                });
                let t = tab.clone();
                tokio::spawn(async move { t.refresh_history().await });
            }
            "Page.loadEventFired" => {
                let (t, c) = (tab.clone(), on_change.clone());
                tokio::spawn(async move {
                    if t.refresh().await {
                        c();
                    }
                });
            }
            "Page.frameNavigated" if p.pointer("/frame/parentId").is_none() => {
                let url = p.pointer("/frame/url").and_then(Value::as_str).unwrap_or_default().to_string();
                tab.update(|st| {
                    st.url = url;
                    st.crashed = false;
                    true
                });
                // A new document: the world of the old one is gone.
                if let Ok(mut w) = tab.world.try_lock() {
                    *w = None;
                }
                let t = tab.clone();
                tokio::spawn(async move { t.refresh_history().await });
            }
            "Page.navigatedWithinDocument" if main(p["frameId"].as_str()) => {
                let url = p["url"].as_str().unwrap_or_default().to_string();
                tab.update(|st| {
                    let c = st.url != url;
                    st.url = url;
                    c
                });
                let t = tab.clone();
                tokio::spawn(async move { t.refresh_history().await });
            }
            "Page.javascriptDialogOpening" => {
                let d = Dialog {
                    kind: p["type"].as_str().unwrap_or("alert").to_string(),
                    message: crate::platform::truncate_chars(p["message"].as_str().unwrap_or_default(), 2000),
                    default_prompt: p["defaultPrompt"].as_str().unwrap_or_default().to_string(),
                };
                tab.update(|st| {
                    st.dialog = Some(d);
                    true
                });
            }
            "Page.javascriptDialogClosed" => {
                tab.update(|st| st.dialog.take().is_some());
            }
            "Fetch.requestPaused" => {
                // Only requests to Workbench's own addresses are paused (`blocked`): never let them out.
                let id = p["requestId"].as_str().unwrap_or_default().to_string();
                tab.cdp.send("Fetch.failRequest", json!({ "requestId": id, "errorReason": "BlockedByClient" }), Some(&tab.session));
            }
            "Inspector.targetCrashed" => {
                tab.update(|st| {
                    st.crashed = true;
                    st.loading = false;
                    true
                });
            }
            _ => {}
        }
        let now = *tab.changed.borrow();
        if now != seen {
            seen = now;
            on_change();
        }
    }
}

/// Keep the title current while someone watches the page or used it lately.
async fn run_titles(tab: Arc<Tab>, on_change: Arc<dyn Fn() + Send + Sync>) {
    const RECENT: i64 = 5 * 60 * 1000;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if tab.closed.load(Ordering::Relaxed) {
            return;
        }
        let recent = crate::util::now_ms() - tab.st.lock().active_at < RECENT;
        if (tab.viewers() > 0 || recent) && tab.refresh().await {
            on_change();
        }
    }
}

async fn run_input(tab: Arc<Tab>, mut rx: mpsc::UnboundedReceiver<Input>) {
    let mut queue: Vec<Input> = Vec::new();
    while let Some(first) = rx.recv().await {
        queue.push(first);
        while let Ok(more) = rx.try_recv() {
            queue.push(more);
        }
        // Of moves the page has not seen yet, only the last of a run matters.
        let is_move = |x: &Input| matches!(x, Input::Mouse { kind, .. } if kind == "mouseMoved");
        let mut batch = std::mem::take(&mut queue).into_iter().peekable();
        while let Some(input) = batch.next() {
            if is_move(&input) && batch.peek().is_some_and(is_move) {
                continue;
            }
            if tab.closed.load(Ordering::Relaxed) {
                return;
            }
            let _ = dispatch_input(&tab, input).await;
        }
    }
}

async fn dispatch_input(tab: &Tab, input: Input) -> Result<(), String> {
    match input {
        Input::Mouse { kind, x, y, button, buttons, click_count, modifiers, delta_x, delta_y } => {
            if !matches!(kind.as_str(), "mousePressed" | "mouseReleased" | "mouseMoved" | "mouseWheel") {
                return Ok(());
            }
            let button = match button.as_deref() {
                Some(b @ ("left" | "middle" | "right" | "back" | "forward")) => b,
                _ => "none",
            };
            let mut p = json!({
                "type": kind, "x": x, "y": y, "button": button, "buttons": buttons.unwrap_or(0),
                "clickCount": click_count.unwrap_or(0).min(3), "modifiers": modifiers.unwrap_or(0) & 15,
            });
            if kind == "mouseWheel" {
                p["deltaX"] = json!(delta_x.unwrap_or(0.0));
                p["deltaY"] = json!(delta_y.unwrap_or(0.0));
            }
            tab.input_call("Input.dispatchMouseEvent", p).await
        }
        Input::Key { kind, key, code, key_code, text, modifiers, location, auto_repeat } => {
            if !matches!(kind.as_str(), "keyDown" | "keyUp" | "rawKeyDown" | "char") || key.chars().count() > 32 || code.len() > 32 {
                return Ok(());
            }
            let mut p = json!({
                "type": kind, "key": key, "code": code, "windowsVirtualKeyCode": key_code.unwrap_or(0).min(255),
                "modifiers": modifiers.unwrap_or(0) & 15, "location": location.unwrap_or(0).min(3), "autoRepeat": auto_repeat.unwrap_or(false),
            });
            if let Some(t) = text.filter(|t| !t.is_empty() && t.chars().count() <= 4) {
                p["text"] = json!(t);
                p["unmodifiedText"] = json!(t);
            }
            tab.input_call("Input.dispatchKeyEvent", p).await
        }
        Input::Text { text } => {
            if text.is_empty() || text.len() > 256 * 1024 {
                return Ok(());
            }
            tab.input_call("Input.insertText", json!({ "text": text })).await
        }
    }
}
