//! Shared MCP tool definitions.
//!
//! Hosted Claude sessions get Workbench as an MCP server (`/mcp`, implemented by the
//! `platform` slice). Every slice contributes tools for its own domain through a
//! `pub fn mcp_tools() -> Vec<McpTool>` in its module; `all_tools()` gathers them.
//! A tool handler receives the calling session (`McpCtx`) and its JSON arguments.
//!
//! `call_api` lets a tool reuse any REST route in-process (no network, no auth
//! round-trip) when that is simpler than calling the slice's Rust functions.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use serde_json::Value;
use tower::ServiceExt;

use crate::app::AppState;
use crate::auth::{Caller, InternalCall};
use crate::error::ApiError;
use crate::util::os::support::Feature;

/// Who is calling a tool.
#[derive(Debug, Clone, Default)]
pub struct McpCtx {
    /// The Workbench terminal hosting the calling Claude session.
    pub terminal_id: Option<String>,
    /// That terminal's project, when it has one.
    pub project_id: Option<String>,
}

impl McpCtx {
    /// Whether the caller is a hosted session: an agent token (always bound to its
    /// terminal) or the master token naming a terminal (`X-Workbench-Terminal`).
    /// Sessions are confined to their own project.
    pub fn is_session(&self) -> bool {
        self.terminal_id.is_some()
    }

    /// The project a tool acts on: `requested` (the tool's `projectId`-style
    /// argument) or else the calling session's project.
    ///
    /// A session may only name its own project, so a prompt-injected agent cannot
    /// reach another project's GitLab, run configurations or terminals. Callers
    /// that are not a session (the master token without a terminal) may name any.
    pub fn project_for(&self, requested: Option<&str>) -> Result<String, ApiError> {
        let requested = requested.map(str::trim).filter(|p| !p.is_empty());
        match (requested, &self.project_id) {
            (Some(req), Some(own)) if self.is_session() && req != own => Err(ApiError::forbidden(format!(
                "this session belongs to project {own:?} and cannot act on project {req:?}"
            ))),
            (Some(req), None) if self.is_session() => Err(ApiError::forbidden(format!(
                "this session has no project and cannot act on project {req:?}"
            ))),
            (Some(req), _) => Ok(req.to_string()),
            (None, Some(own)) => Ok(own.clone()),
            (None, None) => Err(ApiError::bad_request(
                "this session has no project; pass projectId (a Workbench project id)",
            )),
        }
    }

    /// Whether the caller may see something that belongs to `project` (a terminal,
    /// a run): anything for non-session callers; for a session, only its own
    /// project's things.
    pub fn may_see_project(&self, project: Option<&str>) -> bool {
        !self.is_session() || (self.project_id.is_some() && self.project_id.as_deref() == project)
    }
}

/// What a tool returns. `Text` is shown to the model as-is; `Json` is pretty-printed; `Images` is
/// its text followed by pictures, each a PNG, which the model sees after the text. The Activity
/// record of a call is made from its arguments and its error, never from the pictures.
#[derive(Debug, Clone)]
pub enum ToolOutput {
    Text(String),
    Json(Value),
    Images { text: String, png: Vec<Vec<u8>> },
}

pub type ToolFuture = Pin<Box<dyn Future<Output = Result<ToolOutput, ApiError>> + Send>>;
pub type ToolHandler = Arc<dyn Fn(AppState, McpCtx, Value) -> ToolFuture + Send + Sync>;

#[derive(Clone)]
pub struct McpTool {
    /// `snake_case`, prefixed by domain: `git_…`, `gitlab_…`, `confluence_…`, `workbench_…`.
    pub name: String,
    pub description: String,
    /// JSON Schema of the arguments (`{"type":"object","properties":{…},"required":[…]}`).
    pub input_schema: Value,
    /// Tools that change remote state (post a comment, edit a page) set this so the
    /// UI can show what agents did.
    pub mutating: bool,
    /// Set by [`McpTool::acts`]: the tool does something for the user to see or hear and
    /// changes no remote state. It is advertised as neither read-only nor destructive.
    pub acts: bool,
    /// Set by [`McpTool::quiet`]: its successful calls are not recorded in the Activity
    /// view; its failures are.
    pub quiet: bool,
    pub handler: ToolHandler,
}

