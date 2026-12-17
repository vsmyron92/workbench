//! MCP tools: `browser_open`, `browser_tabs`, `browser_navigate`, `browser_read`,
//! `browser_screenshot`, `browser_act`, `browser_fill`, `browser_close`.
//!
//! A session sees and uses only the pages of its own project (`McpCtx::may_see_project`); every
//! call is shown on the page's panel ("used by <session> · clicked e12"). The browser holds the
//! sign-ins Settings › Browser gives it, so `browser_act` is `mutating`: a click can post, buy or
//! delete with the user's accounts.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::autofill;
use super::tab::{Action, ReadOpts, STALE, Tab};
use super::{OpenedBy, session_title};
use crate::app::AppState;
use crate::error::ApiError;
use crate::mcp::{self, McpCtx, McpTool, ToolOutput};

const LOAD_WAIT: Duration = Duration::from_secs(15);

pub fn tools() -> Vec<McpTool> {
    let tab_prop = json!({ "type": "string", "description": "The page's id (from browser_open or browser_tabs)." });
    vec![
        mcp::tool(
            "browser_open",
            "Open a web page in Workbench's browser, as a tab next to this session that the user sees live and can use too. \
             Any site works, also those that refuse to be framed (GitHub, GitLab, Google, MDN…), and loopback dev servers. \
             The browser has the sign-ins the user gave it in Settings › Browser (possibly their own Chrome's), so pages \
             may show their accounts. Waits for the page to load and answers its id; then read it with browser_read and \
             use it with browser_act. `background: true` opens it without showing it.",
            json!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "http(s) URL; a bare host such as example.com/x gets https:// (localhost gets http://)." },
                    "background": { "type": "boolean", "description": "Open without showing it to the user (default false)." },
                    "projectId": { "type": "string", "description": "Only for callers that are not a session: the project the page belongs to." }
                },
                "required": ["url"],
                "additionalProperties": false
            }),
            false,
            open,
        )
        .acts(),
        mcp::tool(
            "browser_tabs",
            "List the pages open in Workbench's browser for this project: id, URL, title, whether it is loading, who opened \
             it, whether the user is looking at it (viewers) and an open JavaScript dialog.",
            json!({ "type": "object", "properties": {}, "additionalProperties": false }),
            false,
            tabs,
        ),
        mcp::tool(
            "browser_navigate",
            "Go to another URL in a page of Workbench's browser, or back, forward, reload or stop. Waits for the page to load.",
            json!({
                "type": "object",
                "properties": {
                    "tab": tab_prop,
                    "url": { "type": "string", "description": "The URL to load." },
                    "action": { "type": "string", "enum": ["back", "forward", "reload", "stop"] }
                },
                "required": ["tab"],
                "additionalProperties": false
            }),
            false,
            navigate,
        )
        .acts(),
        mcp::tool(
            "browser_read",
            "Read a page of Workbench's browser as text. By default every link, button, field and other control is shown \
             inline and numbered, e.g. [e12 button \"Sign in\"], [e13 link \"Docs\" → /docs], [e14 textbox \"Search\" = \"rust\"]: \
             pass those refs to browser_act. Numbers belong to this reading: after the page changes, read it again. \
             `mode: \"text\"` gives the plain text without numbers. Long pages come in parts: pass the `offset` the answer \
             names for the next one. `selector` (CSS) reads only part of the page. Frames inside the page are not read.",
            json!({
                "type": "object",
                "properties": {
                    "tab": tab_prop,
                    "mode": { "type": "string", "enum": ["elements", "text"], "description": "Default elements." },
                    "selector": { "type": "string", "description": "CSS selector of the part to read (default the whole page)." },
                    "offset": { "type": "integer", "minimum": 0, "description": "Character offset to continue from." },
                    "maxChars": { "type": "integer", "minimum": 1000, "maximum": 60000, "description": "Default 12000." },
                    "images": { "type": "boolean", "description": "Also list images by their alt text (default false)." }
                },
                "required": ["tab"],
                "additionalProperties": false
            }),
            false,
            read,
        ),
        mcp::tool(
            "browser_screenshot",
            "A picture (PNG) of a page of Workbench's browser: what is in view, or the whole page (`fullPage`, at most 8000 px \
             tall). One pixel of the picture is one CSS pixel, so x and y read from it can be passed to browser_act.",
            json!({
                "type": "object",
                "properties": { "tab": tab_prop, "fullPage": { "type": "boolean" } },
                "required": ["tab"],
                "additionalProperties": false
            }),
            false,
            screenshot,
        ),
        mcp::tool(
            "browser_act",
            "Use a page of Workbench's browser like a person: the user sees it happen. Actions: `click`, `doubleClick`, \
             `rightClick`, `hover` (ref, or x and y from a screenshot); `type` (text into ref, replacing what it holds unless \
             replace is false; without ref into the focused element; `submit: true` presses Enter after); `press` (key: \
             Enter, Tab, Escape, ArrowDown, Control+A…; `times`); `select` (value or option text of a <select> ref); \
             `scroll` (direction up/down/left/right, amount in px; or ref to scroll it into view); `dialog` (accept \
             true/false, text for a prompt) for an alert, confirm or prompt the page opened; `wait` (text to appear, or the \
             load to finish; seconds, at most 30). Answers what happened and where the page is now. The browser may be \
             signed in to the user's accounts: do only what the user asked for.",
            json!({
                "type": "object",
                "properties": {
                    "tab": tab_prop,
                    "action": { "type": "string", "enum": ["click", "doubleClick", "rightClick", "hover", "type", "press", "select", "scroll", "dialog", "wait"] },
                    "ref": { "type": "string", "description": "An element number from browser_read, e.g. e12." },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "text": { "type": "string" },
                    "key": { "type": "string" },
                    "value": { "type": "string" },
                    "replace": { "type": "boolean" },
                    "submit": { "type": "boolean" },
                    "direction": { "type": "string", "enum": ["up", "down", "left", "right"] },
                    "amount": { "type": "number" },
                    "accept": { "type": "boolean" },
                    "seconds": { "type": "number" },
                    "times": { "type": "integer", "minimum": 1, "maximum": 50 }
                },
                "required": ["tab", "action"],
                "additionalProperties": false
            }),
            true,
            act,
        ),
        mcp::tool(
            "browser_fill",
            "Fill the user's saved login (username and password) or saved address from their Chrome into the page's form, \
             without you seeing the password: for signing in where the browser is not signed in yet. `what: \"login\"` \
             fills a login saved for the page's own site (`username` picks one when there are several); \
             `what: \"address\"` fills name, email, phone and address fields (`address`: part of its label). Focus a field \
             of the form first (browser_act click) when the page has several forms. Unless the user let agents fill \
             freely, Workbench asks them in the page and they choose which one: the call waits up to 2 minutes for their \
             answer; a refusal is final. Then submit with browser_act. A filled password reads as •••• and cannot be \
             copied. Only when the user turned on filling from Chrome (Settings › Browser).",
            json!({
                "type": "object",
                "properties": {
                    "tab": tab_prop,
                    "what": { "type": "string", "enum": ["login", "address"] },
                    "username": { "type": "string", "description": "login: the saved username to fill, when several are saved for the site." },
                    "address": { "type": "string", "description": "address: a part of the saved address's label (a name, a street)." }
                },
                "required": ["tab", "what"],
                "additionalProperties": false
            }),
            true,
            fill,
        ),
        mcp::tool(
            "browser_close",
            "Close a page of Workbench's browser (its tab goes away for the user too).",
            json!({ "type": "object", "properties": { "tab": tab_prop }, "required": ["tab"], "additionalProperties": false }),
            false,
            close,
        )
        .acts(),
    ]
}

fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// The page `tab` names, when the caller may use it.
fn page(state: &AppState, ctx: &McpCtx, args: &Value) -> Result<Arc<Tab>, ApiError> {
    let id = str_arg(args, "tab").ok_or_else(|| ApiError::bad_request("tab is required (a page id from browser_open or browser_tabs)"))?;
    match state.browser.tab(id) {
        Some(t) if ctx.may_see_project(t.project_id.as_deref()) => Ok(t),
        _ => Err(ApiError::not_found(format!("no page {id} is open for this session's project; browser_tabs lists them"))),
    }
}

fn note(state: &AppState, ctx: &McpCtx, tab: &Tab, action: &str) {
    tab.note_agent(ctx.terminal_id.as_deref(), session_title(state, ctx.terminal_id.as_deref()), action);
}

/// "“Title” — https://…" and what else the user should know of the page now.
fn where_now(tab: &Tab) -> String {
    let i = tab.info();
    let mut s = if i.title.is_empty() { i.url.clone() } else { format!("“{}” — {}", i.title, i.url) };
    if i.loading {
        s.push_str(" (still loading)");
    }
    if let Some(e) = &i.error {
        s.push_str(&format!(". Chrome could not load it: {e}"));
    }
    if i.crashed {
        s.push_str(". The page crashed: reload it with browser_navigate");
    }
    if let Some(d) = &i.dialog {
        s.push_str(&format!(". The page opened a {} dialog: “{}”; answer it with browser_act action dialog", d.kind, d.message));
    }
    s
}

