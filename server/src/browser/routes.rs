//! `/api/browser/**`: the status, the pages, and the socket a panel draws a page through.
//!
//! Devices only: in-process callers get 403 (agents use the MCP tools, which act through the same
//! state with the session's confinement), and agent tokens are not valid under `/api` at all.
//!
//! The socket (`GET /api/browser/tabs/{id}/ws`) sends the page's state as JSON text
//! (`{t: "state", tab}`, `{t: "frame", width, height}` before a picture of another size,
//! `{t: "clipboard", text}`, `{t: "error", message}`, `{t: "closed"}`) and each screencast picture
//! as one binary message (JPEG). It takes `{t: "view", width, height, dpr, mobile}`,
//! `{t: "mouse" | "key" | "text", …}` (see `tab::Input`), `{t: "nav", action, url?}`,
//! `{t: "copy"}` and `{t: "dialog", accept, text?}`.
//!
//! Filling from Chrome (`autofill`): `GET …/tabs/{id}/fill` is the page's key menu (the logins
//! saved for its site and the addresses, ids and labels only), `GET /api/browser/logins?q=`
//! searches every saved login, `POST …/tabs/{id}/fill {login | address, origin?}` fills one in, and
//! `{ask, login | address}` or `{ask, deny: true}` answers an agent's request. Passwords never
//! come here: the server decrypts one and puts it into the page itself.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};

use super::autofill::{self, Pick};
use super::tab::{Input, Tab, TabInfo, View};
use super::{OpenedBy, check_url};
use crate::app::AppState;
use crate::auth::{self, Caller};
use crate::error::{ApiError, ApiResult};

const SEND_TIMEOUT: Duration = Duration::from_secs(15);

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/browser", get(status))
        .route("/api/browser/stop", post(stop))
        .route("/api/browser/tabs", get(list).post(open))
        .route("/api/browser/tabs/{id}", get(one).delete(close))
        .route("/api/browser/tabs/{id}/navigate", post(navigate))
        .route("/api/browser/tabs/{id}/ws", get(ws))
        .route("/api/browser/tabs/{id}/fill", get(fill_menu).post(fill))
        .route("/api/browser/logins", get(logins))
        .route("/api/browser/autofill", get(autofill_summary))
}

fn devices_only(caller: &Option<Extension<Caller>>) -> ApiResult<()> {
    if matches!(caller.as_ref().map(|c| &c.0), Some(Caller::Internal { .. })) {
        return Err(ApiError::forbidden("agents use the browser_* tools"));
    }
    Ok(())
}

fn tab_or_404(state: &AppState, id: &str) -> ApiResult<Arc<Tab>> {
    state.browser.tab(id).ok_or_else(|| ApiError::not_found(format!("no page {id} is open")))
}

async fn status(State(state): State<AppState>, caller: Option<Extension<Caller>>) -> ApiResult<Json<Value>> {
    devices_only(&caller)?;
    Ok(Json(state.browser.status(&state)))
}

async fn stop(State(state): State<AppState>, caller: Option<Extension<Caller>>) -> ApiResult<Json<Value>> {
    devices_only(&caller)?;
    state.browser.stop(&state, "stopped").await;
    Ok(Json(json!({ "ok": true })))
}

async fn list(State(state): State<AppState>, caller: Option<Extension<Caller>>) -> ApiResult<Json<Vec<TabInfo>>> {
    devices_only(&caller)?;
    Ok(Json(state.browser.list()))
}

