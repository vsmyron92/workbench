//! MCP tools: how agents hand deliverables to the user as Workspace cards.
//!
//! The descriptions double as the agents' authoring guide, so they say how a good
//! report is built, not only what each call does. Scopes are confined: a session
//! works in its own project's cards or in Home, never in another project's.

use std::path::PathBuf;

use base64::Engine;
use serde_json::{Value, json};

use super::model::{STATUSES, VIEWERS};
use super::routes::{self, PatchBody, StepBody};
use super::store::{self, CardOut, NewCard, StepOut};
use super::{blocking, emit_changed};
use crate::app::AppState;
use crate::error::{ApiError, ApiResult};
use crate::mcp::{McpCtx, McpTool, ToolOutput, tool};
use crate::util;

/// Files written through `workspace_write_file`, after decoding.
const MAX_WRITE_BYTES: usize = 20 * 1024 * 1024;

/// What cards are for (list and create).
const GUIDE: &str = "Workspace cards are how you hand deliverables to the user: reports, documents, image sets and 3D \
comparisons. Each card shows its files as tabs (\"steps\") in Workbench's Workspace, right next to the code. Keep one card \
per piece of work: put iterations (\"v2\", \"v3\") into the same card as new steps instead of making more cards, and list \
the cards first so you can reuse one that fits.";

/// How to build what goes into a card (create and add_step).
const AUTHORING: &str = "Authoring: HTML reports are shown sandboxed and must be self-contained. Refer to files by \
relative paths only; CDN scripts, web fonts and remote images are blocked, while inline or local CSS and JS work. For the \
standard look put data-wb-report=\"document\" on <html> and link ../_shared/report.css and ../_shared/report.js: that \
gives the dark report styling and click-to-zoom images, with the classes card, grid-2, grid-3, gallery, kpis/kpi (a \
<b> inside a kpi is its big number) and good/warn/bad. Give images alt text and loading=\"lazy\", and keep wide tables \
scrollable. Markdown steps use relative image paths. A folder of images is one step (the gallery viewer). A 3D comparison \
is a JSON manifest step with viewer compare3d; paths in it are relative to the manifest, and a single .glb step opens in \
the 3D viewer too. Manifest: {\"title\"?, \"tests\": [{\"id\", \"name\", \"kind\": \"lowpoly\"|\"highpoly\", \
\"defaultMode\"?: wire|solid|normals|pbr|albedo|normalMap|rough|metal, \"note\"?, \"input\"?: reference image, \
\"models\": [{\"file\": \"models/a.glb\", \"label\", \"note\"?, \"accent\"?, \"rotationY\"?, \"alias\"?}]}]}. \
Charts: load ../_shared/chart.umd.js (Chart.js 4) then ../_shared/report-charts.js (the report's dark look and a palette, \
wbPalette) and put each <canvas> in <div class=\"wb-chart\">; datasets that name no colour get the palette. \
Live data: in a card of a project, `await workbench.query(kind, params)` reads sessions, git.repos, ci.runs {limit?, \
provider?, branch?}, data.series, data.view {series, from?, to?, buckets?}, data.stats {series, from?, to?} (read-only, only \
this project). The user is asked once to Allow it per card; the promise waits for the answer and rejects with err.code \
denied | unavailable | busy | too_large | bad_request | failed | timeout, so always catch it and draw something useful anyway. \
Poll no faster than every 5 s. It does not exist in Home, the Sandbox or repository cards.";

const SCOPE_HELP: &str = "\"home\", \"wb-sandbox\" (throwaway experiments) or a project id. Default: this session's project, else home.";