async fn open(state: AppState, ctx: McpCtx, args: Value) -> Result<ToolOutput, ApiError> {
    let url = str_arg(&args, "url").ok_or_else(|| ApiError::bad_request("url is required"))?;
    let project = match str_arg(&args, "projectId") {
        Some(p) => Some(ctx.project_for(Some(p))?),
        None => ctx.project_id.clone(),
    };
    let opened_by = match &ctx.terminal_id {
        Some(t) => OpenedBy::Agent { terminal_id: t.clone(), title: session_title(&state, Some(t)) },
        None => OpenedBy::User,
    };
    let tab = state.browser.open(&state, url, project, opened_by).await?;
    note(&state, &ctx, &tab, "opened");
    let background = args.get("background").and_then(Value::as_bool).unwrap_or(false);
    if !background {
        super::ui_open(&state, &tab);
    }
    tab.settle(LOAD_WAIT).await;
    tab.refresh().await;
    Ok(ToolOutput::Text(format!(
        "Opened page {} {}: {}. Read it with browser_read {{\"tab\": \"{}\"}}.",
        tab.id,
        if background { "in the background" } else { "in Workbench beside this session" },
        where_now(&tab),
        tab.id
    )))
}

async fn tabs(state: AppState, ctx: McpCtx, _args: Value) -> Result<ToolOutput, ApiError> {
    let list: Vec<Value> = state
        .browser
        .tabs()
        .iter()
        .filter(|t| ctx.may_see_project(t.project_id.as_deref()))
        .map(|t| {
            let i = t.info();
            json!({
                "tab": i.id, "url": i.url, "title": i.title, "loading": i.loading, "openedBy": i.opened_by,
                "userLooking": i.viewers > 0, "dialog": i.dialog, "crashed": i.crashed, "lastAgent": i.agent,
            })
        })
        .collect();
    Ok(ToolOutput::Json(json!({ "count": list.len(), "pages": list })))
}

async fn navigate(state: AppState, ctx: McpCtx, args: Value) -> Result<ToolOutput, ApiError> {
    let tab = page(&state, &ctx, &args)?;
    let url = str_arg(&args, "url");
    let action = str_arg(&args, "action");
    note(&state, &ctx, &tab, url.map_or_else(|| action.unwrap_or("navigated").to_string(), |_| "navigated".into()).as_str());
    super::routes::nav(&state, &tab, url, action).await?;
    tokio::time::sleep(Duration::from_millis(200)).await;
    tab.settle(LOAD_WAIT).await;
    tab.refresh().await;
    Ok(ToolOutput::Text(format!("Page {} is at {}.", tab.id, where_now(&tab))))
}

