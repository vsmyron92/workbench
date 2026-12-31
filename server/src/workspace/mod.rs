//! Workspace slice: deliverable cards.
//!
//! Every project, plus a global `home` scope, has cards. A card is a folder of files
//! with ordered steps (tabs): HTML reports, Markdown, image galleries, 3D comparison
//! manifests, PDFs, audio and video. Agents create cards and register their outputs
//! through MCP tools; the UI shows a home grid of cards and a panel per card.
//!
//! * `model`: the `workspace.json` registry, read leniently, written back in its
//!   own key order; dates, names and step kinds.
//! * `store`: scopes, registries (compare-and-swap writes) and card files on disk.
//! * `routes`: the REST handlers under `/api/workspace/**`.
//! * `view`: the sandboxed server for card files, `/view/{grant}/**`.
//! * `tools`: the `workspace_*` MCP tools.
//! * `trash`: deleted cards, restorable until purged.
//! * `examples`: the sample cards a first start puts into Home.
//! * `watch`: turns outside changes to registries and card folders into events.

mod examples;
mod model;
mod routes;
mod store;
mod tools;
mod trash;
mod view;
mod watch;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::PathBuf;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use serde_json::json;

use crate::app::AppState;
use crate::error::{ApiError, ApiResult};
use crate::mcp::McpTool;

/// Markdown and text saved through `…/content`.
const MAX_CONTENT_BODY: usize = 8 * 1024 * 1024;

#[derive(Default)]
pub struct WorkspaceState {
    /// Capability URLs for card folders (`store::card_out`, `routes::grant`).
    grants: view::Grants,
    /// Serializes Workbench's own registry and content writes. Writers outside
    /// Workbench are handled by the compare-and-swap in `store`.
    write_lock: tokio::sync::Mutex<()>,
    /// Report file → its first local image, keyed by the file's (mtime, size).
    thumbs: parking_lot::Mutex<HashMap<PathBuf, ((i64, u64), Option<String>)>>,
    watcher: watch::Watcher,
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/workspace/scopes", get(routes::scopes))
        .route("/api/workspace/cards", get(routes::all_cards))
        .route("/api/workspace/{scope}/cards", get(routes::list_cards).post(routes::create))
        .route("/api/workspace/{scope}/cards/{id}", get(routes::get_card).patch(routes::patch).delete(routes::delete))
        .route("/api/workspace/{scope}/cards/{id}/steps", post(routes::add_step))
        .route("/api/workspace/{scope}/cards/{id}/steps/{index}", axum::routing::patch(routes::patch_step).delete(routes::delete_step))
        .route("/api/workspace/{scope}/cards/{id}/files", get(routes::files))
        .route(
            "/api/workspace/{scope}/cards/{id}/content",
            get(routes::read_content).put(routes::write_content).layer(DefaultBodyLimit::max(MAX_CONTENT_BODY)),
        )
        .route("/api/workspace/{scope}/cards/{id}/upload", post(routes::upload).layer(DefaultBodyLimit::disable()))
        .route("/api/workspace/{scope}/cards/{id}/grant", post(routes::grant))
        .route("/api/workspace/{scope}/reset", post(routes::reset))
        .route("/api/workspace/{scope}/trash", get(routes::trash_list).delete(routes::trash_empty))
        .route("/api/workspace/{scope}/trash/{item}", axum::routing::delete(routes::trash_delete))
        .route("/api/workspace/{scope}/trash/{item}/restore", post(routes::trash_restore))
        .route("/view", get(view::view_root))
        .route("/view/", get(view::view_root))
        .route("/view/{grant}", get(view::view_root))
        .route("/view/{grant}/", get(view::view_root))
        .route("/view/{grant}/{*path}", get(view::view))
}

/// Put the example cards into Home and the Sandbox on a first start, give older scopes the
/// shared report files added since, then start the watcher.
pub async fn start(state: &AppState) {
    for id in [store::HOME, store::SANDBOX] {
        let _w = state.workspace.write_lock.lock().await;
        let st = state.clone();
        match blocking(move || examples::seed(&store::scope(&st, id)?)).await {
            Ok(0) => {}
            Ok(n) => tracing::info!("workspace: added {n} example cards to {id}"),
            Err(e) => tracing::warn!("workspace: could not add the example cards to {id}: {}", e.message),
        }
    }
    // Scopes from earlier releases get the shared report files added since (Chart.js).
    let st = state.clone();
    let _ = tokio::task::spawn_blocking(move || store::top_up_all(&st)).await;
    watch::start(state).await;
}

pub fn mcp_tools() -> Vec<McpTool> {
    tools::tools()
}

/// Run disk work on the blocking pool.
async fn blocking<T, F>(f: F) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> ApiResult<T> + Send + 'static,
{
    tokio::task::spawn_blocking(f).await.map_err(|e| ApiError::internal(format!("background task failed: {e}")))?
}

/// `workspace.trash {scope}`: a card went to the trash, came back, or was purged.
fn emit_trash(state: &AppState, scope: &str, project: Option<&str>) {
    state.events.emit("workspace.trash", project, json!({ "scope": scope }));
}

/// `workspace.changed {scope, cardId?}`; without a card, the whole scope may have changed.
fn emit_changed(state: &AppState, scope: &str, project: Option<&str>, card: Option<&str>) {
    let mut data = json!({ "scope": scope });
    if let Some(id) = card {
        data["cardId"] = json!(id);
    }
    state.events.emit("workspace.changed", project, data);
}