impl McpTool {
    /// The tool does something for the user to see or hear (it speaks, it plays a gesture)
    /// but changes no remote state: `readOnlyHint: false`, `destructiveHint: false`. A
    /// client that runs read-only calls side by side then runs these one after the other,
    /// in the order the agent made them.
    pub fn acts(mut self) -> Self {
        self.acts = true;
        self
    }

    /// For a tool an agent calls many times in a row with little to tell (a line said, a
    /// gesture played): a call that succeeds stays out of the Activity ring and emits no
    /// `mcp.call`, so it does not push everything else out of view. A call that fails is
    /// recorded like any other.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }
}

impl std::fmt::Debug for McpTool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpTool").field("name", &self.name).finish()
    }
}

/// Build a tool from an async closure. The value takes the optional traits as builder
/// calls: `tool(…).acts()`, `tool(…).quiet()`.
pub fn tool<F, Fut>(name: &str, description: &str, input_schema: Value, mutating: bool, f: F) -> McpTool
where
    F: Fn(AppState, McpCtx, Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<ToolOutput, ApiError>> + Send + 'static,
{
    McpTool {
        name: name.to_string(),
        description: description.to_string(),
        input_schema,
        mutating,
        acts: false,
        quiet: false,
        handler: Arc::new(move |s, c, v| Box::pin(f(s, c, v))),
    }
}

/// Every tool from every slice.
pub fn all_tools() -> Vec<McpTool> {
    let mut v = vec![];
    v.extend(crate::terminals::mcp_tools());
    v.extend(crate::files::mcp_tools());
    v.extend(crate::git::mcp_tools());
    v.extend(crate::gitlab::mcp_tools());
    v.extend(crate::github::mcp_tools());
    v.extend(crate::workspace::mcp_tools());
    v.extend(crate::atlassian::mcp_tools());
    v.extend(crate::apps::mcp_tools());
    v.extend(crate::devcontainer::mcp_tools());
    v.extend(crate::lsp::mcp_tools());
    v.extend(crate::debug::mcp_tools());
    v.extend(crate::data::mcp_tools());
    v.extend(crate::avatar::mcp_tools());
    v.extend(crate::browser::mcp_tools());
    v.extend(crate::platform::mcp_tools());
    v
}

/// Call a Workbench REST route in-process and return its JSON body.
/// Non-2xx responses become `ApiError` with the route's own status and message, and its
/// code when it is one of Workbench's own (`error::CODES`), else `upstream`.
pub async fn call_api(
    state: &AppState,
    method: Method,
    path: &str,
    body: Option<Value>,
    ctx: &McpCtx,
) -> Result<Value, ApiError> {
    let router = state.router().ok_or_else(|| ApiError::internal("router not ready"))?;
    let mut req = Request::builder().method(method).uri(path).header("host", "127.0.0.1");
    let body = match body {
        Some(v) => {
            req = req.header("content-type", "application/json");
            Body::from(serde_json::to_vec(&v)?)
        }
        None => Body::empty(),
    };
    let mut req = req.body(body).map_err(|e| ApiError::internal(e.to_string()))?;
    req.extensions_mut().insert(InternalCall);
    req.extensions_mut().insert(Caller::Internal { terminal_id: ctx.terminal_id.clone() });
    let resp = router.oneshot(req).await.map_err(|e| ApiError::internal(e.to_string()))?;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 64 * 1024 * 1024)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let value: Value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    if status.is_success() {
        Ok(value)
    } else {
        Err(route_error(status, &value))
    }
}