pub fn tools() -> Vec<McpTool> {
    vec![
        tool(
            "workspace_list_cards",
            &format!(
                "{GUIDE} Lists the cards of a scope, pinned first, then the most recently touched. Archived cards (archived on \
                 purpose, or not touched for 7 days unless pinned) are left out unless includeArchived is true or a query is given. \
                 Each card comes with its folder and its steps."
            ),
            json!({
                "type": "object",
                "properties": {
                    "scope": { "type": "string", "description": SCOPE_HELP },
                    "query": { "type": "string", "description": "Text to look for in the title, description, category or id (case ignored)." },
                    "includeArchived": { "type": "boolean", "description": "Also list archived cards." }
                }
            }),
            false,
            |state, ctx, args| async move { list_cards(state, ctx, args).await },
        ),
        tool(
            "workspace_create_card",
            &format!(
                "Create a new Workspace card and its folder. Returns the cardId and the folder's absolute path. Write the \
                 deliverable's files into that folder (or use workspace_write_file when you cannot write there), then register \
                 every file the user should see with workspace_add_step, and show the card with workspace_open_card. {GUIDE} \
                 {AUTHORING}"
            ),
            json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short title, e.g. \"Q3 load report\"." },
                    "description": { "type": "string", "description": "One or two sentences on what the card holds." },
                    "category": { "type": "string", "description": "Free-form grouping, e.g. research, report, design, image-gen, analytics, dev." },
                    "scope": { "type": "string", "description": SCOPE_HELP }
                },
                "required": ["title", "description"]
            }),
            true,
            |state, ctx, args| async move { create_card(state, ctx, args).await },
        ),
        tool(
            "workspace_add_step",
            &format!(
                "Register a file or folder of a card as a step (a tab). Prefer a path relative to the card folder; an absolute \
                 path inside the card folder or inside your project works too, and project files outside the card are copied \
                 into it. Viewers: auto (the default) picks by extension and shows a folder as a gallery; or name one of html, \
                 markdown, image, gallery, compare3d, pdf, video, audio, text. The step may be registered before its file \
                 exists; the answer then says where to write it. {AUTHORING}"
            ),
            json!({
                "type": "object",
                "properties": {
                    "cardId": { "type": "string" },
                    "name": { "type": "string", "description": "Tab label, e.g. \"Summary\" or \"v2 · tighter layout\"." },
                    "path": { "type": "string", "description": "File or folder, relative to the card folder (e.g. report.html, shots)." },
                    "viewer": { "type": "string", "enum": VIEWERS, "description": "How to show it; auto by default." },
                    "scope": { "type": "string", "description": SCOPE_HELP }
                },
                "required": ["cardId", "name", "path"]
            }),
            true,
            |state, ctx, args| async move { add_step(state, ctx, args).await },
        ),
        tool(
            "workspace_update_card",
            "Change a card's status (active, done, archived), pin, title, description or category. Any update, even one with \
             no fields but cardId, marks the card as just touched, so call it after changing a card's files to move it to the \
             top of the list. Cards from a repository's own workspace/workspace.json (ids starting with repo:) accept only \
             status and pinned. Returns the card.",
            json!({
                "type": "object",
                "properties": {
                    "cardId": { "type": "string" },
                    "status": { "type": "string", "enum": STATUSES },
                    "pinned": { "type": "boolean" },
                    "title": { "type": "string" },
                    "description": { "type": "string" },
                    "category": { "type": "string" },
                    "scope": { "type": "string", "description": SCOPE_HELP }
                },
                "required": ["cardId"]
            }),
            true,
            |state, ctx, args| async move { update_card(state, ctx, args).await },
        ),
        tool(
            "workspace_write_file",
            "Write one file into a card's folder, for when you cannot write to that folder yourself. Folders on the way are \
             created and an existing file is replaced. Text is written as given (encoding utf8, the default); send binary files \
             such as images base64-encoded with encoding base64. Up to 20 MB. Register the file with workspace_add_step \
             afterwards if it is a new step.",
            json!({
                "type": "object",
                "properties": {
                    "cardId": { "type": "string" },
                    "path": { "type": "string", "description": "Relative to the card folder, e.g. report.html or img/chart.png." },
                    "content": { "type": "string" },
                    "encoding": { "type": "string", "enum": ["utf8", "base64"], "description": "How content is encoded; utf8 by default." },
                    "scope": { "type": "string", "description": SCOPE_HELP }
                },
                "required": ["cardId", "path", "content"]
            }),
            true,
            |state, ctx, args| async move { write_file(state, ctx, args).await },
        ),
        tool(
            "workspace_open_card",
            "Show a card to the user in Workbench, optionally at one of its steps. Call it once the deliverable is ready.",
            json!({
                "type": "object",
                "properties": {
                    "cardId": { "type": "string" },
                    "step": { "type": "integer", "minimum": 0, "description": "0-based index of the step to show." },
                    "scope": { "type": "string", "description": SCOPE_HELP }
                },
                "required": ["cardId"]
            }),
            false,
            |state, ctx, args| async move { open_card(state, ctx, args).await },
        ),
    ]
}

// ---------------------------------------------------------------- arguments

/// A string argument; absent and null are `None`, any other type is an error.
fn text_arg<'a>(args: &'a Value, key: &str) -> ApiResult<Option<&'a str>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(ApiError::bad_request(format!("{key} must be a string"))),
    }
}

/// A string argument that must be there and not blank (trimmed).
fn required<'a>(args: &'a Value, key: &str) -> ApiResult<&'a str> {
    text_arg(args, key)?.map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| ApiError::bad_request(format!("{key} is required")))
}