async fn one(State(state): State<AppState>, Path(id): Path<String>, caller: Option<Extension<Caller>>) -> ApiResult<Json<TabInfo>> {
    devices_only(&caller)?;
    Ok(Json(tab_or_404(&state, &id)?.info()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenBody {
    url: String,
    #[serde(default)]
    project_id: Option<String>,
}

async fn open(State(state): State<AppState>, caller: Option<Extension<Caller>>, Json(b): Json<OpenBody>) -> ApiResult<Json<TabInfo>> {
    devices_only(&caller)?;
    let project = match b.project_id.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => Some(state.projects.require(p)?.id.clone()),
        None => None,
    };
    let tab = state.browser.open(&state, &b.url, project, OpenedBy::User).await?;
    Ok(Json(tab.info()))
}

async fn close(State(state): State<AppState>, Path(id): Path<String>, caller: Option<Extension<Caller>>) -> ApiResult<Json<Value>> {
    devices_only(&caller)?;
    state.browser.close(&state, &id, "closed").await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct NavBody {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    action: Option<String>,
}

async fn navigate(State(state): State<AppState>, Path(id): Path<String>, caller: Option<Extension<Caller>>, Json(b): Json<NavBody>) -> ApiResult<Json<TabInfo>> {
    devices_only(&caller)?;
    let tab = tab_or_404(&state, &id)?;
    nav(&state, &tab, b.url.as_deref(), b.action.as_deref()).await?;
    Ok(Json(tab.info()))
}

/// Go to `url` or do `action` (back, forward, reload, stop).
pub async fn nav(state: &AppState, tab: &Tab, url: Option<&str>, action: Option<&str>) -> ApiResult<()> {
    tab.touch();
    match (url.map(str::trim).filter(|u| !u.is_empty()), action) {
        (Some(u), _) => {
            let u = check_url(state, u)?;
            // Chrome shows its own error page for a page that does not load; the tools report it.
            let _ = tab.go(&u).await;
            Ok(())
        }
        (None, Some(a)) => tab.nav(a).await.map_err(ApiError::bad_request),
        (None, None) => Err(ApiError::bad_request("give url or action (back, forward, reload, stop)")),
    }
}

// ---------------------------------------------------------------- filling from Chrome

async fn fill_menu(State(state): State<AppState>, Path(id): Path<String>, caller: Option<Extension<Caller>>) -> ApiResult<Json<Value>> {
    devices_only(&caller)?;
    let tab = tab_or_404(&state, &id)?;
    Ok(Json(autofill::menu(&state, &tab).await))
}

#[derive(Deserialize)]
struct LoginQuery {
    #[serde(default)]
    q: String,
}

async fn logins(State(state): State<AppState>, caller: Option<Extension<Caller>>, Query(q): Query<LoginQuery>) -> ApiResult<Json<Value>> {
    devices_only(&caller)?;
    Ok(Json(json!({ "logins": autofill::search(&state, &q.q).await? })))
}

async fn autofill_summary(State(state): State<AppState>, caller: Option<Extension<Caller>>) -> ApiResult<Json<Value>> {
    devices_only(&caller)?;
    Ok(Json(autofill::summary(&state).await))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FillBody {
    #[serde(default)]
    login: Option<String>,
    #[serde(default)]
    address: Option<String>,
    /// The page's origin the user chose for: nothing is filled if the page is elsewhere now.
    #[serde(default)]
    origin: Option<String>,
    /// An agent's request (`FillAsk::id`) this answers.
    #[serde(default)]
    ask: Option<String>,
    #[serde(default)]
    deny: bool,
}

async fn fill(State(state): State<AppState>, Path(id): Path<String>, caller: Option<Extension<Caller>>, Json(b): Json<FillBody>) -> ApiResult<Json<Value>> {
    devices_only(&caller)?;
    let tab = tab_or_404(&state, &id)?;
    tab.touch();
    let pick = match (&b.login, &b.address) {
        (Some(l), None) => Some(Pick::Login(l.clone())),
        (None, Some(a)) => Some(Pick::Address(a.clone())),
        (None, None) => None,
        _ => return Err(ApiError::bad_request("give login or address, not both")),
    };
    if let Some(ask_id) = &b.ask {
        let message = autofill::answer(&state, &tab, ask_id, pick, b.deny).await?;
        return Ok(Json(json!({ "ok": true, "message": message })));
    }
    let pick = pick.ok_or_else(|| ApiError::bad_request("give login or address"))?;
    let here = autofill::origin_of(&tab.info().url).ok_or_else(|| ApiError::bad_request("the page is not a web page"))?;
    let origin = b.origin.unwrap_or_else(|| here.clone());
    Ok(Json(json!({ "message": autofill::fill(&state, &tab, &origin, &pick).await? })))
}

// ---------------------------------------------------------------- the panel's socket

async fn ws(State(state): State<AppState>, Path(id): Path<String>, caller: Option<Extension<Caller>>, upgrade: WebSocketUpgrade) -> ApiResult<Response> {
    devices_only(&caller)?;
    let tab = tab_or_404(&state, &id)?;
    let session = state.auth.watch(caller.as_ref().map(|c| &c.0));
    Ok(upgrade.max_message_size(512 * 1024).on_upgrade(move |socket| run(state, tab, socket, session)))
}

async fn run(state: AppState, tab: Arc<Tab>, socket: WebSocket, mut session: auth::SessionWatch) {
    let (mut sink, mut stream) = socket.split();
    let mut frames = tab.frame.subscribe();
    let mut changes = tab.changed.subscribe();
    tab.add_viewer().await;
    let mut size = (0, 0);

    let state_msg = |tab: &Tab| Message::Text(json!({ "t": "state", "tab": tab.info() }).to_string().into());
    let mut ok = send(&mut sink, state_msg(&tab)).await;
    let first = frames.borrow_and_update().clone();
    if let (true, Some(f)) = (ok, first) {
        size = (f.width, f.height);
        ok = send(&mut sink, Message::Text(json!({ "t": "frame", "width": f.width, "height": f.height }).to_string().into())).await
            && send(&mut sink, Message::Binary(f.jpeg.clone())).await;
    }

    while ok {
        tokio::select! {
            _ = session.ended(&state.auth) => {
                let _ = sink.send(auth::session_ended_close()).await;
                break;
            }
            r = frames.changed() => {
                if r.is_err() {
                    break;
                }
                let f = frames.borrow_and_update().clone();
                if let Some(f) = f {
                    if (f.width, f.height) != size {
                        size = (f.width, f.height);
                        ok = send(&mut sink, Message::Text(json!({ "t": "frame", "width": f.width, "height": f.height }).to_string().into())).await;
                    }
                    ok = ok && send(&mut sink, Message::Binary(f.jpeg.clone())).await;
                }
            }
            r = changes.changed() => {
                if r.is_err() || tab.closed.load(std::sync::atomic::Ordering::Relaxed) {
                    let _ = send(&mut sink, Message::Text(json!({ "t": "closed" }).to_string().into())).await;
                    break;
                }
                ok = send(&mut sink, state_msg(&tab)).await;
            }
            msg = stream.next() => match msg {
                Some(Ok(Message::Text(t))) => {
                    if let Some(reply) = handle(&state, &tab, t.as_str()).await {
                        ok = send(&mut sink, Message::Text(reply.to_string().into())).await;
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
    tab.remove_viewer().await;
}

async fn send(sink: &mut futures::stream::SplitSink<WebSocket, Message>, m: Message) -> bool {
    matches!(tokio::time::timeout(SEND_TIMEOUT, sink.send(m)).await, Ok(Ok(())))
}

/// One message from the panel; the answer to send back, if any.
async fn handle(state: &AppState, tab: &Tab, text: &str) -> Option<Value> {
    let v: Value = serde_json::from_str(text).ok()?;
    let error = |m: String| Some(json!({ "t": "error", "message": m }));
    match v["t"].as_str()? {
        "mouse" | "key" | "text" => {
            if let Ok(input) = serde_json::from_value::<Input>(v) {
                tab.send_input(input);
            }
            None
        }
        "view" => {
            if let Ok(view) = serde_json::from_value::<View>(v) {
                tab.set_view(view).await;
            }
            None
        }
        "nav" => match nav(state, tab, v["url"].as_str(), v["action"].as_str()).await {
            Ok(()) => None,
            Err(e) => error(e.message),
        },
        "copy" => match tab.selection().await {
            Ok(text) => Some(json!({ "t": "clipboard", "text": text })),
            Err(e) => error(e),
        },
        "dialog" => match tab.answer_dialog(v["accept"].as_bool().unwrap_or(false), v["text"].as_str()).await {
            Ok(()) => None,
            Err(e) => error(e),
        },
        _ => None,
    }
}