/// A route's error answer as an `ApiError`: its status and message, and its code when it
/// is one of Workbench's own (`not_configured`, `unsupported_platform` with its `feature`…),
/// so the tool that called it can tell them apart; any other answer is `upstream`.
fn route_error(status: StatusCode, body: &Value) -> ApiError {
    let msg = body.pointer("/error/message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| body.to_string());
    let code = body.pointer("/error/code").and_then(Value::as_str).and_then(ApiError::own_code).unwrap_or("upstream");
    let feature = match code {
        "unsupported_platform" => {
            let named = body.pointer("/error/feature").and_then(Value::as_str);
            Feature::ALL.into_iter().map(Feature::key).find(|k| Some(*k) == named)
        }
        _ => None,
    };
    ApiError { feature, ..ApiError::new(status, code, msg) }
}

#[cfg(test)]
mod tests {
    use super::McpCtx;

    fn ctx(terminal: Option<&str>, project: Option<&str>) -> McpCtx {
        McpCtx { terminal_id: terminal.map(str::to_string), project_id: project.map(str::to_string) }
    }

    #[test]
    fn sessions_are_confined_to_their_project() {
        let agent = ctx(Some("t1"), Some("shop"));
        assert_eq!(agent.project_for(None).unwrap(), "shop");
        assert_eq!(agent.project_for(Some(" shop ")).unwrap(), "shop");
        assert_eq!(agent.project_for(Some("")).unwrap(), "shop");
        let err = agent.project_for(Some("other")).unwrap_err();
        assert_eq!(err.code, "forbidden");
        assert!(agent.may_see_project(Some("shop")));
        assert!(!agent.may_see_project(Some("other")));
        assert!(!agent.may_see_project(None));

        // A session without a project can neither pick one nor see others' things.
        let loose = ctx(Some("t2"), None);
        assert_eq!(loose.project_for(Some("shop")).unwrap_err().code, "forbidden");
        assert_eq!(loose.project_for(None).unwrap_err().code, "bad_request");
        assert!(!loose.may_see_project(None));
    }

    #[test]
    fn non_session_callers_may_name_any_project() {
        let master = ctx(None, Some("shop"));
        assert_eq!(master.project_for(None).unwrap(), "shop");
        assert_eq!(master.project_for(Some("other")).unwrap(), "other");
        assert!(master.may_see_project(Some("other")) && master.may_see_project(None));
        assert_eq!(McpCtx::default().project_for(None).unwrap_err().code, "bad_request");
        assert_eq!(McpCtx::default().project_for(Some("shop")).unwrap(), "shop");
    }

    /// A route's own code reaches the tool (setup help stays setup help), with the
    /// `feature` of an `unsupported_platform`; anything else is `upstream`.
    #[test]
    fn route_errors_keep_workbench_codes() {
        use super::route_error;
        use axum::http::StatusCode;
        use serde_json::json;

        let body = |code: &str| json!({ "error": { "code": code, "message": "m", "feature": "devcontainer" } });
        let e = route_error(StatusCode::NOT_IMPLEMENTED, &body("unsupported_platform"));
        assert_eq!((e.status, e.code, e.feature, e.message.as_str()), (StatusCode::NOT_IMPLEMENTED, "unsupported_platform", Some("devcontainer"), "m"));
        let e = route_error(StatusCode::NOT_IMPLEMENTED, &json!({ "error": { "code": "unsupported_platform", "message": "m", "feature": "teleport" } }));
        assert_eq!((e.code, e.feature), ("unsupported_platform", None), "only features Workbench knows");
        for code in ["not_configured", "unsafe_repository", "not_found", "conflict", "port_in_use"] {
            let e = route_error(StatusCode::CONFLICT, &body(code));
            assert_eq!((e.code, e.feature), (code, None));
        }
        let e = route_error(StatusCode::IM_A_TEAPOT, &body("teapot"));
        assert_eq!((e.status, e.code, e.message.as_str()), (StatusCode::IM_A_TEAPOT, "upstream", "m"));
        let e = route_error(StatusCode::BAD_GATEWAY, &json!("plain text"));
        assert_eq!((e.code, e.message.as_str()), ("upstream", "\"plain text\""));
    }

    /// Through the router: a route without its integration set up answers `not_configured`,
    /// and so does the tool that calls it.
    #[tokio::test]
    async fn call_api_passes_on_not_configured() {
        let t = crate::platform::testutil::app().await;
        let e = super::call_api(&t.state, axum::http::Method::GET, "/api/confluence/spaces", None, &McpCtx::default()).await.unwrap_err();
        assert_eq!((e.status.as_u16(), e.code), (412, "not_configured"), "{e}");
        let e = super::call_api(&t.state, axum::http::Method::GET, "/api/projects/nope/github/summary", None, &McpCtx::default()).await.unwrap_err();
        assert_eq!((e.status.as_u16(), e.code), (404, "not_found"), "{e}");
    }
}