fn owned(args: &Value, key: &str) -> ApiResult<Option<String>> {
    Ok(text_arg(args, key)?.map(str::to_string))
}

fn bool_arg(args: &Value, key: &str) -> ApiResult<Option<bool>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(ApiError::bad_request(format!("{key} must be true or false"))),
    }
}

fn index_arg(args: &Value, key: &str) -> ApiResult<Option<usize>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| ApiError::bad_request(format!("{key} must be a whole number, 0 or more"))),
    }
}

/// The scope a call acts on: `home` and the Sandbox for anyone; a project only as the session may
/// name it (`McpCtx::project_for` confines sessions to their own); by default the
/// session's project, else `home`.
fn pick_scope(ctx: &McpCtx, requested: Option<&str>) -> ApiResult<String> {
    match requested.map(str::trim).filter(|s| !s.is_empty()) {
        Some(shared @ (store::HOME | store::SANDBOX)) => Ok(shared.to_string()),
        Some(other) => ctx.project_for(Some(other)),
        None => Ok(ctx.project_id.clone().unwrap_or_else(|| store::HOME.to_string())),
    }
}

fn scope_of(state: &AppState, ctx: &McpCtx, args: &Value) -> ApiResult<store::Scope> {
    store::scope(state, &pick_scope(ctx, text_arg(args, "scope")?)?)
}

/// Decode `workspace_write_file` content: text as its UTF-8 bytes, or base64 (the
/// standard alphabet; whitespace such as line breaks and missing padding are forgiven).
fn decode_content(content: &str, encoding: Option<&str>) -> ApiResult<Vec<u8>> {
    let bytes = match encoding.map(str::trim).filter(|e| !e.is_empty()).map(str::to_ascii_lowercase).as_deref() {
        None | Some("utf8" | "utf-8") => content.as_bytes().to_vec(),
        Some("base64") => {
            let compact: String = content.chars().filter(|c| !c.is_ascii_whitespace()).collect();
            let engine = base64::engine::GeneralPurpose::new(
                &base64::alphabet::STANDARD,
                base64::engine::GeneralPurposeConfig::new().with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent),
            );
            engine.decode(compact).map_err(|e| ApiError::bad_request(format!("content is not valid base64: {e}")))?
        }
        Some(other) => return Err(ApiError::bad_request(format!("unknown encoding {other:?}: use utf8 or base64"))),
    };
    if bytes.len() > MAX_WRITE_BYTES {
        return Err(ApiError::bad_request(format!(
            "files written this way are limited to {} MB; write larger files into the card folder directly",
            MAX_WRITE_BYTES >> 20
        )));
    }
    Ok(bytes)
}

// ---------------------------------------------------------------- output

fn step_brief(s: &StepOut) -> Value {
    json!({ "index": s.index, "name": s.name, "path": s.path, "kind": s.kind, "exists": s.exists })
}

/// What agents see of a card.
fn brief(c: &CardOut) -> Value {
    json!({
        "cardId": c.id,
        "scope": c.scope,
        "title": c.title,
        "description": c.description,
        "category": c.category,
        "status": c.status,
        "pinned": c.pinned,
        "archived": c.archived,
        "editable": c.editable,
        "updated": c.updated.as_deref().unwrap_or(&c.created),
        "folder": c.folder_path,
        "steps": c.steps.iter().map(step_brief).collect::<Vec<_>>(),
    })
}

/// Whether a card matches a (lowercased, non-empty) query.
fn matches(c: &CardOut, query: &str) -> bool {
    [&c.title, &c.description, &c.category, &c.id].iter().any(|field| field.to_lowercase().contains(query))
}

// ---------------------------------------------------------------- tools

async fn list_cards(state: AppState, ctx: McpCtx, args: Value) -> ApiResult<ToolOutput> {
    let scope = scope_of(&state, &ctx, &args)?;
    let query = text_arg(&args, "query")?.map(str::trim).unwrap_or_default().to_lowercase();
    let include_archived = bool_arg(&args, "includeArchived")?.unwrap_or(false);
    let st = state.clone();
    let (cards, warnings) = blocking(move || store::scope_cards(&st, &scope)).await?;
    let shown: Vec<Value> = cards
        .iter()
        .filter(|c| if query.is_empty() { include_archived || !c.archived } else { matches(c, &query) })
        .map(brief)
        .collect();
    Ok(ToolOutput::Json(json!({ "cards": shown, "warnings": warnings })))
}