async fn read(state: AppState, ctx: McpCtx, args: Value) -> Result<ToolOutput, ApiError> {
    let tab = page(&state, &ctx, &args)?;
    note(&state, &ctx, &tab, "read");
    if let Some(d) = tab.info().dialog {
        return Ok(ToolOutput::Text(format!(
            "Page {} shows a {} dialog: “{}”. The page cannot be read while it is open: answer it with browser_act action dialog.",
            tab.id, d.kind, d.message
        )));
    }
    let opts = ReadOpts {
        plain: str_arg(&args, "mode") == Some("text"),
        selector: str_arg(&args, "selector").map(str::to_string),
        offset: args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize,
        max: args.get("maxChars").and_then(Value::as_u64).unwrap_or(12000).clamp(1000, 60000) as usize,
        images: args.get("images").and_then(Value::as_bool).unwrap_or(false),
    };
    let v = tab.read(&opts).await.map_err(ApiError::bad_request)?;
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    let mut head = format!(
        "Page {}: “{}” — {}\nScrolled to {} of {} px (the view is {} px tall).",
        tab.id,
        v["title"].as_str().unwrap_or(""),
        v["url"].as_str().unwrap_or(""),
        n("scrollY"),
        n("scrollHeight"),
        n("viewportHeight")
    );
    if !opts.plain {
        head.push_str(&format!(" {} elements numbered.", n("refs")));
    }
    let text = v["text"].as_str().unwrap_or("");
    let tail = match v["next"].as_u64() {
        Some(next) => format!(
            "\n--- characters {}–{next} of {}; continue with browser_read {{\"tab\": \"{}\", \"offset\": {next}}} ---",
            n("offset"),
            n("total"),
            tab.id
        ),
        None if n("offset") > 0 => format!("\n--- end of the page ({} characters) ---", n("total")),
        None => String::new(),
    };
    Ok(ToolOutput::Text(format!("{head}\n---\n{}{tail}", if text.is_empty() { "(no text)" } else { text })))
}

async fn screenshot(state: AppState, ctx: McpCtx, args: Value) -> Result<ToolOutput, ApiError> {
    let tab = page(&state, &ctx, &args)?;
    note(&state, &ctx, &tab, "took a screenshot");
    let full = args.get("fullPage").and_then(Value::as_bool).unwrap_or(false);
    let png = tab.screenshot(full).await.map_err(|e| ApiError::upstream(format!("screenshot: {e}")))?;
    let v = tab.view();
    Ok(ToolOutput::Images {
        text: format!(
            "Page {} ({}), {}; the view is {}×{} CSS px.",
            tab.id,
            where_now(&tab),
            if full { "the whole page" } else { "what is in view" },
            v.width,
            v.height
        ),
        png: vec![png],
    })
}

async fn act(state: AppState, ctx: McpCtx, args: Value) -> Result<ToolOutput, ApiError> {
    let tab = page(&state, &ctx, &args)?;
    let a: Action = serde_json::from_value(args.clone()).map_err(|e| ApiError::bad_request(format!("invalid action: {e}")))?;
    let label = match (&a.r#ref, a.action.as_str()) {
        (Some(r), act) => format!("{act} {r}"),
        (None, act) => act.to_string(),
    };
    note(&state, &ctx, &tab, &label);
    let before = tab.info().url;
    let done = tab.act(&a).await.map_err(|e| if e == STALE { ApiError::conflict(e) } else { ApiError::bad_request(e) })?;
    if !matches!(a.action.as_str(), "wait" | "hover") {
        tab.settle_after(Duration::from_secs(10)).await;
    }
    let now = tab.info();
    let moved = if now.url != before { " It went to another page: read it again for new element numbers." } else { "" };
    Ok(ToolOutput::Text(format!("{done}{moved} Now: {}.", where_now(&tab))))
}

async fn fill(state: AppState, ctx: McpCtx, args: Value) -> Result<ToolOutput, ApiError> {
    let tab = page(&state, &ctx, &args)?;
    let what = str_arg(&args, "what").unwrap_or_default();
    let text = autofill::agent_fill(&state, &ctx, &tab, what, str_arg(&args, "username"), str_arg(&args, "address")).await?;
    tab.settle_after(Duration::from_secs(3)).await;
    Ok(ToolOutput::Text(format!("{text} Now: {}", where_now(&tab))))
}

async fn close(state: AppState, ctx: McpCtx, args: Value) -> Result<ToolOutput, ApiError> {
    let tab = page(&state, &ctx, &args)?;
    state.browser.close(&state, &tab.id, "closed").await?;
    Ok(ToolOutput::Text(format!("Closed page {}.", tab.id)))
}