async fn create_card(state: AppState, ctx: McpCtx, args: Value) -> ApiResult<ToolOutput> {
    let input = NewCard {
        title: required(&args, "title")?.to_string(),
        description: owned(&args, "description")?.unwrap_or_default(),
        category: owned(&args, "category")?.unwrap_or_default(),
        icon: None,
    };
    let scope = scope_of(&state, &ctx, &args)?;
    let out = routes::create_card(&state, scope, input).await?;
    Ok(ToolOutput::Json(json!({
        "cardId": out.id,
        "scope": out.scope,
        "folder": out.folder_path,
        "sharedAssets": "../_shared/report.css and ../_shared/report.js, relative to the folder, give HTML reports the standard dark look and click-to-zoom images; for charts load ../_shared/chart.umd.js, then ../_shared/report-charts.js.",
        "next": "Write the files into folder (or with workspace_write_file), add a step for each with workspace_add_step, then open the card with workspace_open_card.",
    })))
}

async fn add_step(state: AppState, ctx: McpCtx, args: Value) -> ApiResult<ToolOutput> {
    let card_id = required(&args, "cardId")?.to_string();
    let body = StepBody { name: owned(&args, "name")?.unwrap_or_default(), path: required(&args, "path")?.to_string(), viewer: owned(&args, "viewer")? };
    let scope = scope_of(&state, &ctx, &args)?;
    // Files may be copied in from the session's own project, and from nowhere else.
    let import_roots: Vec<PathBuf> = ctx.project_id.as_deref().and_then(|id| state.projects.get(id)).map(|p| vec![p.root.clone()]).unwrap_or_default();
    let (out, index) = routes::add_step_to(&state, scope, card_id, body, import_roots).await?;
    let step = out.steps.get(index).ok_or_else(|| ApiError::internal("the new step is missing from the card"))?;
    let mut reply = json!({ "cardId": out.id, "step": step_brief(step) });
    if !step.exists {
        reply["warning"] = json!(format!("{} does not exist yet: write it to {}/{}", step.path, out.folder_path, step.path));
    }
    Ok(ToolOutput::Json(reply))
}

async fn update_card(state: AppState, ctx: McpCtx, args: Value) -> ApiResult<ToolOutput> {
    let card_id = required(&args, "cardId")?.to_string();
    let patch = PatchBody {
        title: owned(&args, "title")?,
        description: owned(&args, "description")?,
        category: owned(&args, "category")?,
        status: owned(&args, "status")?,
        pinned: bool_arg(&args, "pinned")?,
        ..Default::default()
    };
    let scope = scope_of(&state, &ctx, &args)?;
    let nothing = patch.title.is_none() && patch.description.is_none() && patch.category.is_none() && patch.status.is_none() && patch.pinned.is_none();
    let out = if nothing { routes::touch_card(&state, scope, card_id).await? } else { routes::patch_card(&state, scope, card_id, patch).await? };
    Ok(ToolOutput::Json(brief(&out)))
}

async fn write_file(state: AppState, ctx: McpCtx, args: Value) -> ApiResult<ToolOutput> {
    let card_id = required(&args, "cardId")?.to_string();
    let rel = required(&args, "path")?.to_string();
    let content = text_arg(&args, "content")?.ok_or_else(|| ApiError::bad_request("content is required"))?;
    let bytes = decode_content(content, text_arg(&args, "encoding")?)?;
    let scope = scope_of(&state, &ctx, &args)?;
    let scope_id = scope.id.clone();
    let project = scope.project_id().map(str::to_string);
    let (public_id, rel, size) = {
        let _w = state.workspace.write_lock.lock().await;
        blocking(move || {
            let loc = store::find(&scope, &card_id)?;
            if !loc.editable() {
                return Err(ApiError::forbidden("repository cards are edited in the project itself"));
            }
            let dir = loc.dir()?;
            let (abs, rel) = store::resolve_in_card(&dir, &rel)?;
            if rel.is_empty() {
                return Err(ApiError::bad_request("path must name a file"));
            }
            util::fs::write_atomic(&abs, &bytes, 0o644)?;
            store::touch(&loc)?;
            Ok((loc.public_id(), rel, bytes.len()))
        })
        .await?
    };
    emit_changed(&state, &scope_id, project.as_deref(), Some(&public_id));
    Ok(ToolOutput::Json(json!({ "cardId": public_id, "path": rel, "size": size })))
}

async fn open_card(state: AppState, ctx: McpCtx, args: Value) -> ApiResult<ToolOutput> {
    let card_id = required(&args, "cardId")?.to_string();
    let step = index_arg(&args, "step")?;
    let scope = scope_of(&state, &ctx, &args)?;
    let scope_id = scope.id.clone();
    let st = state.clone();
    let card = blocking(move || store::one_card(&st, &scope, &card_id)).await?;
    let steps = card.steps.len();
    if step.is_some_and(|i| i >= steps) {
        return Err(ApiError::bad_request(format!("the card has {steps} step{}", if steps == 1 { "" } else { "s" })));
    }
    let mut params = json!({ "scope": scope_id, "cardId": card.id });
    if let Some(i) = step {
        params["step"] = json!(i);
    }
    state.events.ui_open_id("card", &format!("card:{}:{}", scope_id, card.id), params, Some(&card.title));
    Ok(ToolOutput::Text(format!("Opened \"{}\" in Workbench.", card.title)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(terminal: Option<&str>, project: Option<&str>) -> McpCtx {
        McpCtx { terminal_id: terminal.map(str::to_string), project_id: project.map(str::to_string) }
    }

    #[test]
    fn sessions_pick_their_own_scope_or_home() {
        let agent = ctx(Some("t"), Some("shop"));
        assert_eq!(pick_scope(&agent, None).unwrap(), "shop");
        assert_eq!(pick_scope(&agent, Some("  ")).unwrap(), "shop", "blank is absent");
        assert_eq!(pick_scope(&agent, Some("home")).unwrap(), "home");
        assert_eq!(pick_scope(&agent, Some("wb-sandbox")).unwrap(), "wb-sandbox");
        assert_eq!(pick_scope(&agent, Some(" shop ")).unwrap(), "shop");
        assert_eq!(pick_scope(&agent, Some("other")).unwrap_err().code, "forbidden");
        let loose = ctx(Some("t"), None);
        assert_eq!(pick_scope(&loose, None).unwrap(), "home");
        assert_eq!(pick_scope(&loose, Some("shop")).unwrap_err().code, "forbidden");
        assert_eq!(pick_scope(&McpCtx::default(), None).unwrap(), "home");
        assert_eq!(pick_scope(&McpCtx::default(), Some("other")).unwrap(), "other");
    }

    #[test]
    fn content_decodes_as_text_or_base64() {
        assert_eq!(decode_content("héllo", None).unwrap(), "héllo".as_bytes());
        assert_eq!(decode_content("x", Some("utf8")).unwrap(), b"x");
        assert_eq!(decode_content(" aGVsbG8=\n", Some("base64")).unwrap(), b"hello");
        assert_eq!(decode_content("aGVs\nbG8", Some("base64")).unwrap(), b"hello", "wrapped, unpadded");
        let err = decode_content("not base64!", Some("base64")).unwrap_err();
        assert!(err.message.starts_with("content is not valid base64"), "{}", err.message);
        assert_eq!(decode_content("x", Some("hex")).unwrap_err().code, "bad_request");
        let big = "a".repeat(MAX_WRITE_BYTES + 1);
        assert!(decode_content(&big, None).unwrap_err().message.contains("20 MB"));
    }

    #[test]
    fn arguments_are_typed() {
        let args = json!({ "cardId": "  x ", "pinned": "yes", "step": -1, "name": 5, "blank": " " });
        assert_eq!(required(&args, "cardId").unwrap(), "x");
        assert!(required(&args, "blank").is_err() && required(&args, "missing").is_err());
        assert!(bool_arg(&args, "pinned").is_err());
        assert!(index_arg(&args, "step").is_err());
        assert!(text_arg(&args, "name").is_err());
        assert_eq!(index_arg(&json!({ "step": 2 }), "step").unwrap(), Some(2));
        assert_eq!(bool_arg(&json!({ "pinned": null }), "pinned").unwrap(), None);
    }

    #[test]
    fn descriptions_carry_the_guide() {
        let tools = tools();
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            ["workspace_list_cards", "workspace_create_card", "workspace_add_step", "workspace_update_card", "workspace_write_file", "workspace_open_card"]
        );
        let mutating: Vec<bool> = tools.iter().map(|t| t.mutating).collect();
        assert_eq!(mutating, [false, true, true, true, true, false]);
        let create = &tools[1].description;
        for fact in ["../_shared/report.css", "data-wb-report=\"document\"", "kpis", "loading=\"lazy\"", "compare3d", "rotationY", "v2", "../_shared/chart.umd.js", "workbench.query"] {
            assert!(create.contains(fact), "{fact}");
        }
        assert!(tools[2].description.contains("gallery") && tools[2].description.contains("relative to the manifest"));
        assert!(tools[0].description.contains("7 days"));
    }
}
