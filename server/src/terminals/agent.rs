//! Agent sessions of every provider: launch, resume/fork, Claude Code's per-session
//! settings (HTTP hooks, status line, Workbench MCP), the per-provider watchers (Claude's
//! transcript tail, Codex's rollout tail, the output-activity heuristic for Kimi and
//! custom CLIs), `ask`, Remote Control servers, restore on start, and the history /
//! live-session listings.
//!
//! A session with an avatar (the avatar slice) is told of it here: the brief joins the prompt
//! its CLI is started with (`brief_at_start`, `with_brief`; on a restart `brief_at_restart`,
//! `told_again`), Claude Code is allowed the avatar tools unasked (`launch_settings`), and no
//! title or History row shows a word of the brief (`own_prompt`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::LazyLock;
use std::sync::atomic::Ordering;
use std::time::Duration;

use bytes::Bytes;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use super::activity::Activity;
use super::hooks::{self, AgentRt};
use super::memory;
use super::models;
use super::options;
use super::peers;
use super::permission;
use super::providers::{self, Continue, LaunchArgs, Provider, ProviderKind};
use super::store::AgentLaunch;
use super::transcript::{self, HistoryEntry, LineBuffer, Record};
use super::usage;
use super::{
    AGENT_SCROLLBACK, AgentInfo, AgentState, Entry, TerminalInfo, TerminalKind, TerminalStatus, Terminals, TokenUsage, base_env, codex,
    gemini, kimi, new_id, pty, resolve_cwd, store,
};
use crate::app::AppState;
use crate::avatar::BriefVariant;
use crate::config::global::AgentsConfig;
use crate::error::ApiError;
use crate::projects::Project;
use crate::secrets::Secret;
use crate::util;

pub const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
pub const PERMISSION_MODES: &[&str] = &["acceptEdits", "auto", "bypassPermissions", "manual", "dontAsk", "plan"];
/// Prompts longer than this are pasted after startup instead of passed in argv.
const MAX_ARGV_PROMPT: usize = 64 * 1024;
/// HTTP hook events Workbench listens to. Tool events take a match-all matcher.
/// `SessionStart` is not here: Claude Code skips HTTP hooks for it ("HTTP hooks are not
/// supported for SessionStart"), so it is a command hook through `workbench statusline`.
const HOOK_EVENTS: &[&str] = &[
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "PermissionDenied",
    "Notification",
    "Stop",
    "StopFailure",
    "PreCompact",
    "PostCompact",
    "SessionEnd",
];
const TOOL_EVENTS: &[&str] = &["PreToolUse", "PostToolUse", "PostToolUseFailure", "PermissionRequest", "PermissionDenied"];

// ---------------------------------------------------------------- requests

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentRequest {
    pub project_id: String,
    /// `[agents.providers.<id>]`; `None`: `[agents].default_provider` (or `claude`).
    pub provider: Option<String>,
    pub cwd: Option<String>,
    pub prompt: Option<String>,
    pub name: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub permission_mode: Option<String>,
    pub remote_control: Option<bool>,
    /// Claude Code's `--restricted` (see `AgentLaunch::restricted`). A request only: never a default.
    pub restricted: Option<bool>,
    /// Claude Code's ultracode (see `AgentLaunch::ultracode`). A request only: never a default, and never
    /// asked for by a session that starts another (`workbench_start_session` has no such option).
    pub ultracode: Option<bool>,
    /// The session gets a live avatar (see `AgentLaunch::avatar`). A request only: never a default, and
    /// never asked for by `ask`. A session that starts another may ask for it where sessions may take
    /// one themselves (`workbench_start_session`). Refused while avatars are switched off.
    pub avatar: Option<bool>,
    pub resume: Option<String>,
    pub fork: bool,
    pub add_dirs: Vec<String>,
    pub cols: Option<u16>,
    pub rows: Option<u16>,
    /// Run the session in the project's running dev container (its CLI must exist there).
    pub in_container: bool,
    /// Use exactly `provider`, whatever its usage: an account was chosen on purpose
    /// (moving a session to another account). Not part of the REST body.
    #[serde(skip)]
    pub exact: bool,
    /// The hosted session that asked for this one (MCP `workbench_start_session`): the
    /// start is then held to `Terminals::check_spawn`. Not part of the REST body.
    #[serde(skip)]
    pub spawned_by: Option<String>,
    /// The terminal whose session this one continues on another account (`switch_account`). It
    /// becomes `meta.movedFrom`, so that terminal's avatar moves along. Not part of the REST body.
    #[serde(skip)]
    pub moved_from: Option<String>,
}

/// How many sessions deep agents may start each other: a session you started (depth 0)
/// may start one (1), which may start one (2), which may not start another.
pub const MAX_SPAWN_DEPTH: usize = 2;
/// Agent-started sessions of a project that may run at once.
pub const MAX_SPAWNED_RUNNING: usize = 8;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskRequest {
    pub project_id: Option<String>,
    pub prompt: String,
    pub terminal_id: Option<String>,
    /// Only sessions of this provider (and new sessions start with it). `None`: the most
    /// recent session of any provider, or a new one of the default provider.
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub new_session: bool,
    pub name: Option<String>,
    pub submit: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteControlRequest {
    pub project_id: String,
    pub spawn: Option<String>,
    pub name: Option<String>,
    pub permission_mode: Option<String>,
}

// ---------------------------------------------------------------- pure helpers

#[derive(Debug, Clone, PartialEq)]
pub enum SessionArg {
    New(String),
    Resume(String),
    Fork { from: String, new_id: String },
}

impl SessionArg {
    /// The id the running session will have.
    pub fn id(&self) -> &str {
        match self {
            SessionArg::New(id) | SessionArg::Resume(id) => id,
            SessionArg::Fork { new_id, .. } => new_id,
        }
    }
}

/// The `claude` command line for a session.
pub fn build_argv(
    command: &str,
    session: &SessionArg,
    settings: &Path,
    mcp: &Path,
    l: &AgentLaunch,
    prompt: Option<&str>,
) -> Vec<String> {
    let mut a: Vec<String> = vec![command.to_string()];
    let mut push = |xs: &[&str]| a.extend(xs.iter().map(|s| s.to_string()));
    match session {
        SessionArg::New(id) => push(&["--session-id", id]),
        SessionArg::Resume(id) => push(&["--resume", id]),
        // `--session-id` is accepted with `--resume` only together with `--fork-session`.
        SessionArg::Fork { from, new_id } => push(&["--resume", from, "--fork-session", "--session-id", new_id]),
    }
    push(&["--settings", &settings.to_string_lossy(), "--mcp-config", &mcp.to_string_lossy()]);
    if let Some(n) = &l.name {
        push(&["--name", n]);
    }
    if let Some(m) = &l.model {
        push(&["--model", m]);
    }
    if let Some(e) = &l.effort {
        push(&["--effort", e]);
    }
    if let Some(p) = &l.permission_mode {
        push(&["--permission-mode", p]);
    }
    for d in &l.add_dirs {
        push(&["--add-dir", d]);
    }
    if l.remote_control {
        push(&["--remote-control"]);
    }
    if l.can_bypass && !l.restricted && l.permission_mode.as_deref() != Some("bypassPermissions") {
        push(&["--allow-dangerously-skip-permissions"]);
    }
    if l.restricted {
        push(&["--restricted"]);
    }
    // `--` ends the options: variadic flags (`--add-dir`, `--mcp-config`) and the
    // optional `--remote-control [name]` cannot swallow the prompt.
    if let Some(p) = prompt.filter(|p| !p.trim().is_empty()) {
        push(&["--", p]);
    }
    a
}

/// Per-session settings: HTTP hooks to Workbench, the `SessionStart` command hook and,
/// optionally, the status line. `helper` is the shell command running
/// `workbench statusline` (it forwards hook payloads and renders status lines).
/// `permission_wait`: Workbench holds `PermissionRequest` hooks for up to that many
/// seconds to answer them from a device (`None`: they are only observed).
pub fn session_settings(hook_url: &str, token: &str, helper: Option<&str>, statusline: bool, permission_wait: Option<u64>) -> Value {
    let hook = |timeout: u64| {
        json!({
            "type": "http",
            "url": hook_url,
            "headers": { "Authorization": format!("Bearer {token}") },
            "timeout": timeout,
        })
    };
    let mut hooks = serde_json::Map::new();
    for ev in HOOK_EVENTS {
        // Claude cancels a hook at its timeout: a held one must outlast our wait.
        let h = match (*ev, permission_wait) {
            ("PermissionRequest", Some(w)) => hook(w + super::permission::HOOK_TIMEOUT_MARGIN_SECS),
            _ => hook(5),
        };
        let group = if TOOL_EVENTS.contains(ev) {
            json!([{ "matcher": "*", "hooks": [h] }])
        } else {
            json!([{ "hooks": [h] }])
        };
        hooks.insert(ev.to_string(), group);
    }
    if let Some(cmd) = helper {
        hooks.insert("SessionStart".into(), json!([{ "hooks": [{ "type": "command", "command": cmd, "timeout": 5 }] }]));
    }
    // Workbench hosts and manages the session: Claude Code's own agent view (`←` at an empty prompt, 2.1.2xx and later)
    // would move it into Claude's background service, out of its terminal tab, its restore and its permission card.
    let mut s = json!({ "hooks": hooks, "disableAgentView": true });
    if let (Some(cmd), true) = (helper, statusline) {
        s["statusLine"] = json!({ "type": "command", "command": cmd, "padding": 0 });
    }
    s
}

/// What a session's launch options add to its settings file: ultracode turns on with the key, at whatever
/// effort level the session runs at (Claude Code 2.1.284 and later; before that it ran the session at `xhigh`).
///
/// `avatar`: the session drives an avatar. Its five tools are allowed without a permission request
/// (`permissions.allow`, one rule per tool: `avatar::PREALLOWED`), so a line it says or a question it asks
/// never stops it for an approval. Rules from every settings file add up: the user's own allow and deny
/// lists still apply, and a session without an avatar gets no `permissions` key at all.
pub fn launch_settings(settings: &mut Value, l: &AgentLaunch, avatar: bool) {
    if l.ultracode {
        settings["ultracode"] = Value::Bool(true);
    } else if l.ultracode_off {
        settings["ultracode"] = Value::Bool(false);
    }
    if avatar {
        settings["permissions"] = json!({ "allow": crate::avatar::PREALLOWED });
    }
}

pub fn mcp_config(url: &str, token: &str, terminal_id: &str) -> Value {
    json!({
        "mcpServers": {
            "workbench": {
                "type": "http",
                "url": url,
                "headers": { "Authorization": format!("Bearer {token}"), "X-Workbench-Terminal": terminal_id },
            }
        }
    })
}

/// How long `PermissionRequest` hooks are held for an answer from Workbench (`None`:
/// answering from Workbench is off, the hooks are only observed).
pub fn permission_wait(cfg: &AgentsConfig) -> Option<u64> {
    cfg.answer_permissions.then(|| super::permission::wait_secs(cfg.permission_wait))
}

/// Whether any of the user's own settings files define a status line (then ours is
/// not installed: `--settings` would override theirs).
pub fn user_defines_statusline(claude_dir: &Path, dirs: &[&Path]) -> bool {
    let mut files = vec![claude_dir.join("settings.json")];
    for d in dirs {
        files.push(d.join(".claude/settings.json"));
        files.push(d.join(".claude/settings.local.json"));
    }
    files.iter().any(|f| {
        std::fs::read(f)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .is_some_and(|v| v.get("statusLine").is_some_and(|s| !s.is_null()))
    })
}

/// Where an account's session keeps its auto-memory when it shares the default account's, or
/// the folder its `memory_dir` names (`<folder>/projects/<project>/memory`, so one memory
/// serves every account), or `None` to leave the CLI to its own folder: the account whose
/// folder that is, `own_memory` (without a `memory_dir`), a
/// memory location the user set (`autoMemoryDirectory` in the account's `settings.json` or
/// the project's `settings.local.json`, the only files Claude honours it in; or
/// `CLAUDE_COWORK_MEMORY_PATH_OVERRIDE` in the environment), or a path Claude hashes.
pub fn shared_memory_dir(provider: &providers::Provider, claude_dir: &Path, cwd: &Path, env: &[(String, Option<String>)]) -> Option<PathBuf> {
    let shared = match provider.memory_dir.as_deref() {
        Some(d) => transcript::claude_dir(Some(d)),
        None if provider.own_memory => return None,
        None => transcript::claude_dir(None),
    };
    if claude_dir == shared || env_value(env, "CLAUDE_COWORK_MEMORY_PATH_OVERRIDE").is_some() {
        return None;
    }
    let sets_dir = [claude_dir.join("settings.json"), cwd.join(".claude/settings.local.json")].iter().any(|f| {
        std::fs::read(f)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .is_some_and(|v| v.get("autoMemoryDirectory").is_some_and(|d| !d.is_null()))
    });
    if sets_dir {
        return None;
    }
    transcript::memory_dir(&shared, cwd)
}

/// Before a Codex or Gemini CLI session of an account: its memory becomes the default
/// account's, or the folder its `memory_dir` names (see `memory`), unless the account has
/// `own_memory`. Never fails the launch.
async fn share_memory(provider: &providers::Provider, env: &[(String, Option<String>)]) {
    // The default account is the real one in the owner's home: tests must not touch it
    // (`memory::tests` covers the links on scratch folders).
    if cfg!(test) {
        return;
    }
    let (kind, shared) = (provider.kind, provider.memory_dir.as_deref());
    let (account, default) = match kind {
        ProviderKind::Codex => (codex::codex_home(env_value(env, "CODEX_HOME").as_deref()), codex::codex_home(shared)),
        ProviderKind::Gemini => (gemini::gemini_dir(env_value(env, "GEMINI_CLI_HOME").as_deref()), gemini::gemini_dir(shared)),
        _ => return,
    };
    if provider.own_memory && shared.is_none() {
        return;
    }
    if let Ok(Err(e)) = tokio::task::spawn_blocking(move || memory::link_shared(kind, &account, &default)).await {
        tracing::warn!("sharing the default account's memory: {e}");
    }
}

/// Before a Claude Code session of an account: its live sessions are listed with the
/// default account's, so the sessions of all accounts can message each other (see `peers`),
/// unless the account has `own_messages`. Never fails the launch.
async fn share_sessions(provider: &providers::Provider, claude_dir: &Path) {
    // As in `share_memory`: the default account is the real one, tests must not touch it.
    if cfg!(test) {
        return;
    }
    let (own, account, default) = (provider.own_messages, claude_dir.to_path_buf(), transcript::claude_dir(None));
    let done = tokio::task::spawn_blocking(move || if own { peers::leave(&account, &default) } else { peers::join(&account, &default) }).await;
    if let Ok(Err(e)) = done {
        tracing::warn!("listing the account's sessions with the default account's: {e}");
    }
}

/// The Workbench executable for the `statusline` helper, also after the binary was
/// replaced on disk (an upgrade, a rebuild).
fn helper_exe() -> Option<PathBuf> {
    crate::util::os::proc::runnable_exe()
}

/// Find the Claude Code executable: as configured, on PATH, or in the usual install spots
/// (a desktop-launched Workbench often lacks `~/.local/bin` on PATH).
pub fn resolve_command(cmd: &str) -> Option<PathBuf> {
    let cmd = cmd.trim();
    if cmd.is_empty() {
        return None;
    }
    if util::os::exe::names_path(cmd) || cmd.starts_with('~') {
        return util::os::exe::program_file(crate::config::expand_tilde(cmd));
    }
    if let Some(p) = util::os::exe::which_preferring_native(cmd) {
        return Some(p);
    }
    let home = dirs::home_dir()?;
    let spots: Vec<PathBuf> = [".local/bin", ".claude/local", ".npm-global/bin", "bin", ".bun/bin"]
        .iter()
        .map(|d| home.join(d))
        .chain(std::iter::once(PathBuf::from("/usr/local/bin")))
        .collect();
    util::os::exe::find_in(&spots, cmd)
}

use providers::valid_model;

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Request values over project `[agent]` over the provider's config, validated for the
/// provider's kind. Project `[agent]` model, effort and permission mode are Claude Code
/// settings: other kinds take only the request and their own provider config. A
/// dangerous permission preset of another kind is never a default: only a request (the
/// user's explicit choice) selects it.
pub fn resolve_launch(provider: &Provider, cfg: &AgentsConfig, project: &Project, req: &AgentRequest) -> Result<AgentLaunch, ApiError> {
    let kind = provider.kind;
    let claude = kind == ProviderKind::Claude;
    let pa = &project.config.agent;
    let project_value = |v: &Option<String>| if claude { non_empty(v.clone()) } else { None };
    let model = non_empty(req.model.clone()).or_else(|| project_value(&pa.model)).or_else(|| non_empty(provider.model.clone()));
    let effort = non_empty(req.effort.clone()).or_else(|| project_value(&pa.effort)).or_else(|| non_empty(provider.effort.clone()));
    let permission_mode = non_empty(req.permission_mode.clone()).or_else(|| project_value(&pa.permission_mode)).or_else(|| {
        non_empty(provider.permission_mode.clone()).filter(|m| claude || provider.permission_preset(m).is_some_and(|p| !p.dangerous))
    });
    if let Some(m) = &model {
        if kind == ProviderKind::Custom {
            return Err(ApiError::bad_request(format!("{} takes no model option; put it in its args in config.toml", provider.label)));
        }
        if !valid_model(m) {
            return Err(ApiError::bad_request(format!("invalid model {m:?}")));
        }
    }
    if let Some(e) = &effort {
        let efforts = provider.efforts_for(model.as_deref());
        if efforts.is_empty() {
            return Err(ApiError::bad_request(format!("{} has no effort setting", provider.label)));
        }
        if !efforts.contains(&e.as_str()) {
            return Err(ApiError::bad_request(format!("effort must be one of {}", efforts.join(", "))));
        }
    }
    if let Some(p) = &permission_mode {
        if provider.permission_preset(p).is_none() {
            let ids: Vec<&str> = kind.permission_modes().iter().map(|p| p.id).collect();
            return Err(ApiError::bad_request(if ids.is_empty() {
                format!("{} has no permission modes", provider.label)
            } else {
                format!("permission mode must be one of {}", ids.join(", "))
            }));
        }
    }
    // `--restricted` is Claude Code's own (a local model or an API key runs the same CLI, which has it too).
    let restricted = claude && req.restricted == Some(true);
    if req.restricted == Some(true) && !claude {
        return Err(ApiError::bad_request(format!("{} has no restricted mode (only Claude Code does)", provider.label)));
    }
    if restricted && permission_mode.as_deref() == Some("bypassPermissions") {
        return Err(ApiError::bad_request("restricted mode refuses bypassPermissions: pick another permission mode"));
    }
    // Ultracode is Claude Code's own too (it needs a model that takes `xhigh`; Claude Code leaves it off otherwise).
    if req.ultracode == Some(true) && !claude {
        return Err(ApiError::bad_request(format!("{} has no ultracode mode (only Claude Code does)", provider.label)));
    }
    let ultracode = claude && req.ultracode == Some(true);
    let mut add_dirs: Vec<String> = vec![];
    if kind.takes_add_dirs() {
        for d in pa.add_dirs.iter().chain(req.add_dirs.iter()) {
            let d = d.trim();
            if d.is_empty() {
                continue;
            }
            let p = if util::os::path::is_absolute_str(d) || d.starts_with('~') { crate::config::expand_tilde(d) } else { project.root.join(d) };
            if !p.is_dir() {
                return Err(ApiError::bad_request(format!("additional directory {} does not exist", p.display())));
            }
            let s = p.display().to_string();
            if !add_dirs.contains(&s) {
                add_dirs.push(s);
            }
        }
    }
    Ok(AgentLaunch {
        provider: Some(provider.id.clone()),
        name: non_empty(req.name.clone()).map(|n| transcript::clean_line(&n, 80)),
        model,
        effort,
        permission_mode,
        remote_control: claude && provider.local.is_none() && provider.api.is_none() && req.remote_control.unwrap_or(pa.remote_control || cfg.remote_control),
        restricted,
        ultracode,
        // Switched off in the session this one continues (an account move).
        ultracode_off: claude && req.ultracode == Some(false),
        can_bypass: false,
        // Every CLI can have an avatar (with Workbench's tools, or with a command it runs): no kind refuses it.
        avatar: req.avatar == Some(true),
        add_dirs,
    })
}

/// Directories where agents write Workspace deliverables (`data_dir/workspace/<project>`
/// and `data_dir/workspace/home`), created 0700 when missing. The workspace slice's MCP
/// tools hand out folders under them.
pub fn workspace_dirs(data_dir: &Path, project_id: Option<&str>) -> Vec<String> {
    let root = data_dir.join("workspace");
    let safe = |id: &&str| {
        !id.is_empty() && *id != "." && *id != ".." && *id != "home" && id.len() <= 100 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    let mut out = vec![];
    for scope in project_id.filter(safe).into_iter().chain(std::iter::once("home")) {
        let dir = root.join(scope);
        if std::fs::create_dir_all(&dir).is_ok() {
            util::fs::set_mode(&root, 0o700);
            util::fs::set_mode(&dir, 0o700);
            out.push(dir.display().to_string());
        }
    }
    out
}

/// Whether `dir` is a folder Workbench made for its sessions: a Workspace folder
/// (`data_dir/workspace/…`, `workspace_dirs`) or a conversation handed over
/// (`data_dir/handoffs/…`, `failover`). A path that climbs (`..`) is none of them.
pub fn is_own_folder(data_dir: &Path, dir: &str) -> bool {
    let p = Path::new(dir);
    !p.components().any(|c| matches!(c, std::path::Component::ParentDir)) && ["workspace", "handoffs"].iter().any(|sub| p.starts_with(data_dir.join(sub)))
}

/// Claude Code (2.1.330 to 2.1.332 checked; 2.1.325 did not) asks at every start and every
/// resume whether to trust each `--add-dir` folder it has no trust recorded for ("Adding a new
/// directory", with "No, exit" chosen). So Workbench's
/// own folders (`is_own_folder`) go into the session's settings
/// (`permissions.additionalDirectories`), which make them working folders the same way
/// without the question. The user's own folders stay on the command line, where Claude Code
/// asks as it would in a terminal. Returns the folders for the command line.
pub fn own_folders_into_settings(settings: &mut Value, data_dir: &Path, dirs: Vec<String>) -> Vec<String> {
    let (own, theirs): (Vec<String>, Vec<String>) = dirs.into_iter().partition(|d| is_own_folder(data_dir, d));
    if !own.is_empty() {
        settings["permissions"]["additionalDirectories"] = json!(own);
    }
    theirs
}

/// The value an agent environment gives `key` (the last assignment wins).
fn env_value(env: &[(String, Option<String>)], key: &str) -> Option<String> {
    env.iter().rev().find(|(k, _)| k == key).and_then(|(_, v)| v.clone())
}

static SECRET_REF: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\$\{secret:([A-Za-z0-9_.-]+)\}").unwrap());
static CLAUDE_URL: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"https://claude\.ai/code[^\s\x07\x1b"'<>\\)\]]*"#).unwrap());

/// Claude.ai links in text (Remote Control output), trailing punctuation trimmed.
pub fn claude_urls(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for m in CLAUDE_URL.find_iter(text) {
        let u = m.as_str().trim_end_matches(['.', ',', ';', ':']).to_string();
        if !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

/// Whether a prompt can be typed into a session in this state. A session showing a
/// permission, question or trust dialog must not receive one: the Enter that submits the
/// prompt would answer the dialog instead.
pub fn accepts_prompt(s: AgentState) -> bool {
    matches!(s, AgentState::Idle | AgentState::Working | AgentState::Error)
}

/// Why text must not be typed into a session in this state through `/input` (`None`: it
/// may). The phone's compose box sends text + Enter; into a dialog, the Enter picks the
/// highlighted option ("Yes" on a permission prompt). Dialogs are answered with keys.
pub fn input_refusal(s: AgentState) -> Option<&'static str> {
    match s {
        AgentState::NeedsPermission => Some("The session is asking for permission: answer the prompt in the terminal first"),
        AgentState::NeedsInput => Some("The session is showing a question or dialog: answer it in the terminal first"),
        AgentState::Starting => Some("The session is still starting: try again in a moment"),
        _ => None,
    }
}

/// Rows at the bottom of the visible screen where a CLI's dialogs are looked for.
const DIALOG_ROWS: usize = 16;
/// How many of the texts Workbench put into a session are remembered as echoes on its screen
/// (`AgentRt::pasted`): more than these rows show, each with the answer below it.
const PASTES_KEPT: usize = 8;
/// What they may hold together; the newest is kept whole whatever its size.
const PASTED_BYTES: usize = 256 * 1024;
/// How long a text `ask` pastes into a session waits for the session's first prompt to go in
/// (`deliver_later`, which pastes it a moment after the session is up).
const FIRST_PROMPT_WAIT: Duration = Duration::from_secs(10);
/// The refusal of a text whose Enter was withheld because a dialog opened while it was pasted
/// (`send_prompt`): unlike every other refusal of `ask`, the text went in and stands in the
/// session's input box. The avatar slice tells it apart, so that a brief left there is not pasted
/// a second time.
pub const PASTED_NOT_SENT: &str = "a dialog opened while your text was being pasted: it is in the session's input box, not sent";
/// How long an initial prompt waits for a session to take input (a trust prompt the user
/// has not answered yet, say) before it is dropped.
const DELIVER_MAX: Duration = Duration::from_secs(600);

/// A tab title from a prompt.
fn title_from_prompt(p: &str) -> String {
    transcript::clean_line(p, 48)
}

// ---------------------------------------------------------------- Terminals: agents

/// The provider `id` (`None`: the default provider), enabled.
pub fn find_provider(cfg: &AgentsConfig, id: Option<&str>) -> Result<Provider, ApiError> {
    let p = providers::find(cfg, id).ok_or_else(|| match id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => ApiError::not_configured(format!("no agent provider {name:?}; add [agents.providers.{name}] to config.toml")),
        None => {
            let name = providers::default_id(cfg);
            ApiError::not_configured(format!(
                "[agents].default_provider is {name:?}, which is not a configured provider; correct it or add [agents.providers.{name}] to config.toml"
            ))
        }
    })?;
    if !p.enabled {
        return Err(ApiError::not_configured(format!("{} is disabled in config.toml ([agents.providers.{}] enabled = false)", p.label, p.id)));
    }
    Ok(p)
}

/// The error for a provider whose command is not installed.
/// The provider's own environment from config.toml (`env`: where its login lives, such as
/// `CLAUDE_CONFIG_DIR`), `~/…` paths expanded. A session and a sign-in of the account get the same.
pub(super) fn provider_env(p: &Provider) -> Vec<(String, Option<String>)> {
    p.env
        .iter()
        .map(|(k, v)| {
            let v = if crate::util::os::path::home_relative(v).is_some() { crate::config::expand_tilde(v).display().to_string() } else { v.clone() };
            (k.clone(), Some(v))
        })
        .collect()
}

pub(super) fn missing_command(p: &Provider) -> ApiError {
    let key = if p.id == "claude" { "[agents].command".to_string() } else { format!("[agents.providers.{}].command", p.id) };
    let hint = if p.install_hint.is_empty() { String::new() } else { format!(" (`{}`)", p.install_hint) };
    ApiError::not_configured(format!("{} ({:?}) was not found. Install it{hint}, or set {key} in config.toml", p.label, p.command))
}

/// Whether `command` runs through cmd.exe, which parses its arguments again: a batch file
/// that is not an npm shim (Windows only; `util::os::exe::launch`).
fn is_batch(command: &Path) -> bool {
    util::os::exe::classify(command.to_path_buf()).kind == util::os::exe::Kind::Batch
}

/// Whether an initial prompt goes into argv: unless it is huge or must not be submitted, or the
/// command is a batch file (`batch`) and cmd.exe could read the prompt as commands of its
/// own (`util::os::exe::batch_args_safe`).
fn fits_argv(prompt: &str, submit: bool, batch: bool) -> bool {
    prompt.len() <= MAX_ARGV_PROMPT && submit && (!batch || util::os::exe::batch_args_safe(&[prompt]))
}

/// An initial prompt goes into argv when it fits there (`fits_argv`); it is pasted otherwise.
fn split_prompt(prompt: Option<String>, submit: bool, batch: bool) -> (Option<String>, Option<String>) {
    match prompt {
        Some(p) if fits_argv(&p, submit, batch) => (Some(p), None),
        Some(p) => (None, Some(p)),
        None => (None, None),
    }
}

// ---------------------------------------------------------------- the session's avatar

/// Which brief a session that starts now is given (`None`: none), and with it whether Claude
/// Code may call the avatar tools without asking. `asked`: it is started with the Avatar option.
/// `carried`: it continues the session of another terminal, which has an avatar
/// (`avatar::carried`). After a session was created its avatar's record is the truth, not the
/// option: a session that moves keeps the look it drew, draws one when it has none yet, and is
/// told nothing when the user turned that avatar off.
fn brief_at_start(asked: bool, carried: Option<crate::avatar::Carried>) -> Option<BriefVariant> {
    match carried {
        Some(c) if !c.on => None,
        Some(c) if c.designed => Some(BriefVariant::Moved),
        Some(_) => Some(BriefVariant::First),
        None => asked.then_some(BriefVariant::First),
    }
}

/// The avatar brief for a session of `kind` (`avatar::session_brief`): how it drives its avatar
/// follows from its CLI and from where it runs (`avatar::via_for`), and the commands it is shown
/// are written for the host's shell (a dev container's is POSIX whatever the host is).
fn avatar_brief(variant: BriefVariant, kind: ProviderKind, in_container: bool, whole: bool) -> String {
    crate::avatar::session_brief(&crate::avatar::Brief {
        variant,
        via: crate::avatar::via_for(kind, in_container),
        in_container,
        shell: util::os::shell::Dialect::HOST,
        whole,
    })
}

/// Whether a new session's first prompt travels in its command line: Claude Code's, and Codex's
/// on the host, when it fits there (`fits_argv`; a dev container's command is never a batch
/// file). Every other session has it pasted once its CLI is up (`launch_agent`).
fn prompt_in_argv(kind: ProviderKind, in_container: bool, batch: bool, prompt: &str) -> bool {
    let takes = kind.prompt_in_argv() && !(kind == ProviderKind::Codex && in_container);
    takes && fits_argv(prompt, true, batch && !in_container)
}

/// A session's first prompt with its avatar brief (`brief(whole)`). Without a prompt of the
/// user's the brief is the whole prompt: it then says what to do now and comes wrapped in
/// `avatar::BRIEF_TAGS`. After the user's prompt it stands below a blank line where the prompt
/// travels in the command line (`in_argv` says whether that text does), and one space behind it
/// where the prompt is pasted: a line break in a paste submits what stands before it in a CLI
/// without bracketed paste.
fn with_brief(prompt: Option<String>, brief: impl Fn(bool) -> String, in_argv: impl Fn(&str) -> bool) -> String {
    let Some(prompt) = prompt else { return brief(true) };
    let brief = brief(false);
    let below = format!("{prompt}\n\n{brief}");
    if in_argv(&below) { below } else { format!("{prompt} {brief}") }
}

/// Whether a prompt is a command of the session's CLI (`/add src/main.py` for Aider, `/fix-issue
/// 123` for Claude Code) or a line for its shell (`!make test`: Aider's alias of `/run`, Gemini
/// CLI's and Claude Code's shell mode): after leading white space it starts with `/` or `!`. The
/// CLI takes all of such a prompt for the command and its arguments. Asked of every CLI alike: a
/// prompt taken for a command that is none only has its brief come at the session's first idle.
fn is_cli_command(prompt: &str) -> bool {
    prompt.trim_start().starts_with(['/', '!'])
}

/// The first prompt a new session is started with, for the brief of its avatar (`brief`, from
/// `brief_at_start`), and whether the brief waits (`true`). It joins the user's prompt
/// (`with_brief`) unless that prompt is a command of the CLI (`is_cli_command`), whose arguments
/// it would become: the session then starts with the user's prompt alone, and the avatar slice
/// tells it of its avatar once it is idle (`"avatarBrief": "later"` in the terminal's meta).
fn first_prompt(prompt: Option<String>, brief: Option<BriefVariant>, kind: ProviderKind, in_container: bool, batch: bool) -> (Option<String>, bool) {
    match brief {
        Some(_) if prompt.as_deref().is_some_and(is_cli_command) => (prompt, true),
        Some(variant) => (Some(with_brief(prompt, |whole| avatar_brief(variant, kind, in_container, whole), |text| prompt_in_argv(kind, in_container, batch, text))), false),
        None => (prompt, false),
    }
}

/// Which brief a conversation that starts anew on a restart is given (`None`: none, and nothing
/// is allowed unasked). `own`: the avatar of the session's own terminal as it is now, when it is
/// on (`avatar::active`). The session is told that it still has it and to keep its look; one
/// that never drew a look is told of the avatar as at its start, and draws one.
fn brief_at_restart(own: Option<crate::avatar::Carried>) -> Option<BriefVariant> {
    let own = own.filter(|a| a.on)?;
    Some(if own.designed { BriefVariant::Again } else { BriefVariant::First })
}

/// The first prompt of a restart whose conversation is a new one, for a session whose avatar is
/// on (`again`, from `brief_at_restart`): that conversation has not heard of the avatar, so the
/// brief is its whole prompt. A CLI without conversations to resume starts a new one at every
/// restart; one that resumes by id does when it finds nothing to resume (the session was closed
/// before its first turn).
fn told_again(prompt: Option<String>, again: Option<BriefVariant>, kind: ProviderKind, in_container: bool) -> Option<String> {
    match (prompt, again) {
        (None, Some(variant)) => Some(avatar_brief(variant, kind, in_container, true)),
        (prompt, _) => prompt,
    }
}

/// How the briefs begin after `avatar::BRIEF_MARK`, one opening per variant (`avatar::session_brief`:
/// `First`, `Given`, `Moved`, `Again`). The mark is Workbench's only where one of these follows it.
const BRIEF_OPENINGS: [&str; 4] = [
    "This session has a live avatar",
    "The user just gave this session a live avatar",
    "This session continues with the avatar it already had",
    "This session still has its live avatar",
];

/// What of a session's prompt is the user's own, for a title or a History row: the avatar brief
/// Workbench put after it, or gave the session as its whole prompt, is left out (`None`: the
/// brief was all of it). `text` may be the prompt cut short, as History reads it: a brief cut
/// off within its first words goes as well. The mark counts only where Workbench puts it: at the
/// start, after white space or after the opening tag, followed by how a brief begins
/// (`BRIEF_OPENINGS`) or by the start of that cut off with '…'. A prompt that quotes the mark
/// anywhere else keeps every word.
fn own_prompt(text: &str) -> Option<&str> {
    // Another session's message is not the user's either.
    if super::messages::injected(text) {
        return None;
    }
    let mark = crate::avatar::BRIEF_MARK;
    let placed = |before: &str| before.is_empty() || before.ends_with(char::is_whitespace) || before.ends_with(crate::avatar::BRIEF_TAGS.0);
    let opens = |after: &str| {
        let begins = after.strip_prefix(' ').is_some_and(|a| BRIEF_OPENINGS.iter().any(|o| a.starts_with(o)));
        let cut = after.strip_suffix('…').is_some_and(|a| a.is_empty() || a.strip_prefix(' ').is_some_and(|a| BRIEF_OPENINGS.iter().any(|o| o.starts_with(a))));
        begins || cut
    };
    let own = match text.match_indices(mark).map(|(at, _)| at).find(|&at| placed(&text[..at]) && opens(&text[at + mark.len()..])) {
        Some(at) => &text[..at],
        None => {
            // "fix the build [Workbench av…": the cut fell inside the mark.
            let cut = text.strip_suffix('…').and_then(|t| (1..mark.len()).rev().find_map(|n| t.strip_suffix(&mark[..n])));
            match cut.filter(|own| placed(own)) {
                Some(own) => own,
                None => return Some(text),
            }
        }
    };
    let own = own.trim_end();
    let own = own.strip_suffix(crate::avatar::BRIEF_TAGS.0).unwrap_or(own).trim_end();
    (!own.is_empty()).then_some(own)
}

/// Asks the avatar slice about a session (`avatar::active`, `avatar::carried`) on a blocking
/// thread: on first use it reads the stored avatars from disk. It asks this slice for terminal
/// infos meanwhile, so no terminal's record is locked by the caller. `None`: no answer.
async fn ask_avatars<T: Send + 'static>(state: &AppState, ask: impl FnOnce(&AppState) -> T + Send + 'static) -> Option<T> {
    let state = state.clone();
    tokio::task::spawn_blocking(move || ask(&state)).await.ok()
}

/// A start begins a conversation (`new`, as the launch found): when it is a restart's,
/// the avatar slice learns whether that conversation was told of the avatar (`told`), so that one
/// that was not is told when the avatar is next on and the session idle, and one that was is not
/// told again (`avatar::conversation_started`). A first start is the avatar slice's to see
/// (`terminal.created`). Asked before the process starts, with no record locked.
async fn new_conversation(state: &AppState, entry: &Entry, restarted: bool, new: bool, told: bool) {
    if restarted && new {
        let id = entry.id.clone();
        ask_avatars(state, move |s| crate::avatar::conversation_started(s, &id, told)).await;
    }
}

/// For display: long values shortened, home as `~`, `hidden` paths by file name only.
fn display_argv(argv: &[String], hidden: &[String]) -> Vec<String> {
    argv.iter()
        .map(|a| {
            if hidden.contains(a) {
                format!("…/{}", Path::new(a).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
            } else {
                transcript::truncate_chars(&crate::config::contract_tilde(Path::new(a)), 120)
            }
        })
        .collect()
}

/// Everything a launch of any provider shares.
struct Prepared {
    cwd: PathBuf,
    launch: AgentLaunch,
    project: Option<Arc<Project>>,
    provider: Provider,
    command: PathBuf,
    env: Vec<(String, Option<String>)>,
    /// `data_dir/terminals/<id>` (0700): per-session files.
    dir: PathBuf,
    token: String,
    /// The launch's directories plus the Workspace deliverable folders.
    add_dirs: Vec<String>,
    /// The session runs in the project's dev container (`command` is its path there).
    container: Option<crate::devcontainer::ExecTarget>,
    /// The provider runs on a model server of your own (`[agents.providers.<name>.local]`).
    local: Option<providers::LocalSetup>,
    /// The provider uses a hosted API with a key (`[agents.providers.<name>.api]`).
    api: Option<providers::ApiSetup>,
    /// The session drives an avatar: it starts with one, or its avatar is on (`avatar::active`).
    /// Claude Code may then call the avatar tools without asking (`launch_settings`).
    avatar: bool,
    /// A restart of a session whose avatar is on: when the conversation it starts is a new one,
    /// that conversation is told of the avatar with this brief (`told_again`).
    again: Option<BriefVariant>,
    /// The terminal's conversation continues (a restart or a restore): when the one this start
    /// begins is new, the avatar slice learns whether it was told (`new_conversation`).
    restarted: bool,
}

/// A Codex session's rollout, as the watcher follows it.
struct CodexWatch {
    home: PathBuf,
    path: Option<PathBuf>,
    offset: Option<u64>,
    launched_at: i64,
    /// A fork's new rollout may start with the parent's history: skip older lines.
    fork: bool,
    /// Rollouts found to be another Codex's (held open, or Codex running in the folder,
    /// outside the waiting hosted sessions): never taken.
    foreign: HashSet<PathBuf>,
}

/// A new Kimi session still looking for its id (its home and the index ids that existed
/// at launch are in its `AgentRt`).
#[derive(Default)]
struct KimiWatch {
    /// Entries only a screen may attribute: when they were the evidence's pick, Kimi also
    /// ran in that folder outside the hosted sessions.
    ambiguous: HashSet<String>,
}

impl Terminals {
    pub(super) fn find_agent_by_session(&self, provider_id: &str, session_id: &str) -> Option<Arc<Entry>> {
        if session_id.is_empty() {
            return None;
        }
        self.all().into_iter().find(|e| {
            let r = e.rec.lock();
            r.info.agent.as_ref().is_some_and(|a| a.session_id == session_id && a.provider_id.as_deref().unwrap_or("claude") == provider_id)
        })
    }

    /// Start a new agent session of any provider (or resume/fork one).
    pub(crate) async fn spawn_agent(&self, state: &AppState, req: AgentRequest) -> Result<TerminalInfo, ApiError> {
        let mut req = req;
        let project = state.projects.require(&req.project_id)?;
        let cwd = resolve_cwd(&project.root, req.cwd.as_deref())?;
        let cfg = state.config.read().agents.clone();
        let mut provider = find_provider(&cfg, req.provider.as_deref())?;
        // Settings can switch avatars off: asking for one then is said, not ignored.
        if req.avatar == Some(true) && !crate::avatar::enabled(state) {
            return Err(ApiError::bad_request(crate::avatar::session::SWITCHED_OFF));
        }
        // A new session runs on the first account of its fallback list that is not at its
        // usage limit; a resumed one stays where its conversation is.
        let mut switched = None;
        if !req.exact && req.resume.is_none() && !req.fork {
            if let Some((to, s)) = self.apply_to_request(&cfg, &provider, &mut req) {
                provider = to;
                switched = Some(s);
            }
        }
        let kind = provider.kind;
        if let Some(r) = &req.resume {
            if !kind.resumes() {
                return Err(ApiError::bad_request(format!("{} sessions cannot be resumed", provider.label)));
            }
            if req.fork && !kind.forks() {
                return Err(ApiError::bad_request(format!("{} sessions cannot be forked", provider.label)));
            }
            if !providers::valid_session_id(kind, r) {
                return Err(ApiError::bad_request(format!("resume must be a {} session id", provider.label)));
            }
            // Resuming a session this Workbench already hosts reuses its terminal.
            if !req.fork {
                if let Some(e) = self.find_agent_by_session(&provider.id, r) {
                    if e.running_pty().is_none() {
                        self.restart(state, &e.id).await?;
                    } else {
                        self.update(&e, |rec| {
                            let was = rec.info.open;
                            rec.info.open = true;
                            !was
                        });
                    }
                    return Ok(e.info());
                }
            }
        } else if req.fork {
            return Err(ApiError::bad_request("fork needs resume: the session to fork"));
        }
        let launch = resolve_launch(&provider, &cfg, &project, &req)?;
        if let Some(parent) = &req.spawned_by {
            self.check_spawn(state, parent, &project.id, &provider, &launch)?;
        }
        // In the dev container, the CLI must exist there; on the host, here.
        let (container, command) = if req.in_container {
            crate::devcontainer::require_supported()?;
            let (t, _) = crate::devcontainer::agent_command(state, &project.id, &provider.command).await.map_err(ApiError::conflict)?;
            (Some(t), None)
        } else {
            (None, Some(resolve_command(&provider.command).ok_or_else(|| missing_command(&provider))?))
        };
        let cont = match (&req.resume, req.fork) {
            (Some(r), true) => Continue::Fork(r.clone()),
            (Some(r), false) => Continue::Resume(r.clone()),
            (None, _) => Continue::New,
        };
        // Claude's and Gemini's ids are chosen up front (`--session-id`); the others'
        // are discovered.
        let session_id = match (&cont, kind) {
            (Continue::Resume(id), _) => id.clone(),
            (_, k) if k.id_at_launch() => uuid::Uuid::new_v4().to_string(),
            _ => String::new(),
        };
        let prompt = non_empty(req.prompt.clone());
        let title = launch.name.clone().or_else(|| prompt.as_deref().map(title_from_prompt)).unwrap_or_else(|| {
            if req.resume.is_some() {
                "Resumed session".into()
            } else if kind == ProviderKind::Claude {
                "Claude".into()
            } else {
                provider.label.clone()
            }
        });
        // The session's avatar. One that moves here from another terminal follows what that terminal's
        // avatar is now (`brief_at_start`); asked before this terminal exists, with no record locked.
        let carried = match req.moved_from.clone() {
            Some(old) => ask_avatars(state, move |s| crate::avatar::carried(s, &old)).await.flatten(),
            None => None,
        };
        // An avatar at this start (the option, or one carried along) needs room, asked before the
        // brief and the option are decided: without, the session starts with neither, and the
        // answer says why. With room, it is held for this terminal until its record is made.
        let id = new_id();
        let room = if launch.avatar || carried.is_some() {
            let id = id.clone();
            ask_avatars(state, move |s| crate::avatar::room_at_start(s, &id)).await.unwrap_or(false)
        } else {
            true
        };
        let mut launch = launch;
        launch.avatar &= room;
        let carried = carried.filter(|_| room);
        let brief = brief_at_start(launch.avatar, carried);
        // The brief joins the prompt the CLI is started with and nothing else: the title above, the
        // launch's name and what History shows of the session are the user's own words (`own_prompt`).
        // A command of the CLI goes in alone, and the session is told later (`first_prompt`). What
        // Claude Code may call unasked follows from `brief` all the same.
        let in_container = container.is_some();
        let batch = command.as_deref().is_some_and(is_batch);
        let (first_prompt, brief_later) = first_prompt(prompt, brief, kind, in_container, batch);
        let (cols, rows) = pty::clamp_size(req.cols.unwrap_or(120), req.rows.unwrap_or(32));
        let now = util::now_ms();
        let info = TerminalInfo {
            id: id.clone(),
            kind: TerminalKind::Agent,
            title,
            project_id: Some(project.id.clone()),
            cwd: cwd.display().to_string(),
            argv: vec![],
            status: TerminalStatus::Starting,
            exit: None,
            created_at: now,
            last_output_at: 0,
            cols,
            rows,
            open: true,
            pinned: false,
            color: None,
            order: self.next_order(),
            agent: Some(AgentInfo {
                session_id,
                provider: kind,
                provider_id: Some(provider.id.clone()),
                state: AgentState::Starting,
                unread: false,
                model: launch.model.clone(),
                effort: launch.effort.clone(),
                permission_mode: launch.permission_mode.clone(),
                remote_control: launch.remote_control,
                remote_url: None,
                title: None,
                last_message: None,
                attention: None,
                context_pct: None,
                cost_usd: None,
                usage: None,
                usage_cost_usd: None,
                priced: provider.api.as_ref().is_some_and(|a| models::is_priced_service(&a.service)),
                last_event_at: now,
                pending_permission: None,
                resume_cost: None,
                artifacts: vec![],
            }),
            meta: {
                let mut m = match &cont {
                    Continue::Fork(from) => json!({ "forkedFrom": from }),
                    _ => json!({}),
                };
                if let Some(s) = &switched {
                    m["failover"] = json!({ "from": s.from, "reason": s.reason, "until": s.until });
                }
                if let Some(t) = &container {
                    m["inContainer"] = json!(true);
                    m["container"] = t.describe();
                }
                if let Some(p) = &req.spawned_by {
                    m["spawnedBy"] = json!(p);
                }
                // Costs far more tokens than a session without it: the tab says so.
                if launch.ultracode {
                    m["ultracode"] = json!(true);
                }
                // Started with the Avatar option: the avatar slice makes the session's record from this
                // (`terminal.created` carries it), and the tab can say so.
                if launch.avatar {
                    m["avatar"] = json!(true);
                }
                // Its first prompt went in without the brief: the avatar slice tells it once it is idle.
                if brief_later {
                    m["avatarBrief"] = json!("later");
                }
                // The terminal whose session this one continues: its avatar moves along, where there is room.
                if let Some(old) = req.moved_from.as_ref().filter(|_| room) {
                    m["movedFrom"] = json!(old);
                }
                m
            },
            lingering: 0,
        };
        let rec = store::Record {
            info,
            launch: Some(launch.clone()),
            title_locked: launch.name.is_some(),
            transcript_path: None,
            options_read: None,
            was_running: false,
            aider_history: None,
        };
        let entry = self.insert(rec, AGENT_SCROLLBACK);
        self.emit("terminal.created", &entry);
        if let Some(s) = &switched {
            self.announce_failover(&entry, &provider, s);
        }
        let _l = entry.lifecycle.lock().await;
        self.launch_agent(state, &entry, cont, first_prompt, true, false, brief).await?;
        let mut info = entry.info();
        // Asked for an avatar and started without one: the answer says why. Only the answer: the
        // terminal's own meta does not keep it.
        if !room {
            info.meta["noAvatar"] = json!(crate::avatar::no_room_at_start());
        }
        Ok(info)
    }

    /// Whether the session `id` runs without its CLI's guard rails: a dangerous permission
    /// preset (never asks), or Codex outside its sandbox.
    /// Whether session `id` runs in Claude Code's restricted mode (`--restricted`).
    pub(crate) fn is_restricted(&self, id: &str) -> bool {
        self.get(id).is_some_and(|e| e.rec.lock().launch.as_ref().is_some_and(|l| l.restricted))
    }

    pub(super) fn runs_unrestricted(&self, state: &AppState, id: &str) -> bool {
        let Some(e) = self.get(id) else { return false };
        let (kind, mode) = {
            let r = e.rec.lock();
            let Some(a) = r.info.agent.as_ref() else { return false };
            (a.provider, a.permission_mode.clone())
        };
        let dangerous = mode.as_deref().and_then(|m| kind.permission_modes().iter().find(|x| x.id == m)).is_some_and(|x| x.dangerous);
        dangerous || (kind == ProviderKind::Codex && self.sandboxed_agent(state, id).is_none())
    }

    /// How many sessions started by sessions lie above `id` (0: started by a person).
    fn spawn_depth(&self, id: &str) -> usize {
        let mut depth = 0;
        let mut at = id.to_string();
        while let Some(parent) = self.info(&at).and_then(|i| i.meta.get("spawnedBy").and_then(Value::as_str).map(str::to_string)) {
            depth += 1;
            if depth > MAX_SPAWN_DEPTH + 1 {
                break;
            }
            at = parent;
        }
        depth
    }

    /// What a hosted session may start (MCP `workbench_start_session`). Agents are
    /// confined by what you let each of them do, so starting another is held to the same:
    /// - the new session belongs to the starter's project;
    /// - it never runs without guard rails (a dangerous permission preset, Codex outside
    ///   its sandbox) unless its starter already does: a session that asks before it acts
    ///   cannot get a copy of itself that does not;
    /// - chains and crowds are bounded, so a loop cannot fill the computer with sessions.
    fn check_spawn(&self, state: &AppState, parent: &str, project_id: &str, provider: &Provider, launch: &AgentLaunch) -> Result<(), ApiError> {
        let info = self.info(parent).filter(|i| i.kind == TerminalKind::Agent).ok_or_else(|| ApiError::forbidden("only an agent session starts sessions"))?;
        if info.project_id.as_deref() != Some(project_id) {
            return Err(ApiError::forbidden("a session starts sessions in its own project only"));
        }
        // A session that cannot run commands cannot get a copy of itself that can.
        if self.is_restricted(parent) && !launch.restricted {
            return Err(ApiError::forbidden(format!(
                "this session is restricted (no commands, no web fetch): it starts only restricted Claude Code sessions, and {} would not be",
                provider.label
            )));
        }
        let mode = launch.permission_mode.as_deref();
        let loose = mode.and_then(|m| provider.permission_preset(m)).is_some_and(|p| p.dangerous) || (provider.kind == ProviderKind::Codex && !provider.sandboxed(mode));
        if loose && !self.runs_unrestricted(state, parent) {
            return Err(ApiError::forbidden(format!(
                "{} would start without asking or without its sandbox, and this session does not: pick a provider whose default mode asks (or ask the user to start it)",
                provider.label
            )));
        }
        if self.spawn_depth(parent) >= MAX_SPAWN_DEPTH {
            return Err(ApiError::conflict(format!("sessions started by sessions may go {MAX_SPAWN_DEPTH} deep; ask the user to start this one")));
        }
        let running = self
            .all()
            .into_iter()
            .filter(|e| e.running_pty().is_some())
            .filter(|e| {
                let r = e.rec.lock();
                r.info.project_id.as_deref() == Some(project_id) && r.info.meta.get("spawnedBy").is_some()
            })
            .count();
        if running >= MAX_SPAWNED_RUNNING {
            return Err(ApiError::conflict(format!("{running} sessions started by agents are running in this project; wait for some to finish")));
        }
        Ok(())
    }

    /// Continue the entry's conversation in a fresh process (a new one when it has none
    /// yet, and always for custom CLIs; Aider restores its chat history).
    pub(crate) async fn relaunch_agent(&self, state: &AppState, entry: &Arc<Entry>) -> Result<(), ApiError> {
        let (kind, session_id) = {
            let r = entry.rec.lock();
            r.info.agent.as_ref().map(|a| (a.provider, a.session_id.clone())).unwrap_or_default()
        };
        self.catch_up_options(state, entry).await;
        let cont = if kind.resumes() && providers::valid_session_id(kind, &session_id) { Continue::Resume(session_id) } else { Continue::New };
        // Whether the session has an avatar now is its record's to say, not the option it was started
        // with: a device may have given it one since, or turned it off. With one, Claude Code may call
        // its tools without asking as before, and a conversation that starts anew is told of it
        // (`brief_at_restart`; `told_again`, where the launch knows whether the conversation is new).
        let id = entry.id.clone();
        let own = ask_avatars(state, move |s| crate::avatar::active(s, &id).then(|| crate::avatar::carried(s, &id)).flatten()).await.flatten();
        self.launch_agent(state, entry, cont, None, true, true, brief_at_restart(own)).await
    }

    /// Before the session is started again: the options its user changed that were not seen while it
    /// ran (`options::missed`): the last records before a crash, those the CLI writes as it is stopped,
    /// and every change of a session last started by a Workbench that did not follow them. A dev
    /// container's transcript is out of reach, and Gemini and Aider leave no record of theirs.
    pub(super) async fn catch_up_options(&self, state: &AppState, entry: &Entry) {
        let (path, from, launch, kind, session_id) = {
            let r = entry.rec.lock();
            let Some((kind, session_id)) = r.info.agent.as_ref().map(|a| (a.provider, a.session_id.clone())) else { return };
            let (Some(path), Some(launch), true) = (r.transcript_path.clone(), r.launch.clone(), matches!(kind, ProviderKind::Claude | ProviderKind::Codex)) else { return };
            let from = match &r.options_read {
                Some(to) if to.path == path => options::From::Offset(to.offset),
                _ => options::From::Time(r.info.created_at),
            };
            (path, from, launch, kind, session_id)
        };
        let cfg = state.config.read().agents.clone();
        let Ok(provider) = find_provider(&cfg, Some(launch.provider.as_deref().unwrap_or("claude"))) else { return };
        if kind == ProviderKind::Codex {
            let Ok(Ok(events)) = tokio::task::spawn_blocking(move || options::missed_codex(Path::new(&path), from)).await else { return };
            let mut watch = options::Watch::new(&provider, &launch);
            self.update(entry, |r| follow_codex(r, &mut watch, &session_id, &events));
            return;
        }
        let changes = match tokio::task::spawn_blocking(move || options::missed(Path::new(&path), from)).await {
            Ok(Ok(c)) => c,
            // No transcript: the session never had a turn.
            _ => return,
        };
        let mut watch = options::Watch::new(&provider, &launch);
        self.update(entry, |r| follow_options(r, &mut watch, changes));
    }

    /// `restarted`: the terminal's conversation continues (a restart or a restore). `avatar`: the
    /// session drives an avatar, and this is the brief of this start (`Prepared::avatar`, `Prepared::again`).
    #[allow(clippy::too_many_arguments)]
    async fn launch_agent(
        &self,
        state: &AppState,
        entry: &Arc<Entry>,
        cont: Continue,
        prompt: Option<String>,
        submit_prompt: bool,
        restarted: bool,
        avatar: Option<BriefVariant>,
    ) -> Result<(), ApiError> {
        let launched = async {
            let prep = self.prepare_launch(state, entry, avatar, restarted).await?;
            match prep.provider.kind {
                ProviderKind::Claude => self.launch_claude(state, entry, prep, cont, prompt, submit_prompt).await,
                // Codex's rollout lives in the container: in one, it is followed like a
                // plain CLI (output activity), without Workbench's MCP.
                ProviderKind::Codex if prep.container.is_none() => self.launch_codex(state, entry, prep, cont, prompt, submit_prompt).await,
                ProviderKind::Codex | ProviderKind::Kimi | ProviderKind::Gemini | ProviderKind::Aider | ProviderKind::Custom => {
                    self.launch_plain(state, entry, prep, cont, prompt, submit_prompt, restarted).await
                }
            }
        }
        .await;
        // The token `prepare_launch` issued dies with a start that failed (as with an exit),
        // also one that failed in `prepare_launch` itself: no process holds it, and pruning
        // forgets the terminal without revoking anything.
        if launched.is_err() && entry.running_pty().is_none() {
            state.auth.revoke_agent_tokens(&entry.id);
        }
        launched
    }

    /// The provider, command, environment, agent token and directories of a launch.
    async fn prepare_launch(&self, state: &AppState, entry: &Arc<Entry>, avatar: Option<BriefVariant>, restarted: bool) -> Result<Prepared, ApiError> {
        let (cwd, launch, project_id, in_container) = {
            let r = entry.rec.lock();
            (PathBuf::from(&r.info.cwd), r.launch.clone().unwrap_or_default(), r.info.project_id.clone(), super::in_container(&r.info))
        };
        if !cwd.is_dir() {
            return Err(ApiError::conflict(format!("{} no longer exists", cwd.display())));
        }
        let project = project_id.as_deref().and_then(|p| state.projects.get(p));
        let cfg = state.config.read().agents.clone();
        // Records from before providers are Claude sessions, whatever the default is now.
        let provider = find_provider(&cfg, Some(launch.provider.as_deref().unwrap_or("claude")))?;
        let (command, container) = if in_container {
            crate::devcontainer::require_supported()?;
            let pid = project_id.as_deref().ok_or_else(|| ApiError::conflict("a dev container session needs its project"))?;
            let (t, path) = crate::devcontainer::agent_command(state, pid, &provider.command).await.map_err(ApiError::conflict)?;
            (PathBuf::from(path), Some(t))
        } else {
            (resolve_command(&provider.command).ok_or_else(|| missing_command(&provider))?, None)
        };

        // A provider on a model server of your own never starts without it: it would
        // otherwise reach the vendor, where you chose not to send your code.
        let local = providers::local_setup(&provider, launch.model.as_deref()).map_err(ApiError::not_configured)?;
        // Likewise a hosted API: its key is read here from `[secrets]`, goes into the process
        // environment only (never the command line), and is masked in the session's output.
        let api = providers::api_setup(&provider, launch.model.as_deref()).map_err(ApiError::not_configured)?;

        // Environment: base, the local model's, the provider's (config.toml), then the project overlay's.
        let mut env = base_env(state, &entry.id);
        if let Some(l) = &local {
            env.extend(l.env.iter().cloned());
        }
        if let Some(a) = &api {
            env.extend(a.env.iter().cloned());
        }
        env.extend(provider_env(&provider));
        let mut secrets = vec![];
        if let Some(a) = &api {
            let key = state
                .secret(None, &a.key_secret)
                .map_err(|e| ApiError::not_configured(format!("{}: its API key could not be read: {e}", provider.label)))?;
            env.push((a.key_var.clone(), Some(key.expose().to_string())));
            secrets.push(key);
        }
        if let Some(p) = &project {
            for (k, v) in &p.config.agent.env {
                env.push((k.clone(), Some(expand_env_value(state, p, v, &mut secrets)?)));
            }
        }
        // Secret values from `${secret:…}` are masked if the session prints them.
        *entry.redact.lock() = secrets;

        // A terminal forgotten while this start waited for the lifecycle lock (a restart, a
        // restore) gets no token and no directory: nothing would revoke or remove them.
        // Callers hold that lock, and `close` forgets under it, so this holds to the launch.
        if !self.is_registered(entry) {
            return Err(ApiError::not_found(format!("no terminal {:?}", entry.id)));
        }
        // A fresh token per process; the old one dies here.
        state.auth.revoke_agent_tokens(&entry.id);
        let token = state.auth.issue_agent_token(&entry.id);
        let root = self.root().ok_or_else(|| ApiError::internal("terminals not started"))?;
        let dir = store::ensure_dir(&root, &entry.id)?;

        let mut add_dirs = launch.add_dirs.clone();
        if let Some(t) = &container {
            // Inside, only folders of the workspace mount exist (at their container path);
            // the Workspace deliverable folders stay on the host (workspace_write_file).
            add_dirs = add_dirs.iter().filter_map(|d| t.map_path(Path::new(d))).collect();
        } else if provider.kind.takes_add_dirs() {
            let data_dir = state.paths.data_dir.clone();
            let pid = project_id.clone();
            let ws = tokio::task::spawn_blocking(move || workspace_dirs(&data_dir, pid.as_deref())).await.unwrap_or_default();
            for d in ws {
                if !add_dirs.contains(&d) {
                    add_dirs.push(d);
                }
            }
        }
        // Aider reads a missing `--env-file` as nothing and runs on the keys of the default
        // account (the home and repository `.env`): refuse, so the wrong login never goes unseen.
        if container.is_none() && provider.kind.home_is_file() {
            if let Some(f) = provider.kind.home_var().and_then(|v| env_value(&env, v)).filter(|f| !f.is_empty()) {
                if !Path::new(&f).is_file() {
                    return Err(ApiError::conflict(format!("{}: its keys file {f} does not exist; create it (KEY=value lines), or Aider would run on another account's keys", provider.label)));
                }
            }
        }
        // A first start carries its brief in its prompt already (`spawn_agent`).
        Ok(Prepared { cwd, launch, project, provider, command, env, dir, token, add_dirs, container, local, api, avatar: avatar.is_some(), again: avatar.filter(|_| restarted), restarted })
    }

    async fn launch_claude(
        &self,
        state: &AppState,
        entry: &Arc<Entry>,
        prep: Prepared,
        cont: Continue,
        prompt: Option<String>,
        submit_prompt: bool,
    ) -> Result<(), ApiError> {
        let current = entry.rec.lock().info.agent.as_ref().map(|a| a.session_id.clone()).unwrap_or_default();
        let fresh = || if transcript::is_uuid(&current) { current.clone() } else { uuid::Uuid::new_v4().to_string() };
        let session = match cont {
            Continue::New => SessionArg::New(fresh()),
            Continue::Resume(id) => SessionArg::Resume(id),
            Continue::Fork(from) => {
                let new_id = if transcript::is_uuid(&current) && current != from { current.clone() } else { uuid::Uuid::new_v4().to_string() };
                SessionArg::Fork { from, new_id }
            }
        };
        if prep.container.is_some() {
            return self.launch_claude_in_container(state, entry, prep, session, prompt, submit_prompt).await;
        }
        let Prepared { cwd, mut launch, project, provider, command, mut env, dir, token, add_dirs, avatar, again, restarted, .. } = prep;
        // The Workspace folders are for this launch only (in its settings, `own_folders_into_settings`);
        // the record keeps the choice.
        launch.add_dirs = add_dirs;
        let cfg = state.config.read().agents.clone();
        let claude_dir = transcript::claude_dir(env_value(&env, "CLAUDE_CONFIG_DIR").as_deref());
        share_sessions(&provider, &claude_dir).await;

        // A session closed before its first prompt has no transcript: resuming it would
        // fail, so start it again under the same id.
        let (session, transcript_path) = match session {
            SessionArg::Resume(id) => {
                let here = transcript::transcript_path(&claude_dir, &cwd, &id);
                if here.is_file() {
                    (SessionArg::Resume(id), here)
                } else if let Some(elsewhere) = transcript::find_transcript(&claude_dir, &id) {
                    (SessionArg::Resume(id), elsewhere)
                } else {
                    (SessionArg::New(id), here)
                }
            }
            other => {
                let p = transcript::transcript_path(&claude_dir, &cwd, other.id());
                (other, p)
            }
        };
        let new = matches!(session, SessionArg::New(_));
        new_conversation(state, entry, restarted, new, prompt.is_none() && again.is_some()).await;
        let prompt = told_again(prompt, again.filter(|_| new), ProviderKind::Claude, false);
        // Tail from the end of what exists now, so old turns are not replayed. A fork's
        // new file starts with copied history: skip whatever it holds when it appears.
        let start_offset = match &session {
            SessionArg::Fork { .. } => None,
            _ => Some(std::fs::metadata(&transcript_path).map(|m| m.len()).unwrap_or(0)),
        };

        // Per-session files, 0600.
        let settings_path = dir.join("claude-settings.json");
        let mcp_path = dir.join("mcp.json");
        let helper = helper_exe().map(|exe| util::os::shell::helper_command(&exe, &["statusline"]));
        let statusline = cfg.statusline && {
            let mut dirs: Vec<&Path> = vec![&cwd];
            if let Some(p) = &project {
                dirs.push(&p.root);
            }
            !user_defines_statusline(&claude_dir, &dirs)
        };
        let base = state.local_base_url();
        let mut settings = session_settings(&format!("{base}/api/hooks/claude/{}", entry.id), &token, helper.as_deref(), statusline, permission_wait(&cfg));
        launch_settings(&mut settings, &launch, avatar);
        launch.add_dirs = own_folders_into_settings(&mut settings, &state.paths.data_dir, std::mem::take(&mut launch.add_dirs));
        if let Some(m) = shared_memory_dir(&provider, &claude_dir, &cwd, &env) {
            settings["autoMemoryDirectory"] = Value::String(m.to_string_lossy().into_owned());
        }
        let mcp = mcp_config(&format!("{base}/mcp"), &token, &entry.id);
        {
            let (sp, mp, e) = (settings_path.clone(), mcp_path.clone(), entry.clone());
            // Like saves, never into the directory of a terminal forgotten meanwhile.
            tokio::task::spawn_blocking(move || -> anyhow::Result<Option<()>> {
                e.unless_removed(|| -> anyhow::Result<()> {
                    util::fs::write_atomic(&sp, &serde_json::to_vec_pretty(&settings)?, 0o600)?;
                    util::fs::write_atomic(&mp, &serde_json::to_vec_pretty(&mcp)?, 0o600)?;
                    Ok(())
                })
                .transpose()
            })
            .await
            .map_err(|e| ApiError::internal(e.to_string()))?
            .map_err(ApiError::from)?
            .ok_or_else(|| ApiError::not_found(format!("no terminal {:?}", entry.id)))?;
        }
        env.push(("WORKBENCH_AGENT_TOKEN".into(), Some(token)));

        let (argv_prompt, paste_prompt) = split_prompt(prompt, submit_prompt, is_batch(&command));
        let mut argv = build_argv(&command.to_string_lossy(), &session, &settings_path, &mcp_path, &launch, argv_prompt.as_deref());
        // Extra arguments from `[agents.providers.claude] args` go before the prompt.
        if !provider.args.is_empty() {
            let at = argv.iter().position(|a| a == "--").unwrap_or(argv.len());
            argv.splice(at..at, provider.args.iter().cloned());
        }
        // For display: our own config files by name, long values shortened.
        let display = display_argv(&argv, &[settings_path.display().to_string(), mcp_path.display().to_string()]);
        let session_id = session.id().to_string();
        let tp = transcript_path.display().to_string();
        let options = options::Watch::new(&provider, &launch);
        self.update(entry, |r| {
            r.info.argv = display;
            r.options_read = start_offset.map(|offset| options::ReadTo { path: tp.clone(), offset });
            r.transcript_path = Some(tp);
            if let Some(a) = r.info.agent.as_mut() {
                a.session_id = session_id;
                a.state = AgentState::Starting;
                a.attention = None;
                a.pending_permission = None;
                a.remote_control = launch.remote_control;
                if launch.remote_control {
                    a.remote_url = None;
                }
            }
            true
        });
        *entry.rt.lock() = AgentRt { options, ..Default::default() };
        let spec = pty::LaunchSpec { argv, cwd, env, cols: 0, rows: 0, redact: vec![] };
        self.launch(state, entry, spec, true).await?;
        spawn_tail(state, entry, transcript_path, start_offset);
        if let Some(p) = paste_prompt {
            deliver_later(state, entry, p, submit_prompt);
        }
        Ok(())
    }

    /// Claude Code in the project's dev container. Hooks and MCP reach Workbench through
    /// the bridge listener (`WORKBENCH_URL` inside); the per-session settings and MCP
    /// files are written into the container (0600, through stdin). The transcript lives
    /// in the container, so state comes from the hooks alone: no transcript tail (title,
    /// last message and context come only as far as hooks report them), no status line
    /// (the `workbench statusline` helper is a host binary), and `SessionStart` is posted
    /// by `curl` when the container has it.
    async fn launch_claude_in_container(
        &self,
        state: &AppState,
        entry: &Arc<Entry>,
        prep: Prepared,
        session: SessionArg,
        prompt: Option<String>,
        submit_prompt: bool,
    ) -> Result<(), ApiError> {
        let Prepared { cwd, mut launch, provider, command, mut env, dir, token, add_dirs, container, avatar, again, restarted, .. } = prep;
        let t = container.ok_or_else(|| ApiError::internal("no container"))?;
        let pid = t.project_id.clone();
        launch.add_dirs = add_dirs;
        let base = t.workbench_url.clone().ok_or_else(|| {
            ApiError::conflict("Workbench cannot listen on the container network's gateway, so an agent inside could not report to it")
        })?;
        // Resuming needs the transcript inside; without one, start again under the id.
        let session = match session {
            SessionArg::Resume(id) => {
                let found = crate::devcontainer::docker::exec(
                    &t.docker,
                    &t.container_id,
                    t.user.as_deref(),
                    &["/bin/sh", "-c", "ls \"${CLAUDE_CONFIG_DIR:-$HOME/.claude}\"/projects/*/\"$1\".jsonl >/dev/null 2>&1", "probe", &id],
                    Duration::from_secs(10),
                )
                .await
                .is_ok_and(|o| o.ok());
                if found { SessionArg::Resume(id) } else { SessionArg::New(id) }
            }
            other => other,
        };
        let new = matches!(session, SessionArg::New(_));
        new_conversation(state, entry, restarted, new, prompt.is_none() && again.is_some()).await;
        let prompt = told_again(prompt, again.filter(|_| new), ProviderKind::Claude, true);
        let files_dir = format!("/tmp/workbench-session-{}", entry.id);
        let settings_path = format!("{files_dir}/claude-settings.json");
        let mcp_path = format!("{files_dir}/mcp.json");
        let session_start = crate::devcontainer::container_has_curl(state, &pid).await.then(|| {
            "sh -c 'curl -fsS -m 3 -X POST -H \"Authorization: Bearer $WORKBENCH_AGENT_TOKEN\" -H \"Content-Type: application/json\" \
             --data-binary @- \"$WORKBENCH_URL/api/hooks/claude/$WORKBENCH_TERMINAL_ID\" >/dev/null 2>&1; true'"
                .to_string()
        });
        let wait = permission_wait(&state.config.read().agents);
        let mut settings = session_settings(&format!("{base}/api/hooks/claude/{}", entry.id), &token, session_start.as_deref(), false, wait);
        launch_settings(&mut settings, &launch, avatar);
        if session_start.is_none() {
            if let Some(h) = settings.get_mut("hooks").and_then(Value::as_object_mut) {
                h.remove("SessionStart");
            }
        }
        let mcp = mcp_config(&format!("{base}/mcp"), &token, &entry.id);
        crate::devcontainer::write_into(&t, &settings_path, &serde_json::to_vec_pretty(&settings)?).await.map_err(ApiError::conflict)?;
        crate::devcontainer::write_into(&t, &mcp_path, &serde_json::to_vec_pretty(&mcp)?).await.map_err(ApiError::conflict)?;
        env.push(("WORKBENCH_AGENT_TOKEN".into(), Some(token)));

        // The command runs in the container, through `docker exec`.
        let (argv_prompt, paste_prompt) = split_prompt(prompt, submit_prompt, false);
        let mut argv = build_argv(&command.to_string_lossy(), &session, Path::new(&settings_path), Path::new(&mcp_path), &launch, argv_prompt.as_deref());
        if !provider.args.is_empty() {
            let at = argv.iter().position(|a| a == "--").unwrap_or(argv.len());
            argv.splice(at..at, provider.args.iter().cloned());
        }
        let display = display_argv(&argv, &[settings_path.clone(), mcp_path.clone()]);
        let session_id = session.id().to_string();
        self.update(entry, |r| {
            r.info.argv = display;
            r.transcript_path = None;
            r.info.meta["container"] = t.describe();
            if let Some(a) = r.info.agent.as_mut() {
                a.session_id = session_id;
                a.state = AgentState::Starting;
                a.attention = None;
                a.pending_permission = None;
                a.remote_control = launch.remote_control;
                if launch.remote_control {
                    a.remote_url = None;
                }
            }
            true
        });
        // Its hooks name the permission mode and its screen shows ultracode; effort and the model are
        // only in the transcript and the status line, which stay in the container.
        *entry.rt.lock() = AgentRt { options: options::Watch::new(&provider, &launch), ..Default::default() };
        let spec = pty::LaunchSpec { argv, cwd, env, cols: 0, rows: 0, redact: vec![] };
        self.launch(state, entry, spec, true).await?;
        // Nothing to tail on this computer; the loop still watches the startup.
        spawn_tail(state, entry, dir.join("in-container.jsonl"), Some(0));
        if let Some(p) = paste_prompt {
            deliver_later(state, entry, p, submit_prompt);
        }
        Ok(())
    }

    async fn launch_codex(
        &self,
        state: &AppState,
        entry: &Arc<Entry>,
        prep: Prepared,
        cont: Continue,
        prompt: Option<String>,
        submit_prompt: bool,
    ) -> Result<(), ApiError> {
        let Prepared { cwd, launch, provider, command, mut env, token, add_dirs, local, api, again, restarted, .. } = prep;
        let home = codex::codex_home(env_value(&env, "CODEX_HOME").as_deref());
        share_memory(&provider, &env).await;
        let features = self.codex_features(&command).await;
        // Resuming needs the rollout; a session that never had a turn has none: start fresh.
        let (cont, rollout) = match cont {
            Continue::Resume(id) => {
                let suffix = format!("-{id}.jsonl");
                let known = entry.rec.lock().transcript_path.clone().map(PathBuf::from).filter(|p| p.is_file() && p.to_string_lossy().ends_with(&suffix));
                let found = match known {
                    Some(p) => Some(p),
                    None => {
                        let (h, i) = (home.clone(), id.clone());
                        tokio::task::spawn_blocking(move || codex::find_rollout(&h, &i)).await.ok().flatten()
                    }
                };
                match found {
                    Some(p) => (Continue::Resume(id), Some(p)),
                    None => (Continue::New, None),
                }
            }
            other => (other, None),
        };
        let new = cont == Continue::New;
        new_conversation(state, entry, restarted, new, prompt.is_none() && again.is_some()).await;
        let prompt = told_again(prompt, again.filter(|_| new), ProviderKind::Codex, false);
        let fork_of = match &cont {
            Continue::Fork(from) => Some(from.clone()),
            _ => None,
        };
        let offset = rollout.as_ref().map(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0));
        // The MCP bearer token is read from this variable by Codex (`bearer_token_env_var`).
        env.push(("WORKBENCH_AGENT_TOKEN".into(), Some(token)));
        let mcp_url = format!("{}/mcp", state.local_base_url());
        let (argv_prompt, paste_prompt) = split_prompt(prompt, submit_prompt, is_batch(&command));
        // A model server of your own is a provider Codex is told about on the command line.
        let extra: Vec<String> = local
            .iter()
            .flat_map(|l| l.args.iter())
            .chain(api.iter().flat_map(|a| a.args.iter()))
            .chain(provider.args.iter())
            .cloned()
            .collect();
        let args = LaunchArgs {
            model: launch.model.as_deref(),
            effort: launch.effort.as_deref(),
            permission: launch.permission_mode.as_deref().and_then(|m| provider.permission_preset(m)),
            add_dirs: &add_dirs,
            extra_args: &extra,
            mcp: Some((&mcp_url, &entry.id)),
            prompt: argv_prompt.as_deref(),
        };
        let argv = providers::codex_argv(&command.to_string_lossy(), &cont, features, &args);
        let display = display_argv(&argv, &[]);
        let session_id = match &cont {
            Continue::Resume(id) => id.clone(),
            _ => String::new(),
        };
        let now = util::now_ms();
        let options = options::Watch::new(&provider, &launch);
        self.update(entry, |r| {
            r.info.argv = display;
            r.transcript_path = rollout.as_ref().map(|p| p.display().to_string());
            r.options_read = r.transcript_path.clone().zip(offset).map(|(path, offset)| options::ReadTo { path, offset });
            if let Some(a) = r.info.agent.as_mut() {
                a.permission_mode = launch.permission_mode.clone();
                a.session_id = session_id.clone();
                a.state = AgentState::Starting;
                a.attention = None;
                a.remote_control = false;
            }
            true
        });
        *entry.rt.lock() = AgentRt {
            pending_since: session_id.is_empty().then_some(now),
            fork_of: fork_of.clone(),
            home: Some(home.clone()),
            options,
            ..Default::default()
        };
        let spec = pty::LaunchSpec { argv, cwd, env, cols: 0, rows: 0, redact: vec![] };
        self.launch(state, entry, spec, true).await?;
        if let Some(pty) = entry.running_pty() {
            let watch = CodexWatch { home, path: rollout, offset, launched_at: now, fork: fork_of.is_some(), foreign: HashSet::new() };
            tokio::spawn(codex_loop(state.clone(), entry.clone(), pty, watch));
        }
        if let Some(p) = paste_prompt {
            deliver_later(state, entry, p, submit_prompt);
        }
        Ok(())
    }

    /// Aider: whether this start restores the chat history (`providers::aider_restores`).
    /// A first start notes the history file as it is before Aider runs.
    async fn aider_restore(&self, entry: &Entry, cwd: &Path, restarted: bool) -> bool {
        let (path, root) = providers::aider_history_path(cwd);
        let now = tokio::task::spawn_blocking(move || providers::FileMark::of(&path)).await.unwrap_or_default();
        let first = entry.rec.lock().aider_history.clone();
        let Some(first) = first.filter(|_| restarted) else {
            entry.rec.lock().aider_history = Some(now);
            entry.meta_dirty.store(true, Ordering::Relaxed);
            return false;
        };
        if !now.exists || now == first {
            return false;
        }
        let tracked = match root {
            Some(r) => git_tracks(&r, providers::AIDER_HISTORY).await,
            None => false,
        };
        providers::aider_restores(Some(&first), &now, tracked)
    }

    /// Kimi Code, Gemini CLI, Aider, custom CLIs (and Codex in a dev container): the
    /// command line, the activity heuristic and (Kimi) the session id from its index.
    /// Initial prompts are pasted once the program is up. `restarted`: Aider may restore
    /// the chat history it wrote for the session.
    #[allow(clippy::too_many_arguments)]
    async fn launch_plain(
        &self,
        state: &AppState,
        entry: &Arc<Entry>,
        prep: Prepared,
        cont: Continue,
        prompt: Option<String>,
        submit_prompt: bool,
        restarted: bool,
    ) -> Result<(), ApiError> {
        let Prepared { cwd, launch, provider, command, mut env, token, add_dirs, container, local, api, again, .. } = prep;
        let kind = provider.kind;
        if container.is_none() {
            share_memory(&provider, &env).await;
        }
        // Not used by these CLIs themselves; there for a user's own MCP setup to reference.
        env.push(("WORKBENCH_AGENT_TOKEN".into(), Some(token)));
        let current = entry.rec.lock().info.agent.as_ref().map(|a| a.session_id.clone()).unwrap_or_default();
        let (cont, session_id) = match (kind, cont) {
            (ProviderKind::Kimi, Continue::Resume(id)) => (Continue::Resume(id.clone()), id),
            (ProviderKind::Gemini, Continue::Resume(id)) => {
                // A session that never started has no file (resuming it fails): start it
                // again under its id. In a dev container its files are out of sight.
                let exists = container.is_some() || {
                    let (g, dir, i) = (gemini::gemini_dir(env_value(&env, "GEMINI_CLI_HOME").as_deref()), cwd.clone(), id.clone());
                    tokio::task::spawn_blocking(move || gemini::session_exists(&g, &dir, &i)).await.unwrap_or(false)
                };
                if exists { (Continue::Resume(id.clone()), id) } else { (Continue::New, id) }
            }
            (ProviderKind::Gemini, _) => {
                let id = if transcript::is_uuid(&current) { current } else { uuid::Uuid::new_v4().to_string() };
                (Continue::New, id)
            }
            _ => (Continue::New, String::new()),
        };
        // Aider has no conversations to resume, but it may restore the chat history it wrote for
        // the session: that conversation goes on, and has heard of the avatar.
        let restores = kind == ProviderKind::Aider && self.aider_restore(entry, &cwd, restarted).await;
        let new = cont == Continue::New && !restores;
        new_conversation(state, entry, restarted, new, prompt.is_none() && again.is_some()).await;
        let prompt = told_again(prompt, again.filter(|_| new), kind, container.is_some());
        // Kimi Code restores its model, effort, permission and plan mode from the session (its `wire.jsonl`),
        // and a flag would undo what the user changed since; it has none for going back to asking.
        let restores_own = kind == ProviderKind::Kimi && restarted && matches!(cont, Continue::Resume(_));
        // Aider names the server in the model (`ollama_chat/qwen3`).
        let model = api.as_ref().and_then(|a| a.model.as_deref()).or(local.as_ref().map(|l| l.model.as_str())).or(launch.model.as_deref().filter(|_| !restores_own));
        let args = LaunchArgs {
            model,
            // Only as set inside an Aider session (`options`): none of these is started with one.
            effort: launch.effort.as_deref().filter(|_| kind == ProviderKind::Aider),
            permission: launch.permission_mode.as_deref().filter(|_| !restores_own).and_then(|m| provider.permission_preset(m)),
            add_dirs: &add_dirs,
            extra_args: &provider.args,
            mcp: None,
            prompt: None,
        };
        let command = command.to_string_lossy();
        let argv = match kind {
            ProviderKind::Kimi => providers::kimi_argv(&command, &cont, &args),
            ProviderKind::Gemini => providers::gemini_argv(&command, &cont, &session_id, &args),
            ProviderKind::Aider => providers::aider_argv(&command, restores, &args),
            _ => providers::custom_argv(&command, &args),
        };
        let home = (kind == ProviderKind::Kimi).then(|| kimi::kimi_home(env_value(&env, "KIMI_CODE_HOME").as_deref()));
        let known = match (&home, session_id.is_empty()) {
            (Some(h), true) => {
                let h = h.clone();
                let ids: HashSet<String> =
                    tokio::task::spawn_blocking(move || kimi::load_index(&h).into_iter().map(|e| e.session_id).collect()).await.unwrap_or_default();
                Some(Arc::new(ids))
            }
            _ => None,
        };
        let kimi_watch = known.is_some().then(KimiWatch::default);
        let display = display_argv(&argv, &[]);
        let now = util::now_ms();
        self.update(entry, |r| {
            r.info.argv = display;
            r.transcript_path = None;
            r.options_read = None;
            if let Some(a) = r.info.agent.as_mut() {
                a.permission_mode = launch.permission_mode.clone();
                a.session_id = session_id.clone();
                a.state = AgentState::Starting;
                a.attention = None;
                a.remote_control = false;
            }
            true
        });
        let options = options::Watch::new(&provider, &launch);
        *entry.rt.lock() = AgentRt { pending_since: known.is_some().then_some(now), home, kimi_known: known, options, ..Default::default() };
        let spec = pty::LaunchSpec { argv, cwd, env, cols: 0, rows: 0, redact: vec![] };
        self.launch(state, entry, spec, true).await?;
        if let Some(pty) = entry.running_pty() {
            tokio::spawn(activity_loop(state.clone(), entry.clone(), pty, kimi_watch, now));
        }
        if let Some(p) = prompt {
            deliver_later(state, entry, p, submit_prompt);
        }
        Ok(())
    }

    /// Optional flags the installed Codex supports, from its `--help` (cached per
    /// executable and modification time). Without an answer, none are used.
    async fn codex_features(&self, command: &Path) -> providers::CodexFeatures {
        let mtime = std::fs::metadata(command).and_then(|m| m.modified()).ok();
        if let Some(t) = mtime {
            if let Some((cached_t, f)) = self.codex_features.lock().get(command) {
                if *cached_t == t {
                    return *f;
                }
            }
        }
        let cwd = std::env::temp_dir();
        let help = match util::os::exe::resolve(&command.to_string_lossy()) {
            // Windows: an npm shim runs as node and its script, not through cmd.exe.
            Some(r) => {
                let mut cmd = util::os::exe::command(&r);
                cmd.arg("--help").current_dir(&cwd);
                util::proc::run_cmd(cmd, Duration::from_secs(15)).await
            }
            None => util::proc::run(&command.to_string_lossy(), &["--help"], &cwd, Duration::from_secs(15)).await,
        };
        match help {
            Ok(out) if out.ok() => {
                let f = providers::CodexFeatures::from_help(&out.stdout);
                if let Some(t) = mtime {
                    self.codex_features.lock().insert(command.to_path_buf(), (t, f));
                }
                f
            }
            Ok(out) => {
                tracing::warn!("`{} --help` failed: {}", command.display(), transcript::clean_line(&out.message(), 200));
                providers::CodexFeatures::default()
            }
            Err(e) => {
                tracing::warn!("`{} --help` failed: {}", command.display(), e.message);
                providers::CodexFeatures::default()
            }
        }
    }

    // ------------------------------------------------------------ codex, kimi, activity

    /// Hosted sessions of `kind` and CLI home `home` still waiting for their id:
    /// `(pending, leader pid = process session id, entry)`. Sessions of another home
    /// (`CODEX_HOME`, `KIMI_CODE_HOME`) write elsewhere and never compete.
    fn pending_sessions(&self, kind: ProviderKind, home: &Path) -> Vec<(codex::Pending, u32, Arc<Entry>)> {
        self.all()
            .into_iter()
            .filter_map(|e| {
                let pty = e.running_pty()?;
                let pending = {
                    let r = e.rec.lock();
                    let a = r.info.agent.as_ref()?;
                    if a.provider != kind || !a.session_id.is_empty() {
                        return None;
                    }
                    let rt = e.rt.lock();
                    if rt.home.as_deref().is_some_and(|h| h != home) {
                        return None;
                    }
                    codex::Pending { terminal_id: e.id.clone(), cwd: r.info.cwd.clone(), launched_at: rt.pending_since?, fork_of: rt.fork_of.clone() }
                };
                Some((pending, pty.pid, e))
            })
            .collect()
    }

    /// Process session ids of the running hosted sessions of `kind`.
    fn agent_sids(&self, kind: ProviderKind) -> HashSet<u32> {
        self.all()
            .into_iter()
            .filter(|e| e.rec.lock().info.agent.as_ref().is_some_and(|a| a.provider == kind))
            .filter_map(|e| e.running_pty().map(|p| p.pid))
            .collect()
    }

    /// Session ids other terminals already have.
    fn claimed_ids(&self, except: &str) -> HashSet<String> {
        self.all()
            .into_iter()
            .filter(|e| e.id != except)
            .filter_map(|e| e.rec.lock().info.agent.as_ref().map(|a| a.session_id.clone()).filter(|s| !s.is_empty()))
            .collect()
    }

    /// The rollout of a new or forked Codex session, when the evidence is unambiguous: the
    /// file its own processes hold open, or else the only candidate while no other hosted
    /// session there waits, provided nothing outside the waiting sessions holds it or runs
    /// Codex in that folder (a Codex in another terminal or an editor writes rollouts
    /// there too). A candidate found to be someone else's is remembered in `w.foreign`.
    async fn codex_discover(&self, entry: &Entry, w: &mut CodexWatch) -> Option<(String, PathBuf)> {
        let pending: Vec<(codex::Pending, u32)> = self.pending_sessions(ProviderKind::Codex, &w.home).into_iter().map(|(p, pid, _)| (p, pid)).collect();
        let me = pending.iter().find(|(p, _)| p.terminal_id == entry.id)?.0.clone();
        let claimed = self.claimed_ids(&entry.id);
        let (home, foreign) = (w.home.clone(), w.foreign.clone());
        let (found, not_ours) = tokio::task::spawn_blocking(move || {
            let mut candidates = codex::recent_candidates(&home, me.launched_at);
            candidates.retain(|c| util::os::path::same_dir(&c.meta.cwd, &me.cwd) && !foreign.contains(&c.path));
            if candidates.is_empty() {
                return (None, None);
            }
            let sessions: Vec<(String, u32)> = pending.iter().map(|(p, pid)| (p.terminal_id.clone(), *pid)).collect();
            let paths: Vec<PathBuf> = candidates.iter().map(|c| c.path.clone()).collect();
            let held = codex::holders(&sessions, &paths);
            for c in &mut candidates {
                c.holders = held.get(&c.path).cloned().unwrap_or_default();
            }
            let ours: HashSet<u32> = pending.iter().map(|(_, pid)| *pid).collect();
            let all: Vec<codex::Pending> = pending.into_iter().map(|(p, _)| p).collect();
            match codex::choose(&me, &all, &candidates, &claimed) {
                codex::Choice::Certain(c) => (Some((c.meta.id.clone(), c.path.clone())), None),
                codex::Choice::Unproven(c) => {
                    if codex::held_elsewhere(&c.path, &ours) || pty::cli_running_in(Path::new(&me.cwd), "codex", "/@openai/codex/", &ours) {
                        (None, Some(c.path.clone()))
                    } else {
                        (Some((c.meta.id.clone(), c.path.clone())), None)
                    }
                }
                codex::Choice::Unknown => (None, None),
            }
        })
        .await
        .ok()?;
        if let Some(p) = not_ours {
            tracing::debug!(terminal = %entry.id, "codex rollout {} belongs to a session outside Workbench", p.display());
            w.foreign.insert(p);
        }
        found
    }

    /// The id of a new Kimi session: the new index entry of its folder that the evidence
    /// gives it (`kimi::assign`: its own screen shows the id, or it is the only entry it can
    /// have created and no other waiting hosted session of that folder and Kimi home could
    /// have). Without a screen, only while no Kimi outside the hosted sessions runs in that
    /// folder: one in another terminal writes entries there too.
    async fn kimi_discover(&self, entry: &Arc<Entry>, w: &mut KimiWatch) -> Option<String> {
        let home = entry.rt.lock().home.clone()?;
        let waiting = self.pending_sessions(ProviderKind::Kimi, &home);
        let cwd = waiting.iter().find(|(p, _, _)| p.terminal_id == entry.id)?.0.cwd.clone();
        let waiting: Vec<(String, Arc<HashSet<String>>, Arc<Entry>)> = waiting
            .into_iter()
            .filter(|(p, _, _)| util::os::path::same_dir(&p.cwd, &cwd))
            .filter_map(|(p, _, e)| {
                let known = e.rt.lock().kimi_known.clone()?;
                Some((p.terminal_id, known, e))
            })
            .collect();
        let claimed = self.claimed_ids(&entry.id);
        let ours = self.agent_sids(ProviderKind::Kimi);
        let (me, ambiguous) = (entry.id.clone(), w.ambiguous.clone());
        let (found, unsure) = tokio::task::spawn_blocking(move || {
            let entries = kimi::load_index(&home);
            let waiting: Vec<kimi::Waiting> = waiting
                .iter()
                .map(|(t, known, e)| kimi::Waiting {
                    terminal_id: t.clone(),
                    known: known.clone(),
                    on_screen: kimi::id_on_screen(&pty::screen_text(&mut e.screen.mirror(), 80)),
                })
                .collect();
            match kimi::assign(&cwd, &entries, &waiting, &claimed).remove(&me) {
                Some((id, kimi::Evidence::Screen)) => (Some(id), None),
                Some((id, kimi::Evidence::Elimination)) => {
                    if ambiguous.contains(&id) {
                        (None, None)
                    } else if pty::cli_running_in(Path::new(&cwd), "kimi", "/@moonshot-ai/kimi-code/", &ours) {
                        (None, Some(id))
                    } else {
                        (Some(id), None)
                    }
                }
                None => (None, None),
            }
        })
        .await
        .ok()?;
        if let Some(id) = unsure {
            tracing::debug!(terminal = %entry.id, "kimi session {id} may belong to a Kimi outside Workbench");
            w.ambiguous.insert(id);
        }
        found
    }

    /// Record a discovered session id (and the file it writes).
    fn set_discovered(&self, entry: &Entry, id: String, path: Option<String>) {
        entry.rt.lock().pending_since = None;
        self.update(entry, |r| {
            if let Some(p) = path {
                r.transcript_path = Some(p);
            }
            match r.info.agent.as_mut() {
                Some(a) if a.session_id != id => {
                    a.session_id = id;
                    true
                }
                _ => false,
            }
        });
    }

    fn apply_codex(&self, state: &AppState, entry: &Entry, events: Vec<codex::Event>) {
        if events.is_empty() {
            return;
        }
        let (service, default_model) = {
            let (pid, model) = {
                let r = entry.rec.lock();
                (r.info.agent.as_ref().and_then(|a| a.provider_id.clone()), r.info.agent.as_ref().and_then(|a| a.model.clone()))
            };
            let cfg = state.config.read();
            match providers::find(&cfg.agents, pid.as_deref()) {
                Some(p) => (p.api.as_ref().map(|a| a.service.trim().to_lowercase()), p.model.clone().or(model)),
                None => (None, model),
            }
        };
        let usages: Vec<(TokenUsage, Option<i64>)> = events
            .iter()
            .filter_map(|e| match e {
                codex::Event::Usage { usage, at } => Some((*usage, *at)),
                _ => None,
            })
            .collect();
        let now = util::now_ms();
        let mut rec = entry.rec.lock();
        let title_locked = rec.title_locked;
        let mut new_title = None;
        let own = rec.info.agent.as_ref().map(|a| a.session_id.clone()).unwrap_or_default();
        let followed = follow_codex(&mut rec, &mut entry.rt.lock().options, &own, &events);
        let mut out = {
            let Some(agent) = rec.info.agent.as_mut() else { return };
            // Untitled sessions take their first prompt as title: the user's own words, without the
            // avatar brief that may follow them.
            if agent.title.is_none() && !title_locked {
                let first = events.iter().find_map(|e| match e {
                    codex::Event::UserMessage(m) if !codex::injected(m) => own_prompt(m).map(title_from_prompt),
                    _ => None,
                });
                if let Some(t) = first.filter(|t| !t.is_empty()) {
                    agent.title = Some(t.clone());
                    new_title = Some(t);
                }
            }
            let mut rt = entry.rt.lock();
            rt.cost_managed = service.as_deref().is_some_and(models::is_priced_service);
            if rt.cost_managed {
                agent.priced = true;
            }
            let mut out = codex::apply(agent, &mut rt.codex, events, now);
            for (usage, at) in usages {
                let model = agent.model.clone().unwrap_or_default();
                out.changed |= self.apply_usage(agent, &mut rt, service.as_deref(), default_model.as_deref(), String::new(), model, at, usage);
            }
            if out.turn_ended {
                rt.turn_done = true;
            }
            out
        };
        out.changed |= followed;
        let mut changed = out.changed;
        if let Some(t) = new_title {
            rec.info.title = t;
            changed = true;
        }
        if changed {
            entry.meta_dirty.store(true, Ordering::Relaxed);
            self.emit_locked("terminal.updated", entry, &rec);
        }
        if out.attention {
            self.emit_attention_locked(entry, &rec);
        }
    }

    /// A dialog of a Codex, Kimi, Gemini, Aider or custom CLI on the session's screen right now (Claude
    /// Code's dialogs come through hooks). The texts Workbench itself put into the session last
    /// (`AgentRt::pasted`) are no dialog where the screen shows their echo (`providers::dialog_beside`):
    /// a dialog beside them is one, whatever they said.
    pub(crate) fn screen_dialog(&self, entry: &Entry) -> Option<(AgentState, &'static str)> {
        let kind = entry.rec.lock().info.agent.as_ref()?.provider;
        if kind == ProviderKind::Claude {
            return None;
        }
        let text = pty::visible_text(&mut entry.screen.mirror(), DIALOG_ROWS);
        let pasted = entry.rt.lock().pasted.clone();
        let sent: Vec<&str> = pasted.iter().map(String::as_str).collect();
        providers::dialog_beside(kind, &text, &sent)
    }

    /// Notes the text Workbench is about to paste or type into an agent session (`AgentRt::pasted`),
    /// before it goes in: a look at the screen in between already sees its echo.
    pub(super) fn note_sent(&self, entry: &Entry, text: &str) {
        if entry.kind() != TerminalKind::Agent || text.is_empty() {
            return;
        }
        let mut rt = entry.rt.lock();
        rt.pasted.push_back(text.to_string());
        while rt.pasted.len() > PASTES_KEPT || (rt.pasted.len() > 1 && rt.pasted.iter().map(String::len).sum::<usize>() > PASTED_BYTES) {
            rt.pasted.pop_front();
        }
    }

    /// Why text must not be typed into this agent session now (`None`: it may, and always
    /// for other terminals): its state says it shows a dialog or is starting, or a dialog
    /// of its CLI is on screen (checked now, not at the watcher's last look). Into a
    /// dialog, the Enter after a paste picks the highlighted choice ("Yes, proceed").
    pub(crate) fn prompt_refusal(&self, entry: &Entry) -> Option<&'static str> {
        let st = entry.rec.lock().info.agent.as_ref().map(|a| a.state)?;
        input_refusal(st).or_else(|| self.screen_dialog(entry).and_then(|(s, _)| input_refusal(s)))
    }

    /// Whether `ask` may pick this session by itself (no terminal named). Claude Code:
    /// when its state takes a prompt (hooks report its dialogs). Codex and Kimi: only idle
    /// after a turn of this process ended, with no dialog of theirs on screen; neither the
    /// rollout nor the output heuristic sees their dialogs, and right after startup a trust
    /// or sign-in screen may be up. Custom CLIs: never, nothing tells their dialogs from
    /// their prompt.
    fn takes_prompt_unasked(&self, e: &Entry) -> bool {
        let (kind, st) = {
            let r = e.rec.lock();
            let Some(a) = r.info.agent.as_ref() else { return false };
            (a.provider, a.state)
        };
        match kind {
            ProviderKind::Claude => accepts_prompt(st),
            ProviderKind::Codex | ProviderKind::Kimi | ProviderKind::Gemini | ProviderKind::Aider => {
                let settled = {
                    let rt = e.rt.lock();
                    rt.turn_done && rt.screen_dialog.is_none()
                };
                matches!(st, AgentState::Idle | AgentState::Error) && settled && self.screen_dialog(e).is_none()
            }
            ProviderKind::Custom => false,
        }
    }

    /// Follow a CLI's dialogs on its screen (Codex, Kimi and custom CLIs report none): the
    /// session needs permission or input while one shows (with an attention event), and
    /// returns to `after` once it is gone (`None`: for Codex, working while its turn is
    /// open, else idle, or starting when the dialog came up during startup).
    fn check_screen_dialog(&self, entry: &Entry, after: Option<AgentState>) {
        let seen = self.screen_dialog(entry);
        let now = util::now_ms();
        let mut rec = entry.rec.lock();
        let Some(a) = rec.info.agent.as_mut() else { return };
        let mut rt = entry.rt.lock();
        let interruptible = |s: AgentState| matches!(s, AgentState::Starting | AgentState::Idle | AgentState::Working);
        let mut attention = false;
        match (seen, rt.screen_dialog) {
            (None, None) => return,
            (Some((s, note)), prev) => {
                rt.dialog_misses = 0;
                let before = match prev {
                    // Still up: only undo, quietly, a state a watcher set meanwhile.
                    Some((p, before)) if p == s => {
                        if a.state == s || !interruptible(a.state) {
                            return;
                        }
                        before
                    }
                    // Another dialog replaced it.
                    Some((p, before)) if a.state == p || interruptible(a.state) => {
                        attention = true;
                        before
                    }
                    None if interruptible(a.state) => {
                        attention = true;
                        a.state
                    }
                    // Never over an error, an exit or what hooks reported.
                    _ => return,
                };
                rt.screen_dialog = Some((s, before));
                a.state = s;
                a.attention = Some(note.to_string());
                a.last_event_at = now;
            }
            (None, Some((p, before))) => {
                // A redraw can hide it for a moment: gone only on the second look.
                rt.dialog_misses += 1;
                if rt.dialog_misses < 2 {
                    return;
                }
                rt.dialog_misses = 0;
                rt.screen_dialog = None;
                if a.state != p {
                    return;
                }
                a.state = after.unwrap_or(if before == AgentState::Starting {
                    AgentState::Starting
                } else if rt.codex.turn_open {
                    AgentState::Working
                } else {
                    AgentState::Idle
                });
                a.attention = None;
                a.last_event_at = now;
            }
        }
        drop(rt);
        entry.meta_dirty.store(true, Ordering::Relaxed);
        self.emit_locked("terminal.updated", entry, &rec);
        if attention {
            self.emit_attention_locked(entry, &rec);
        }
    }

    /// Heuristic state changes (Starting / Idle / Working only: never over a state a
    /// better source set, never after exit).
    fn set_activity_state(&self, entry: &Entry, s: AgentState) -> bool {
        let now = util::now_ms();
        self.update(entry, |r| match r.info.agent.as_mut() {
            Some(a) if a.state != s && matches!(a.state, AgentState::Starting | AgentState::Idle | AgentState::Working) => {
                a.state = s;
                a.last_event_at = now;
                true
            }
            _ => false,
        })
    }
    // ------------------------------------------------------------ hooks & transcript

    pub(crate) fn apply_hook(&self, id: &str, v: &Value) -> Result<(), ApiError> {
        let entry = self.require(id)?;
        let now = util::now_ms();
        let mut rec = entry.rec.lock();
        let Some(agent) = rec.info.agent.as_mut() else { return Ok(()) };
        let out = {
            let mut rt = entry.rt.lock();
            let mut out = hooks::apply_hook(agent, &mut rt, v, now);
            out.changed |= follow_mode(&mut rec, &mut rt, v);
            out
        };
        let changed = note_transcript(&mut rec, out.transcript_path.clone()) || out.changed;
        if changed {
            entry.meta_dirty.store(true, std::sync::atomic::Ordering::Relaxed);
            self.emit_locked("terminal.updated", &entry, &rec);
        }
        if out.attention {
            self.emit_attention_locked(&entry, &rec);
        }
        drop(rec);
        if out.session_started {
            entry.started.notify_one();
        }
        Ok(())
    }

    /// A `PermissionRequest` hook. When Workbench may answer it (`[agents]
    /// answer_permissions`, a running session, a tool the terminal need not answer), the
    /// hook's response is held until a device answers or the request stops being pending
    /// (`permission`); the response then carries the decision, or none. Claude shows its
    /// own dialog meanwhile, and the first answer wins.
    pub(crate) async fn permission_request(&self, state: &AppState, id: &str, v: &Value) -> Result<Value, ApiError> {
        let entry = self.require(id)?;
        let wait = permission_wait(&state.config.read().agents);
        let answerable = wait.is_some() && permission::answerable(v) && entry.running_pty().is_some();
        let secrets = entry.redact.lock().clone();
        let now = util::now_ms();
        let held = {
            let mut rec = entry.rec.lock();
            let Some(agent) = rec.info.agent.as_mut() else { return Ok(json!({})) };
            let mut rt = entry.rt.lock();
            let out = hooks::apply_hook(agent, &mut rt, v, now);
            // The session's own secrets (project `[agent].env`) are masked as well.
            if let Some(a) = agent.attention.as_mut() {
                *a = crate::secrets::redact(a, &secrets);
            }
            let held = answerable.then(|| {
                let (req, rx) = permission::Request::new(new_permission_id(), v, out.permission_call.clone(), &secrets, now);
                let info = req.info.clone();
                rt.permissions.push(req);
                (info, rx)
            });
            hooks::sync_pending(agent, &rt);
            follow_mode(&mut rec, &mut rt, v);
            drop(rt);
            note_transcript(&mut rec, out.transcript_path.clone());
            entry.meta_dirty.store(true, Ordering::Relaxed);
            self.emit_locked("terminal.updated", &entry, &rec);
            match &held {
                // Every answerable request is announced (a toast with Allow / Deny).
                Some((info, _)) => self.emit_permission_attention_locked(&entry, &rec, info),
                None if out.attention => self.emit_attention_locked(&entry, &rec),
                None => {}
            }
            held
        };
        let Some((info, rx)) = held else { return Ok(json!({})) };
        // Claude shows the dialog as it sends the hook: it may be up already (a quick
        // answer in the terminal may come before the next periodic look).
        entry.look_for_permission_dialog();
        let secs = Duration::from_secs(wait.unwrap_or(permission::MIN_WAIT_SECS));
        // A background subagent's dialog waits for its hooks: never hold it long.
        let limit = if permission::from_subagent(v) { secs.min(permission::SUBAGENT_WAIT) } else { secs };
        let _held = HeldPermission { state: state.clone(), entry: entry.clone(), id: info.id.clone() };
        match tokio::time::timeout(limit, rx).await {
            Ok(Ok(decision)) => Ok(decision),
            // Answered elsewhere, the session moved on, or the wait ran out: no decision,
            // Claude's own prompt decides.
            _ => Ok(json!({})),
        }
    }

    /// A device answers a pending permission request (`POST /api/agents/{id}/permission`).
    /// `409 not_pending` when it is no longer pending.
    ///
    /// Sending the answer is not the session going on: Claude drops a hook's allow for
    /// tools that need the user's own interaction, and after it answered in the terminal.
    /// While the dialog it answered is still on screen the session stays "needs
    /// permission" and the screen check watches it (`permission::Look`).
    pub(crate) fn answer_permission(&self, id: &str, request_id: &str, d: &permission::Decision) -> Result<TerminalInfo, ApiError> {
        let entry = self.require(id)?;
        let gone = || {
            ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "not_pending",
                "This permission request is no longer pending: it was answered in the terminal, timed out, or the session moved on",
            )
        };
        // Before the answer goes out (Claude closes its dialog once it takes it).
        let dialog_up = entry.running_pty().is_some() && permission_dialog_on_screen(&entry);
        let mut rec = entry.rec.lock();
        let Some(agent) = rec.info.agent.as_mut() else { return Err(ApiError::bad_request("that terminal is not an agent session")) };
        let mut rt = entry.rt.lock();
        let first = rt.permissions.current().is_some_and(|p| p.id == request_id);
        let req = rt.permissions.take(request_id).ok_or_else(gone)?;
        let sent = req.answer(d);
        if sent.is_ok() && first {
            match rt.permissions.current() {
                // The session shows its next dialog.
                Some(next) => {
                    rt.pending_permission = Some(rt.permissions.current_tool_use().unwrap_or_else(|| "?".into()));
                    agent.attention = Some(next.summary);
                }
                // Its dialog is up: the session goes on once it closes.
                None if dialog_up && agent.state == AgentState::NeedsPermission => {
                    let key = rt.pending_permission.get_or_insert_with(|| "?".into()).clone();
                    rt.permissions.await_answer(key);
                    agent.attention = Some(permission::ANSWER_SENT.into());
                }
                None => {
                    rt.pending_permission = None;
                    if agent.state == AgentState::NeedsPermission {
                        agent.state = AgentState::Working;
                        agent.attention = None;
                    }
                }
            }
            agent.last_event_at = util::now_ms();
        }
        hooks::sync_pending(agent, &rt);
        drop(rt);
        entry.meta_dirty.store(true, Ordering::Relaxed);
        self.emit_locked("terminal.updated", &entry, &rec);
        let info = entry.info_locked(&rec);
        drop(rec);
        // The hook call had already ended (Claude gave up on it).
        sent.map_err(|_| gone())?;
        tracing::debug!(terminal = %id, "permission request answered from Workbench");
        Ok(info)
    }

    /// A held request's handler ended without an answer from Workbench (timed out, or
    /// Claude hung up): it is no longer answerable here. The terminal still asks.
    fn forget_permission(&self, entry: &Entry, request_id: &str) {
        let mut rec = entry.rec.lock();
        let Some(agent) = rec.info.agent.as_mut() else { return };
        let mut rt = entry.rt.lock();
        if !rt.permissions.remove(request_id) {
            return;
        }
        hooks::sync_pending(agent, &rt);
        drop(rt);
        entry.meta_dirty.store(true, Ordering::Relaxed);
        self.emit_locked("terminal.updated", entry, &rec);
    }

    /// HEURISTIC, one look every 500 ms while a request is pending or an answer awaited
    /// (`permission::Queue::observe_screen`): the first request's dialog was seen and is
    /// gone (answered in the terminal: an allowed tool may run for long before its
    /// `PostToolUse`); a dialog answered from Workbench closed (the session goes on), or
    /// is still up seconds later (Claude did not take the answer: the terminal must).
    fn check_permission_dialog(&self, entry: &Entry) {
        if !entry.rt.lock().permissions.watching() {
            return;
        }
        let visible = permission_dialog_on_screen(entry);
        let mut rec = entry.rec.lock();
        let Some(agent) = rec.info.agent.as_mut() else { return };
        let mut rt = entry.rt.lock();
        // An awaited answer whose prompt the session no longer shows was settled by a hook.
        if rt.permissions.awaiting().is_some_and(|k| rt.pending_permission.as_deref() != Some(k)) {
            rt.permissions.drop_awaiting();
        }
        let mut attention = false;
        match rt.permissions.observe_screen(visible) {
            permission::Look::Nothing => return,
            permission::Look::AnsweredInTerminal => {
                tracing::debug!(terminal = %entry.id, "permission dialog answered in the terminal");
                match rt.permissions.current() {
                    Some(next) => {
                        rt.pending_permission = Some(rt.permissions.current_tool_use().unwrap_or_else(|| "?".into()));
                        agent.attention = Some(next.summary);
                    }
                    None => {
                        rt.pending_permission = None;
                        if agent.state == AgentState::NeedsPermission {
                            agent.state = AgentState::Working;
                            agent.attention = None;
                        }
                    }
                }
            }
            permission::Look::Closed => {
                tracing::debug!(terminal = %entry.id, "the dialog answered from Workbench closed");
                rt.pending_permission = None;
                if agent.state == AgentState::NeedsPermission {
                    agent.state = AgentState::Working;
                    agent.attention = None;
                }
            }
            permission::Look::Ignored => {
                tracing::debug!(terminal = %entry.id, "the dialog answered from Workbench is still up");
                if agent.state != AgentState::NeedsPermission {
                    return;
                }
                agent.attention = Some(permission::ANSWER_IGNORED.into());
                attention = true;
            }
        }
        hooks::sync_pending(agent, &rt);
        drop(rt);
        entry.meta_dirty.store(true, Ordering::Relaxed);
        self.emit_locked("terminal.updated", entry, &rec);
        if attention {
            self.emit_attention_locked(entry, &rec);
        }
    }

    /// Options that are only on the screen (`options::Watch::screen`): ultracode switched while a turn
    /// runs, which is in no record before the next prompt; Gemini's and Aider's.
    fn check_screen_options(&self, entry: &Entry) {
        if !entry.rt.lock().options.reads_screen() {
            return;
        }
        let visible = pty::visible_text(&mut entry.screen.mirror(), usize::MAX);
        let mut rec = entry.rec.lock();
        let mut rt = entry.rt.lock();
        let seen = rt.options.screen(&visible);
        if !seen.is_empty() && follow_options(&mut rec, &mut rt.options, seen) {
            drop(rt);
            entry.meta_dirty.store(true, Ordering::Relaxed);
            self.emit_locked("terminal.updated", entry, &rec);
        }
    }

    pub(crate) fn apply_status(&self, id: &str, v: &Value) -> Result<(), ApiError> {
        let entry = self.require(id)?;
        let mut rec = entry.rec.lock();
        let Some(agent) = rec.info.agent.as_mut() else { return Ok(()) };
        let mut changed = hooks::apply_status(agent, v);
        {
            let mut rt = entry.rt.lock();
            let seen = rt.options.status(v);
            changed |= follow_options(&mut rec, &mut rt.options, seen);
        }
        if changed {
            entry.meta_dirty.store(true, std::sync::atomic::Ordering::Relaxed);
            self.emit_locked("terminal.updated", &entry, &rec);
        }
        Ok(())
    }

    /// Add one transcript usage record to the session: once per message id, and priced at
    /// the service's own rates when it publishes them.
    fn apply_usage(
        &self,
        agent: &mut AgentInfo,
        rt: &mut AgentRt,
        service: Option<&str>,
        default_model: Option<&str>,
        id: String,
        model: String,
        at: Option<i64>,
        usage: TokenUsage,
    ) -> bool {
        if !id.is_empty() && !rt.usage_ids.insert(id) {
            return false;
        }
        agent.usage.get_or_insert_with(Default::default).add(usage);
        let model = if model.is_empty() { default_model.unwrap_or("") } else { model.as_str() };
        if let Some(price) = service.and_then(|s| models::price_for(s, model)) {
            let total = agent.usage_cost_usd.unwrap_or(0.0) + models::estimate(price, usage, at);
            agent.usage_cost_usd = Some(total);
            agent.cost_usd = Some((total * 1_000_000.0).round() / 1_000_000.0);
        }
        true
    }

    fn apply_records(&self, state: &AppState, entry: &Entry, records: Vec<Record>) {
        // A hosted account whose service publishes prices: its tokens are priced here, and
        // the CLI's own estimate (priced for another vendor) is not shown.
        let (service, default_model) = {
            let (pid, model) = {
                let r = entry.rec.lock();
                (r.info.agent.as_ref().and_then(|a| a.provider_id.clone()), r.info.agent.as_ref().and_then(|a| a.model.clone()))
            };
            let cfg = state.config.read();
            match providers::find(&cfg.agents, pid.as_deref()) {
                Some(p) => (p.api.as_ref().map(|a| a.service.trim().to_lowercase()), p.model.clone().or(model)),
                None => (None, model),
            }
        };
        let mut rec = entry.rec.lock();
        let title_locked = rec.title_locked;
        let mut new_title: Option<String> = None;
        let mut changed = false;
        let mut attention = false;
        let mut options = vec![];
        {
            let Some(agent) = rec.info.agent.as_mut() else { return };
            let mut rt = entry.rt.lock();
            rt.cost_managed = service.as_deref().is_some_and(models::is_priced_service);
            if rt.cost_managed {
                agent.priced = true;
            }
            let set_state = |agent: &mut AgentInfo, s: AgentState, changed: &mut bool| {
                if agent.state != s {
                    agent.state = s;
                    *changed = true;
                }
            };
            for r in records {
                match r {
                    Record::Title(t) => {
                        if agent.title.as_deref() != Some(t.as_str()) {
                            agent.title = Some(t.clone());
                            new_title = Some(t);
                            changed = true;
                        }
                    }
                    Record::RemoteUrl(u) => {
                        if agent.remote_url.as_deref() != Some(u.as_str()) {
                            agent.remote_url = Some(u);
                            changed = true;
                        }
                    }
                    Record::Option(c) => options.push(c),
                    Record::PermissionMode(m) => {
                        options.push(options::Change::PermissionMode(m.clone()));
                        if agent.permission_mode.as_deref() != Some(m.as_str()) {
                            agent.permission_mode = Some(m);
                            changed = true;
                        }
                    }
                    Record::Model(m) => {
                        if agent.model.is_none() {
                            agent.model = Some(m);
                            changed = true;
                        }
                    }
                    Record::Cost(c) => {
                        if !rt.cost_managed && !agent.priced {
                            let c = (c * 1000.0).round() / 1000.0;
                            if agent.cost_usd.is_none_or(|old| c > old) {
                                agent.cost_usd = Some(c);
                                changed = true;
                            }
                        }
                    }
                    Record::Usage { id, model, at, usage } => {
                        changed |= self.apply_usage(agent, &mut rt, service.as_deref(), default_model.as_deref(), id, model, at, usage);
                    }
                    Record::ApiError { message, final_attempt } => {
                        if final_attempt {
                            set_state(agent, AgentState::Error, &mut changed);
                            agent.attention = Some(message);
                            attention = true;
                        } else {
                            agent.attention = Some(format!("API error, retrying: {message}"));
                        }
                        changed = true;
                    }
                    Record::TurnStarted => {
                        if !rt.hooks_seen {
                            set_state(agent, AgentState::Working, &mut changed);
                        }
                    }
                    Record::TurnCompleted { id, text } => {
                        if id.is_empty() || rt.last_completed_id.as_deref() != Some(id.as_str()) {
                            rt.last_completed_id = Some(id);
                            let tail = transcript::tail_chars(&text, 600);
                            if agent.last_message.as_deref() != Some(tail.as_str()) {
                                agent.last_message = Some(tail);
                                changed = true;
                            }
                            if !rt.hooks_seen {
                                set_state(agent, AgentState::Idle, &mut changed);
                                agent.unread = true;
                                agent.attention = None;
                                attention = true;
                            }
                        }
                    }
                    Record::TurnEnded => {
                        if !rt.hooks_seen && agent.state == AgentState::Working {
                            set_state(agent, AgentState::Idle, &mut changed);
                        }
                    }
                    Record::Interrupted { at } => {
                        // Hooks do not report interrupts; ignore one older than the last hook.
                        let stale = rt.hooks_seen && at.is_some_and(|t| t < agent.last_event_at);
                        let busy = matches!(agent.state, AgentState::Working | AgentState::NeedsPermission | AgentState::NeedsInput);
                        if busy && !stale {
                            rt.pending_permission = None;
                            rt.permissions.clear();
                            agent.attention = None;
                            set_state(agent, AgentState::Idle, &mut changed);
                        }
                    }
                    Record::ToolResult { tool_use_id } => {
                        rt.open_tools.finished(&tool_use_id);
                        let answered = rt.permissions.resolve_tool_use(&tool_use_id);
                        // Declined in the terminal with feedback: no hook reports it and
                        // the turn goes on; the prompt it waited on is gone.
                        if rt.hooks_seen && rt.pending_permission.as_deref() == Some(tool_use_id.as_str()) {
                            match rt.permissions.current() {
                                Some(next) => {
                                    rt.pending_permission = Some(rt.permissions.current_tool_use().unwrap_or_else(|| "?".into()));
                                    agent.attention = Some(next.summary);
                                }
                                None => {
                                    rt.pending_permission = None;
                                    if agent.state == AgentState::NeedsPermission {
                                        agent.attention = None;
                                        set_state(agent, AgentState::Working, &mut changed);
                                    }
                                }
                            }
                            changed = true;
                        } else if answered {
                            changed = true;
                        }
                    }
                }
            }
            if hooks::sync_pending(agent, &rt) {
                changed = true;
            }
            changed |= follow_options(&mut rec, &mut rt.options, options);
        }
        if let Some(t) = new_title {
            if !title_locked && rec.info.title != t {
                rec.info.title = t;
            }
        }
        if changed {
            entry.meta_dirty.store(true, std::sync::atomic::Ordering::Relaxed);
            self.emit_locked("terminal.updated", entry, &rec);
        }
        if attention {
            self.emit_attention_locked(entry, &rec);
        }
    }

    /// A new session in an untrusted folder waits on Claude's "trust this folder?" dialog
    /// before any hook fires. Surface it as needing the user.
    ///
    /// Also a fallback for setups where hooks cannot run (e.g. `disableAllHooks`): a
    /// session still "starting" after `started_for` with a quiet screen is idle.
    fn check_startup(&self, entry: &Entry, started_for: Duration) {
        let (state, flagged, hooks_seen) = {
            let r = entry.rec.lock();
            let Some(a) = r.info.agent.as_ref() else { return };
            let rt = entry.rt.lock();
            (a.state, rt.trust_prompt, rt.hooks_seen)
        };
        if !(state == AgentState::Starting || (flagged && state == AgentState::NeedsInput)) {
            return;
        }
        let text = pty::screen_text(&mut entry.screen.mirror(), 40);
        let visible = text.contains("trust this folder") || text.contains("Do you trust the files");
        if visible == flagged {
            let quiet = util::now_ms() - entry.screen.last_output_at.load(std::sync::atomic::Ordering::Relaxed) > 3000;
            if !visible && !hooks_seen && state == AgentState::Starting && started_for > Duration::from_secs(20) && quiet {
                self.update(entry, |r| match r.info.agent.as_mut() {
                    Some(a) if a.state == AgentState::Starting => {
                        a.state = AgentState::Idle;
                        true
                    }
                    _ => false,
                });
            }
            return;
        }
        let mut rec = entry.rec.lock();
        let Some(a) = rec.info.agent.as_mut() else { return };
        entry.rt.lock().trust_prompt = visible;
        if visible {
            a.state = AgentState::NeedsInput;
            a.attention = Some("Claude asks whether to trust this folder — answer in the terminal".into());
        } else if a.state == AgentState::NeedsInput {
            a.state = AgentState::Starting;
            a.attention = None;
        }
        entry.meta_dirty.store(true, std::sync::atomic::Ordering::Relaxed);
        self.emit_locked("terminal.updated", entry, &rec);
        if visible {
            self.emit_attention_locked(entry, &rec);
        }
    }

    fn set_remote_url(&self, entry: &Entry, url: String) {
        self.update(entry, |r| match r.info.agent.as_mut() {
            Some(a) if a.remote_url.as_deref() != Some(url.as_str()) => {
                a.remote_url = Some(url);
                true
            }
            _ => false,
        });
    }

    // ------------------------------------------------------------ ask

    /// The project's most recently active running agent that `ask` may pick by itself now
    /// (`takes_prompt_unasked`), of the given provider (`None`: any).
    fn most_recent_agent(&self, project_id: &str, provider: Option<&str>) -> Option<Arc<Entry>> {
        self.all()
            .into_iter()
            .filter(|e| e.running_pty().is_some())
            .filter_map(|e| {
                let key = {
                    let r = e.rec.lock();
                    let a = r.info.agent.as_ref()?;
                    let of_provider = provider.is_none_or(|p| a.provider_id.as_deref().unwrap_or("claude") == p);
                    (r.info.open && r.info.project_id.as_deref() == Some(project_id) && of_provider)
                        .then(|| a.last_event_at.max(e.screen.last_output_at.load(Ordering::Relaxed)))?
                };
                self.takes_prompt_unasked(&e).then_some((key, e))
            })
            .max_by_key(|(k, _)| *k)
            .map(|(_, e)| e)
    }

    /// Paste a prompt into an agent session and press Enter, as `send_text` does, but never into a
    /// dialog that opened meanwhile: after the pause that follows every paste `dialog` is asked, and
    /// when it says yes nothing is pressed (409 `conflict`, [`PASTED_NOT_SENT`]). The Enter that
    /// submits a prompt would pick the dialog's highlighted choice ("Yes, proceed"). The text stays
    /// where the paste put it.
    async fn send_prompt(&self, entry: &Arc<Entry>, text: &str, submit: bool, dialog: impl Fn() -> bool) -> Result<(), ApiError> {
        if text.len() > super::input::MAX_TEXT {
            return Err(ApiError::bad_request("text is too long (1 MB max)"));
        }
        // Held from the paste to the Enter: no other programmatic send comes in between.
        let _g = entry.input_lock.lock().await;
        let pty = entry.running_pty().ok_or_else(|| ApiError::conflict("the terminal is not running"))?;
        entry.look_for_permission_dialog();
        self.note_sent(entry, text);
        let payload = super::input::paste_payload(text, entry.screen.bracketed_paste());
        if !payload.is_empty() {
            pty.write_wait(Bytes::from(payload)).await.map_err(ApiError::conflict)?;
        }
        if submit {
            // TUIs (and paste guards) can swallow an Enter that arrives with the paste.
            let delay = entry.provider().map_or(300, ProviderKind::submit_delay_ms);
            tokio::time::sleep(Duration::from_millis(delay)).await;
            if !entry.pty.lock().as_ref().is_some_and(|p| Arc::ptr_eq(p, &pty)) {
                return Err(ApiError::conflict("the terminal is not running"));
            }
            if dialog() {
                entry.note_sent_or_left(text, false);
                return Err(ApiError::conflict(PASTED_NOT_SENT));
            }
            pty.write_wait(Bytes::from_static(b"\r")).await.map_err(ApiError::conflict)?;
        }
        entry.note_sent_or_left(text, submit);
        Ok(())
    }

    pub(crate) async fn ask(&self, state: &AppState, req: AskRequest) -> Result<TerminalInfo, ApiError> {
        let prompt = req.prompt.trim().to_string();
        if prompt.is_empty() {
            return Err(ApiError::bad_request("prompt is empty"));
        }
        let submit = req.submit.unwrap_or(true);
        if let Some(tid) = req.terminal_id.as_deref().filter(|t| !t.is_empty()) {
            let e = self.require(tid)?;
            if e.kind() != TerminalKind::Agent {
                return Err(ApiError::bad_request("that terminal is not an agent session"));
            }
            if e.running_pty().is_none() {
                return Err(ApiError::conflict("that session is not running; resume it first"));
            }
            let showing = || {
                let st = e.rec.lock().info.agent.as_ref().map(|a| a.state);
                st.is_some_and(|s| !accepts_prompt(s)) || self.screen_dialog(&e).is_some()
            };
            let refused = || ApiError::conflict("that session is showing a prompt (permission, question or trust); answer it first");
            if showing() {
                return Err(refused());
            }
            // Nothing goes in before the prompt the session was started with. That one is pasted a
            // moment after the session is up (`deliver_later`): a text sent at its first idle (the
            // avatar slice telling a session of its avatar) waits for it.
            if !first_prompt_in(&e, FIRST_PROMPT_WAIT).await {
                return Err(ApiError::conflict("that session's first prompt has not gone in yet; try again in a moment"));
            }
            if !e.wait_typing_pause(Duration::from_millis(2500), Duration::from_secs(8)).await {
                return Err(ApiError::conflict("you are typing in that session; try again in a moment"));
            }
            // It may have opened a dialog while we waited.
            if showing() {
                return Err(refused());
            }
            // And it may open one while the text is on its way: the Enter is pressed only when it did
            // not. Claude Code reports its dialogs, so its state is asked again. The other CLIs are
            // read off their screen, which by then shows the text as well: what of a dialog's wording
            // stands in the text itself (a choice named "Yes, proceed"), or in the texts sent before
            // it that the history above still shows, is their echo, not a dialog (`screen_dialog`).
            let opened = || match e.provider() {
                Some(ProviderKind::Claude) | None => showing(),
                Some(_) => self.screen_dialog(&e).is_some(),
            };
            self.send_prompt(&e, &prompt, submit, opened).await?;
            return Ok(e.info());
        }
        let pid = req.project_id.clone().filter(|p| !p.is_empty()).ok_or_else(|| ApiError::bad_request("projectId is required"))?;
        let provider = req.provider.as_deref().map(str::trim).filter(|p| !p.is_empty());
        if !req.new_session {
            if let Some(e) = self.most_recent_agent(&pid, provider) {
                // Never interleave with what the user is typing there.
                if !e.wait_typing_pause(Duration::from_millis(2500), Duration::from_secs(8)).await {
                    return Err(ApiError::conflict("you are typing in that session; try again in a moment"));
                }
                // Unless it opened a dialog meanwhile (then a new session takes the prompt).
                if self.takes_prompt_unasked(&e) {
                    self.send_text(&e.id, &prompt, submit).await?;
                    self.update(&e, |r| {
                        let was = r.info.open;
                        r.info.open = true;
                        !was
                    });
                    return Ok(e.info());
                }
            }
        }
        let request = AgentRequest {
            project_id: pid,
            provider: provider.map(str::to_string),
            prompt: Some(prompt.clone()),
            name: req.name.clone(),
            ..Default::default()
        };
        if submit {
            return self.spawn_agent(state, request).await;
        }
        // Not submitted: start empty and paste once the session takes input.
        let info = self.spawn_agent(state, AgentRequest { prompt: None, ..request }).await?;
        if let Some(e) = self.get(&info.id) {
            deliver_later(state, &e, prompt, false);
        }
        Ok(info)
    }

    /// When `terminal_id` is a hosted agent session whose CLI is confined (it runs its commands
    /// in a sandbox, `Provider::sandboxed`: Codex unless it bypasses it; or it runs none at all,
    /// Claude Code's `--restricted`), how to name it in a refusal; `None` otherwise. Workbench
    /// must not run commands for such a session outside that confinement: MCP `run_start`
    /// refuses it.
    pub fn sandboxed_agent(&self, state: &AppState, terminal_id: &str) -> Option<String> {
        let e = self.get(terminal_id)?;
        let (kind, provider_id, mode, restricted) = {
            let r = e.rec.lock();
            let a = r.info.agent.as_ref()?;
            (a.provider, a.provider_id.clone().unwrap_or_else(|| "claude".into()), a.permission_mode.clone(), r.launch.as_ref().is_some_and(|l| l.restricted))
        };
        let cfg = state.config.read().agents.clone();
        let (sandboxed, label) = match providers::find(&cfg, Some(&provider_id)) {
            Some(p) if p.kind == kind => (p.sandboxed(mode.as_deref()), p.label),
            // Its provider is gone from config.toml: judge by the kind and mode alone.
            _ => {
                let dangerous = mode.as_deref().and_then(|m| kind.permission_modes().iter().find(|x| x.id == m)).is_some_and(|x| x.dangerous);
                (kind == ProviderKind::Codex && !dangerous, provider_id)
            }
        };
        let preset = mode.as_deref().and_then(|m| kind.permission_modes().iter().find(|x| x.id == m)).map(|x| x.label);
        if restricted {
            return Some(format!("This {label} session (restricted)"));
        }
        sandboxed.then(|| match preset {
            Some(p) => format!("This {label} session ({p})"),
            None => format!("This {label} session"),
        })
    }

    // ------------------------------------------------------------ remote control

    pub(crate) async fn spawn_remote_control(&self, state: &AppState, req: RemoteControlRequest) -> Result<TerminalInfo, ApiError> {
        let project = state.projects.require(&req.project_id)?;
        let mode = req.spawn.as_deref().unwrap_or("same-dir");
        if !["same-dir", "worktree", "session"].contains(&mode) {
            return Err(ApiError::bad_request("spawn must be same-dir, worktree or session"));
        }
        let command = {
            let cfg = state.config.read();
            resolve_command(&cfg.agents.command).ok_or_else(|| ApiError::not_configured("Claude Code was not found; set [agents].command"))?
        };
        let mut argv = vec![command.to_string_lossy().into_owned(), "remote-control".into(), "--spawn".into(), mode.into()];
        let name = non_empty(req.name.clone()).map(|n| transcript::clean_line(&n, 60));
        if let Some(n) = &name {
            argv.extend(["--name".into(), n.clone()]);
        }
        if let Some(p) = non_empty(req.permission_mode.clone()) {
            if !PERMISSION_MODES.contains(&p.as_str()) {
                return Err(ApiError::bad_request("invalid permission mode"));
            }
            argv.extend(["--permission-mode".into(), p]);
        }
        let title = match &name {
            Some(n) => format!("Remote Control · {n}"),
            None => "Remote Control".into(),
        };
        let info = self
            .spawn(
                state,
                super::SpawnSpec {
                    kind: TerminalKind::Command,
                    title,
                    project_id: Some(project.id.clone()),
                    cwd: project.root.clone(),
                    argv,
                    env: vec![],
                    cols: Some(120),
                    rows: Some(32),
                    meta: json!({ "remoteControlServer": true, "spawn": mode, "urls": [] }),
                },
            )
            .await?;
        if let Some(e) = self.get(&info.id) {
            watch_remote_control(state, &e);
        }
        Ok(info)
    }

    fn add_remote_urls(&self, entry: &Entry, found: Vec<String>) {
        if found.is_empty() {
            return;
        }
        self.update(entry, |r| {
            let mut urls: Vec<String> = r
                .info
                .meta
                .get("urls")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            let before = urls.len();
            for u in found {
                if !urls.contains(&u) && urls.len() < 10 {
                    urls.push(u);
                }
            }
            if urls.len() == before {
                return false;
            }
            r.info.meta["urls"] = json!(urls);
            true
        });
    }

    // ------------------------------------------------------------ listings

    /// Past conversations of a provider (`None`: Claude Code) in a project, newest first.
    /// Read-only: Claude's transcripts, Codex's rollouts, Kimi's session index.
    pub(crate) async fn history(&self, state: &AppState, project_id: &str, provider: Option<&str>, limit: usize) -> Result<Vec<HistoryEntry>, ApiError> {
        let project = state.projects.require(project_id)?;
        let cfg = state.config.read().agents.clone();
        let provider = find_provider(&cfg, Some(provider.unwrap_or("claude")))?;
        // The session environment decides where the CLI keeps its files: the project
        // overlay's value, else the provider's.
        let env_dir = |key: &str| {
            project
                .config
                .agent
                .env
                .get(key)
                .or_else(|| provider.env.get(key))
                .filter(|v| !v.contains("${"))
                .cloned()
        };
        let st = state.clone();
        let root = project.root.clone();
        let join = |e: tokio::task::JoinError| ApiError::internal(e.to_string());
        // A prompt as a row shows it: the user's own words, never the avatar brief that followed them.
        fn own(prompt: Option<String>) -> Option<String> {
            prompt.as_deref().and_then(own_prompt).map(str::to_string)
        }
        let mut rows: Vec<HistoryEntry> = match provider.kind {
            ProviderKind::Claude => {
                let dir = transcript::project_dir(&transcript::claude_dir(env_dir("CLAUDE_CONFIG_DIR").as_deref()), &root);
                let rows = tokio::task::spawn_blocking(move || st.terminals.history.lock().list(&dir, limit)).await.map_err(join)?;
                rows.into_iter()
                    .map(|(id, last, size, s)| {
                        let first_prompt = own(s.first_prompt);
                        let title = s.ai_title.clone().or_else(|| first_prompt.clone()).unwrap_or_else(|| "(untitled session)".into());
                        HistoryEntry {
                            first_prompt: first_prompt.filter(|p| *p != title),
                            title,
                            id,
                            last_activity: last,
                            size_bytes: size,
                            git_branch: s.git_branch,
                            last_message: None,
                            ..Default::default()
                        }
                    })
                    .collect()
            }
            ProviderKind::Codex => {
                let home = codex::codex_home(env_dir("CODEX_HOME").as_deref());
                let rows = tokio::task::spawn_blocking(move || st.terminals.codex_history.lock().list(&home, &root, limit)).await.map_err(join)?;
                rows.into_iter()
                    .map(|(s, last, size)| HistoryEntry {
                        title: own(s.first_prompt).unwrap_or_else(|| "(untitled session)".into()),
                        id: s.id,
                        last_activity: last,
                        size_bytes: size,
                        git_branch: s.git_branch,
                        last_message: s.last_message,
                        ..Default::default()
                    })
                    .collect()
            }
            ProviderKind::Kimi => {
                let home = kimi::kimi_home(env_dir("KIMI_CODE_HOME").as_deref());
                tokio::task::spawn_blocking(move || {
                    let root_s = root.to_string_lossy();
                    let entries: Vec<kimi::IndexEntry> =
                        kimi::load_index(&home).into_iter().filter(|e| util::os::path::dir_within(&e.work_dir, &root_s)).collect();
                    // Newest entries last in the index; read at most a few hundred.
                    let mut rows: Vec<HistoryEntry> = entries
                        .iter()
                        .rev()
                        .take(400)
                        .map(|e| {
                            let s = kimi::summarize(&home, e);
                            let last_prompt = own(s.last_prompt);
                            let title = own(s.title).or_else(|| last_prompt.clone()).unwrap_or_else(|| "(untitled session)".into());
                            HistoryEntry {
                                first_prompt: last_prompt.filter(|p| *p != title),
                                title,
                                id: s.id,
                                last_activity: s.updated_at.unwrap_or(0),
                                ..Default::default()
                            }
                        })
                        .collect();
                    rows.sort_by(|a, b| b.last_activity.cmp(&a.last_activity));
                    rows.truncate(limit);
                    rows
                })
                .await
                .map_err(join)?
            }
            ProviderKind::Gemini => {
                let dir = gemini::gemini_dir(env_dir("GEMINI_CLI_HOME").as_deref());
                tokio::task::spawn_blocking(move || {
                    gemini::list(&dir, &root, limit)
                        .into_iter()
                        .map(|s| HistoryEntry {
                            title: own(s.first_prompt).unwrap_or_else(|| "(untitled session)".into()),
                            id: s.id,
                            last_activity: s.last_activity,
                            size_bytes: s.size,
                            last_message: s.last_message,
                            ..Default::default()
                        })
                        .collect()
                })
                .await
                .map_err(join)?
            }
            ProviderKind::Aider | ProviderKind::Custom => vec![],
        };
        let hosted: Vec<(String, String, bool)> = self
            .all()
            .iter()
            .filter_map(|e| {
                let r = e.rec.lock();
                let a = r.info.agent.as_ref()?;
                (a.provider_id.as_deref().unwrap_or("claude") == provider.id && !a.session_id.is_empty()).then(|| (a.session_id.clone(), e.id.clone(), r.info.open))
            })
            .collect();
        for row in &mut rows {
            row.provider = provider.id.clone();
            if let Some(h) = hosted.iter().find(|h| h.0 == row.id) {
                row.terminal_id = Some(h.1.clone());
                row.open = h.2;
            }
        }
        Ok(rows)
    }

    /// Live Claude sessions on this machine that Workbench does not host.
    pub(crate) async fn external(&self, state: &AppState) -> Vec<transcript::ExternalSession> {
        let (pids, sessions): (HashSet<u32>, HashSet<String>) = {
            let mut pids = HashSet::new();
            let mut sessions = HashSet::new();
            for e in self.all() {
                if let Some(p) = e.running_pty() {
                    pids.insert(p.pid);
                }
                if let Some(a) = e.rec.lock().info.agent.as_ref() {
                    sessions.insert(a.session_id.clone());
                }
            }
            (pids, sessions)
        };
        let dirs = claude_dirs(&state.config.read().agents);
        let mut list = tokio::task::spawn_blocking(move || dirs.iter().flat_map(|d| transcript::read_live_sessions(d)).collect::<Vec<_>>()).await.unwrap_or_default();
        list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        // Accounts list their sessions in one folder (`peers`), so a session is read once for each.
        let mut seen = HashSet::new();
        // The pid as the session file has it: a negative one is no process.
        list.retain(|s| {
            u32::try_from(s.pid).is_ok_and(|p| crate::util::os::proc::pid_alive(p) && !pids.contains(&p)) && !sessions.contains(&s.session_id) && seen.insert(s.pid)
        });
        for s in &mut list {
            s.project_id = state.projects.find_by_path(Path::new(&s.cwd)).map(|p| p.id.clone());
        }
        list
    }
}

/// Write what the user changed inside the session into the options it is started with again
/// (`options`), and show ultracode as it is now. Returns whether anything changed.
fn follow_options(rec: &mut store::Record, watch: &mut options::Watch, changes: impl IntoIterator<Item = options::Change>) -> bool {
    let Some(launch) = rec.launch.as_mut() else { return false };
    let name = launch.name.clone();
    let mut changed = false;
    for c in changes {
        changed |= watch.apply(launch, c);
    }
    if changed {
        if let Some(a) = rec.info.agent.as_mut().filter(|a| a.provider != ProviderKind::Claude) {
            a.permission_mode = launch.permission_mode.clone();
            // Codex's rollout says these itself (`codex::apply`).
            if a.provider != ProviderKind::Codex {
                (a.model, a.effort) = (launch.model.clone(), launch.effort.clone());
            }
        }
        // The tab shows the name it was started with: it follows a `/rename`, unless it was renamed itself.
        if let Some(new) = launch.name.as_ref().filter(|_| launch.name != name && name.as_deref() == Some(rec.info.title.as_str())) {
            rec.info.title = new.clone();
        }
        if let Some(m) = rec.info.meta.as_object_mut() {
            if launch.ultracode {
                m.insert("ultracode".into(), json!(true));
            } else {
                m.remove("ultracode");
            }
        }
    }
    changed
}

/// The settings a Codex rollout names. What the session may do now is told as it is, also a mode it does
/// not come back in (`options::Watch::set_mode`): what Workbench lets it start or run follows from it.
fn follow_codex(rec: &mut store::Record, watch: &mut options::Watch, own: &str, events: &[codex::Event]) -> bool {
    let mut changed = false;
    for e in events {
        match e {
            codex::Event::Forked => watch.codex_fork(),
            codex::Event::Settings(s) => {
                let Some(launch) = rec.launch.as_ref() else { return changed };
                let seen = watch.codex(launch, own, s);
                let mode = seen.iter().find_map(|c| match c {
                    options::Change::PermissionMode(m) => Some(m.clone()),
                    _ => None,
                });
                changed |= follow_options(rec, watch, seen);
                if let Some(a) = rec.info.agent.as_mut().filter(|a| mode.is_some() && a.permission_mode != mode) {
                    a.permission_mode = mode;
                    changed = true;
                }
            }
            _ => {}
        }
    }
    changed
}

/// The permission mode a hook names: approving a plan, for one, is in no transcript record. A subagent
/// may run in a mode of its own.
fn follow_mode(rec: &mut store::Record, rt: &mut AgentRt, v: &Value) -> bool {
    let mode = v.get("permission_mode").and_then(Value::as_str).filter(|_| !permission::from_subagent(v));
    follow_options(rec, &mut rt.options, mode.map(|m| options::Change::PermissionMode(m.to_string())))
}

/// Follow the session to the transcript a hook names (`/clear`, fork, resume). A dev
/// container session's transcript is a path in the container, not here.
fn note_transcript(rec: &mut store::Record, path: Option<String>) -> bool {
    let inside = super::in_container(&rec.info);
    let Some(tp) = path.filter(|p| !inside && util::os::path::is_absolute_str(p) && p.ends_with(".jsonl") && !util::os::path::segments(p).any(|s| s == "..")) else {
        return false;
    };
    if rec.transcript_path.as_deref() == Some(tp.as_str()) {
        return false;
    }
    rec.transcript_path = Some(tp);
    true
}

/// Whether git tracks `rel` (a path at the repository root `root`). When git cannot
/// tell (not installed, not a repository it accepts), the answer is yes: the caller
/// then treats the file as repository content.
async fn git_tracks(root: &Path, rel: &str) -> bool {
    let mut cmd = tokio::process::Command::new("git");
    cmd.args(["-c", "core.fsmonitor=false", "ls-files", "--error-unmatch", "--"])
        .arg(format!(":(literal){rel}"))
        .current_dir(root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE");
    // `--error-unmatch` exits 1 for a path git does not know.
    !matches!(crate::util::proc::run_cmd(cmd, Duration::from_secs(10)).await, Ok(o) if o.code == Some(1))
}

/// Whether Claude's permission dialog is on the bottom rows of the session's screen.
fn permission_dialog_on_screen(entry: &Entry) -> bool {
    permission::dialog_visible(&pty::visible_text(&mut entry.screen.mirror(), permission::DIALOG_ROWS))
}

/// A permission request id (URL- and JSON-safe, unguessable).
fn new_permission_id() -> String {
    util::random_token(12).replace(['-', '_'], "x")
}

/// A held `PermissionRequest` hook. When its handler ends — answered, timed out, or
/// dropped because Claude hung up — the request is no longer answerable from Workbench.
struct HeldPermission {
    state: AppState,
    entry: Arc<Entry>,
    id: String,
}

impl Drop for HeldPermission {
    fn drop(&mut self) {
        self.state.terminals.forget_permission(&self.entry, &self.id);
    }
}

/// Expand `~/` and `${secret:NAME}` in a project `[agent].env` value. The secrets used
/// are added to `used` (for masking the session's output).
fn expand_env_value(state: &AppState, project: &Project, v: &str, used: &mut Vec<Secret>) -> Result<String, ApiError> {
    let v = if crate::util::os::path::home_relative(v).is_some() {
        crate::config::expand_tilde(v).display().to_string()
    } else {
        v.to_string()
    };
    let mut err = None;
    let out = SECRET_REF.replace_all(&v, |c: &regex::Captures| match state.secret(Some(project), &c[1]) {
        Ok(s) => {
            let value = s.expose().to_string();
            used.push(s);
            value
        }
        Err(e) => {
            err = Some(e);
            String::new()
        }
    });
    match err {
        Some(e) => Err(e),
        None => Ok(out.into_owned()),
    }
}

// ---------------------------------------------------------------- background tasks

const TAIL_BACKLOG: u64 = 4 * 1024 * 1024;

/// Follow the session's transcript while its process runs. `offset: None` skips
/// whatever the file already holds when it first appears.
fn spawn_tail(state: &AppState, entry: &Arc<Entry>, path: PathBuf, offset: Option<u64>) {
    let Some(pty) = entry.running_pty() else { return };
    tokio::spawn(tail_loop(state.clone(), entry.clone(), pty, path, offset));
}

async fn tail_loop(state: AppState, entry: Arc<Entry>, pty: Arc<pty::Pty>, mut path: PathBuf, mut offset: Option<u64>) {
    let mut lines = LineBuffer::default();
    let mut tick: u32 = 0;
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let alive = entry.pty.lock().as_ref().is_some_and(|p| Arc::ptr_eq(p, &pty));
        // Follow the session to a new transcript (/clear, fork) as hooks report it.
        let reported = entry.rec.lock().transcript_path.clone();
        if let Some(tp) = reported {
            let tp = PathBuf::from(tp);
            if tp != path {
                path = tp;
                offset = tokio::fs::metadata(&path).await.ok().map(|m| m.len()).or(Some(0));
                lines.clear();
            }
        }
        let records: Vec<Record> = read_new_lines(&path, &mut offset, &mut lines).await.iter().flat_map(|l| transcript::parse_line(l)).collect();
        if !records.is_empty() {
            state.terminals.apply_records(&state, &entry, records);
        }
        // Not worth a save of its own: it is saved with the next change, together with the options
        // it led to, and reading a little again changes nothing.
        // A session started again meanwhile reads for itself.
        let ours = entry.pty.lock().as_ref().is_none_or(|p| Arc::ptr_eq(p, &pty));
        if let Some(o) = offset.filter(|_| ours) {
            let path = path.display().to_string();
            let mut rec = entry.rec.lock();
            if rec.transcript_path.as_deref() == Some(path.as_str()) {
                rec.options_read = Some(options::ReadTo { path, offset: o.saturating_sub(lines.pending() as u64) });
            }
        }
        tick = tick.wrapping_add(1);
        if tick % 10 == 1 {
            check_bridge(&state, &entry, pty.pid).await;
        }
        if alive && tick >= 3 && tick % 2 == 1 {
            state.terminals.check_startup(&entry, Duration::from_millis(500) * tick);
        }
        if alive {
            state.terminals.check_permission_dialog(&entry);
            state.terminals.check_screen_options(&entry);
        }
        if !alive {
            return;
        }
    }
}

/// The complete lines appended since `offset`. `offset: None` skips whatever the file
/// holds when it first appears; a file that shrank (rewritten) is read from the start.
async fn read_new_lines(path: &Path, offset: &mut Option<u64>, lines: &mut LineBuffer) -> Vec<Vec<u8>> {
    let Ok(md) = tokio::fs::metadata(path).await else { return vec![] };
    let len = md.len();
    let mut start = match *offset {
        None => {
            *offset = Some(len);
            return vec![];
        }
        Some(o) if o > len => {
            // Truncated or replaced: start over.
            lines.clear();
            0
        }
        Some(o) => o,
    };
    if start == len {
        return vec![];
    }
    let mut skip_partial = false;
    if len - start > TAIL_BACKLOG {
        start = len - TAIL_BACKLOG;
        lines.clear();
        skip_partial = true;
    }
    let Ok(mut f) = tokio::fs::File::open(path).await else { return vec![] };
    if f.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return vec![];
    }
    let mut buf = Vec::with_capacity((len - start) as usize);
    if f.take(len - start).read_to_end(&mut buf).await.is_err() {
        return vec![];
    }
    *offset = Some(start + buf.len() as u64);
    let mut data = &buf[..];
    if skip_partial {
        match data.iter().position(|&b| b == b'\n') {
            Some(i) => data = &data[i + 1..],
            None => return vec![],
        }
    }
    let mut out = vec![];
    lines.push(data, |l| out.push(l.to_vec()));
    out
}

/// Waits up to `max` for the prompt the session was started with to go in (`AgentRt::first_prompt`);
/// false: it is still on its way.
async fn first_prompt_in(entry: &Entry, max: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + max;
    loop {
        let on_its_way = entry.rt.lock().first_prompt.as_ref().is_some_and(|w| w.strong_count() > 0);
        if !on_its_way {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Paste a prompt into a session once it is up (Claude: its SessionStart hook; Codex,
/// Kimi and custom CLIs: the first quiet spell after startup), and never into a dialog:
/// while one shows (a trust prompt nobody answered yet, whose highlighted choice the
/// Enter would pick), it waits for as long as the process runs, up to `DELIVER_MAX`.
/// Until it went in, or was given up, what `ask` pastes waits for it (`AgentRt::first_prompt`).
fn deliver_later(state: &AppState, entry: &Arc<Entry>, prompt: String, submit: bool) {
    let Some(pty) = entry.running_pty() else { return };
    let (state, entry) = (state.clone(), entry.clone());
    let on_its_way = Arc::new(());
    entry.rt.lock().first_prompt = Some(Arc::downgrade(&on_its_way));
    tokio::spawn(async move {
        let _on_its_way = on_its_way;
        let _ = tokio::time::timeout(Duration::from_secs(60), entry.started.notified()).await;
        // Give the input box a moment to mount.
        tokio::time::sleep(Duration::from_millis(800)).await;
        let deadline = tokio::time::Instant::now() + DELIVER_MAX;
        loop {
            if !entry.pty.lock().as_ref().is_some_and(|p| Arc::ptr_eq(p, &pty)) {
                return;
            }
            if state.terminals.prompt_refusal(&entry).is_none() {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                tracing::warn!(terminal = %entry.id, "the initial prompt was not delivered: the session kept showing a dialog");
                return;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        if let Err(e) = state.terminals.send_text(&entry.id, &prompt, submit).await {
            tracing::warn!("cannot deliver the initial prompt: {e}");
        }
    });
}

/// Startup of a CLI that reports nothing until its first turn: over at the first quiet
/// spell after some output, or after `STARTUP_MAX_MS`.
fn startup_over(entry: &Entry, started_at: i64, now: i64) -> bool {
    let last = entry.screen.last_output_at.load(Ordering::Relaxed);
    (last >= started_at && now - last >= 2500) || now - started_at >= super::activity::STARTUP_MAX_MS
}

/// Follow a Codex session while its process runs: find its rollout (new sessions and
/// forks), then apply the events appended to it.
async fn codex_loop(state: AppState, entry: Arc<Entry>, pty: Arc<pty::Pty>, mut w: CodexWatch) {
    let mut lines = LineBuffer::default();
    let mut tick: u32 = 0;
    let started_at = util::now_ms();
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let alive = entry.pty.lock().as_ref().is_some_and(|p| Arc::ptr_eq(p, &pty));
        if w.path.is_none() && alive && tick % 2 == 0 {
            if let Some((id, path)) = state.terminals.codex_discover(&entry, &mut w).await {
                tracing::debug!(terminal = %entry.id, "codex session {id}");
                state.terminals.set_discovered(&entry, id, Some(path.display().to_string()));
                entry.rec.lock().options_read = Some(options::ReadTo { path: path.display().to_string(), offset: 0 });
                // Everything a new session's file holds is ours.
                w.offset = Some(0);
                w.path = Some(path);
            }
        }
        if let Some(path) = w.path.clone() {
            let raw = read_new_lines(&path, &mut w.offset, &mut lines).await;
            let oldest = w.fork.then_some(w.launched_at - 2000);
            let events: Vec<codex::Event> = raw
                .iter()
                .filter(|l| oldest.is_none_or(|min| codex::line_time(l).is_none_or(|t| t >= min)))
                .flat_map(|l| codex::parse_line(l))
                .collect();
            let usage = codex_usage_of(&events);
            state.terminals.apply_codex(&state, &entry, events);
            if usage.is_some() {
                let (windows, limit) = usage.unwrap_or_default();
                state.terminals.note_codex_usage(&state, &entry, windows, limit).await;
            }
        }
        // Approval prompts, questions and the trust prompt never reach the rollout.
        if alive {
            state.terminals.check_screen_dialog(&entry, None);
        }
        if alive && tick >= 2 {
            let starting = entry.rec.lock().info.agent.as_ref().is_some_and(|a| a.state == AgentState::Starting);
            if starting && startup_over(&entry, started_at, util::now_ms()) && state.terminals.set_activity_state(&entry, AgentState::Idle) {
                entry.started.notify_one();
            }
        }
        if !alive {
            return;
        }
        tick = tick.wrapping_add(1);
    }
}

/// Kimi and custom CLIs: working while output flows, idle after a quiet spell
/// (`activity`), and a new Kimi session's id.
async fn activity_loop(state: AppState, entry: Arc<Entry>, pty: Arc<pty::Pty>, mut kimi_watch: Option<KimiWatch>, launched_at: i64) {
    let mut rx = entry.screen.out_tx.subscribe();
    let mut exit = entry.exit_tx.subscribe();
    let mut act = Activity::new(launched_at);
    // Whatever it printed before we subscribed still counts for the end of startup.
    let before = entry.screen.last_output_at.load(Ordering::Relaxed);
    if before >= launched_at {
        act.saw_output(before);
    }
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut n: u32 = 0;
    loop {
        tokio::select! {
            r = rx.recv() => {
                let bytes = match r {
                    Ok(chunk) => chunk.len(),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => 4096,
                    Err(_) => return,
                };
                act.output(
                    util::now_ms(),
                    bytes,
                    entry.last_typed_at.load(Ordering::Relaxed),
                    entry.last_resized_at.load(Ordering::Relaxed),
                );
            }
            _ = tick.tick() => {
                if !entry.pty.lock().as_ref().is_some_and(|p| Arc::ptr_eq(p, &pty)) {
                    return;
                }
                let before = act.state();
                if let Some(s) = act.tick(util::now_ms()) {
                    if before == AgentState::Working && s == AgentState::Idle {
                        // Output flowed and stopped: the nearest thing to a finished turn.
                        entry.rt.lock().turn_done = true;
                    }
                    state.terminals.set_activity_state(&entry, s);
                    if before == AgentState::Starting {
                        entry.started.notify_one();
                    }
                }
                state.terminals.check_screen_options(&entry);
                // Approval panels, questions and trust prompts look like a quiet spell.
                state.terminals.check_screen_dialog(&entry, Some(act.state()));
                n = n.wrapping_add(1);
                if n % 4 == 0 {
                    if let Some(w) = &mut kimi_watch {
                        if let Some(id) = state.terminals.kimi_discover(&entry, w).await {
                            tracing::debug!(terminal = %entry.id, "kimi session {id}");
                            state.terminals.set_discovered(&entry, id, None);
                            kimi_watch = None;
                        }
                    }
                }
            }
            r = exit.changed() => {
                if r.is_err() || exit.borrow().is_some() {
                    return;
                }
            }
        }
    }
}

/// The account usage a batch of rollout events carries: the latest windows, and the text of
/// a turn refused for usage.
fn codex_usage_of(events: &[codex::Event]) -> Option<(Vec<usage::Reported>, Option<String>)> {
    let windows = events.iter().rev().find_map(|e| match e {
        codex::Event::RateLimits(w) => Some(w.clone()),
        _ => None,
    });
    let limit = events.iter().find_map(|e| match e {
        codex::Event::UsageLimit(m) => Some(m.clone()),
        _ => None,
    });
    (windows.is_some() || limit.is_some()).then(|| (windows.unwrap_or_default(), limit))
}

/// The folders of every enabled Claude Code account (the default one first), without repeats.
fn claude_dirs(cfg: &AgentsConfig) -> Vec<PathBuf> {
    let mut out = vec![transcript::claude_dir(None)];
    for p in providers::list(cfg).0 {
        if p.kind == ProviderKind::Claude && p.enabled {
            let d = transcript::claude_dir(p.home());
            if !out.contains(&d) {
                out.push(d);
            }
        }
    }
    out
}

/// Remote Control sessions also advertise their bridge in `~/.claude/sessions/<pid>.json`.
async fn check_bridge(state: &AppState, entry: &Entry, pid: u32) {
    let wants = entry.rec.lock().info.agent.as_ref().is_some_and(|a| a.remote_control && a.remote_url.is_none());
    if !wants || pid == 0 {
        return;
    }
    let provider_id = entry.rec.lock().info.agent.as_ref().and_then(|a| a.provider_id.clone());
    let dir = providers::find(&state.config.read().agents, Some(provider_id.as_deref().unwrap_or("claude"))).map_or_else(|| transcript::claude_dir(None), |p| transcript::claude_dir(p.home()));
    let file = dir.join("sessions").join(format!("{pid}.json"));
    let Ok(bytes) = tokio::fs::read(&file).await else { return };
    if let Some(url) = transcript::parse_live_session(&bytes).and_then(|s| s.remote_url) {
        state.terminals.set_remote_url(entry, url);
    }
}

/// Collect the claude.ai links of the Remote Control server running in `entry` now.
pub(crate) fn watch_remote_control(state: &AppState, entry: &Arc<Entry>) {
    if let Some(p) = entry.running_pty() {
        tokio::spawn(watch_remote_urls(state.clone(), entry.clone(), p));
    }
}

/// Collect claude.ai links a `claude remote-control` server prints, until that process
/// (`pty`) is gone.
async fn watch_remote_urls(state: AppState, entry: Arc<Entry>, pty: Arc<pty::Pty>) {
    let mut rx = entry.screen.out_tx.subscribe();
    // Whatever it printed before we subscribed is in the mirror (a restarted server's
    // screen also holds the previous run's link above the "restarted" line).
    let initial = {
        let mut m = entry.screen.mirror();
        let text = pty::screen_text(&mut m, 500);
        match text.rfind("── restarted ──") {
            Some(i) => text[i..].to_string(),
            None => text,
        }
    };
    state.terminals.add_remote_urls(&entry, claude_urls(&initial));
    let mut exit = entry.exit_tx.subscribe();
    let mut tail = String::new();
    loop {
        tokio::select! {
            r = rx.recv() => match r {
                Ok(chunk) => {
                    // Raw text keeps OSC 8 link targets that the visible text may shorten.
                    tail.push_str(&String::from_utf8_lossy(&chunk));
                    let found = claude_urls(&tail);
                    state.terminals.add_remote_urls(&entry, found);
                    if tail.len() > 2048 {
                        let cut = tail.len() - 1024;
                        let cut = (cut..tail.len()).find(|i| tail.is_char_boundary(*i)).unwrap_or(tail.len());
                        tail.drain(..cut);
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let text = pty::screen_text(&mut entry.screen.mirror(), 500);
                    state.terminals.add_remote_urls(&entry, claude_urls(&text));
                }
                Err(_) => return,
            },
            r = exit.changed() => {
                let replaced = !entry.pty.lock().as_ref().is_some_and(|p| Arc::ptr_eq(p, &pty));
                if r.is_err() || exit.borrow().is_some() || replaced {
                    return;
                }
            }
        }
    }
}

/// On start: shells that were running get a fresh shell below their last screen; agent
/// sessions that were running resume (three at a time) when `[agents].restore_on_start`.
pub async fn restore(state: AppState) {
    let restore_agents = state.config.read().agents.restore_on_start;
    let candidates: Vec<Arc<Entry>> = state
        .terminals
        .all()
        .into_iter()
        .filter(|e| {
            let r = e.rec.lock();
            r.info.open && r.was_running
        })
        .collect();
    for e in candidates.iter().filter(|e| e.kind() == TerminalKind::Shell) {
        let (state, e) = (state.clone(), e.clone());
        tokio::spawn(async move {
            let _l = e.lifecycle.lock().await;
            let spec = state.terminals.shell_launch(&state, &e);
            if let Err(err) = state.terminals.launch(&state, &e, spec, false).await {
                tracing::warn!("cannot restart shell {}: {}", e.id, err.message);
            }
        });
    }
    if !restore_agents {
        return;
    }
    let sem = Arc::new(tokio::sync::Semaphore::new(3));
    for e in candidates.into_iter().filter(|e| e.kind() == TerminalKind::Agent) {
        let Ok(permit) = sem.clone().acquire_owned().await else { return };
        let state = state.clone();
        tokio::spawn(async move {
            {
                let _l = e.lifecycle.lock().await;
                if e.running_pty().is_none() {
                    if let Err(err) = state.terminals.relaunch_agent(&state, &e).await {
                        tracing::warn!("cannot resume agent {}: {}", e.id, err.message);
                    }
                }
            }
            // Hold the slot until the session is up, so startups do not pile up. A session given a
            // prompt to deliver (an avatar's brief, `deliver_later`) waits for `started` itself, and
            // `notify_one` wakes one waiter: the slot is held until that prompt went in instead, so
            // the delivery is not left to wait for its own time-out.
            let delivering = || e.rt.lock().first_prompt.as_ref().is_some_and(|p| p.strong_count() > 0);
            if delivering() {
                let until = tokio::time::Instant::now() + Duration::from_secs(20);
                while delivering() && tokio::time::Instant::now() < until {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            } else {
                let _ = tokio::time::timeout(Duration::from_secs(20), e.started.notified()).await;
            }
            drop(permit);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch() -> AgentLaunch {
        AgentLaunch {
            provider: None,
            name: Some("fix ci".into()),
            model: Some("haiku".into()),
            effort: Some("high".into()),
            permission_mode: Some("plan".into()),
            remote_control: true,
            restricted: false,
            ultracode: false,
            ultracode_off: false,
            can_bypass: false,
            avatar: false,
            add_dirs: vec!["/tmp/x".into()],
        }
    }

    #[test]
    fn accounts_share_the_default_memory_unless_told_otherwise() {
        let c = cfg("[agents.providers.work]\nkind = \"claude\"\n[agents.providers.solo]\nkind = \"claude\"\nown_memory = true\n");
        let (work, solo) = (providers::find(&c, Some("work")).unwrap(), providers::find(&c, Some("solo")).unwrap());
        let acct = tempfile::tempdir().unwrap();
        let proj = tempfile::tempdir().unwrap();
        let default = transcript::claude_dir(None);
        let want = default.join("projects").join(transcript::slug(proj.path())).join("memory");
        assert_eq!(shared_memory_dir(&work, acct.path(), proj.path(), &[]), Some(want));
        // The default account, `own_memory`, an environment override, an `autoMemoryDirectory`
        // of the user's: left alone.
        assert_eq!(shared_memory_dir(&work, &default, proj.path(), &[]), None);
        assert_eq!(shared_memory_dir(&solo, acct.path(), proj.path(), &[]), None);
        let env = vec![("CLAUDE_COWORK_MEMORY_PATH_OVERRIDE".to_string(), Some("/m".to_string()))];
        assert_eq!(shared_memory_dir(&work, acct.path(), proj.path(), &env), None);
        std::fs::write(acct.path().join("settings.json"), r#"{"autoMemoryDirectory":"~/mem"}"#).unwrap();
        assert_eq!(shared_memory_dir(&work, acct.path(), proj.path(), &[]), None);
    }

    #[test]
    fn transcript_usage_is_priced_once_at_the_services_rates() {
        use chrono::TimeZone;
        let t = Terminals::default();
        let mut a = crate::terminals::test_agent();
        let mut rt = AgentRt::default();
        let peak = chrono::Utc.with_ymd_and_hms(2026, 11, 18, 8, 0, 0).unwrap().timestamp_millis();
        let weekend = chrono::Utc.with_ymd_and_hms(2026, 11, 21, 8, 0, 0).unwrap().timestamp_millis();
        let miss = TokenUsage { input: 1_000_000, cache_read: 0, cache_creation: 0, output: 0 };
        assert!(t.apply_usage(&mut a, &mut rt, Some("deepseek"), Some("deepseek-flash"), "m1".into(), "deepseek-flash".into(), Some(peak), miss));
        assert_eq!(a.usage.unwrap().input, 1_000_000);
        assert!((a.cost_usd.unwrap() - 0.30).abs() < 1e-9, "{:?}", a.cost_usd);
        // The same message in a split record is not billed twice.
        assert!(!t.apply_usage(&mut a, &mut rt, Some("deepseek"), Some("deepseek-flash"), "m1".into(), "deepseek-flash".into(), Some(peak), miss));
        // A status line priced for Anthropic's models does not replace the service's price.
        hooks::apply_status(&mut a, &json!({"cost": {"total_cost_usd": 9.0}}));
        assert!((a.cost_usd.unwrap() - 0.30).abs() < 1e-9, "{:?}", a.cost_usd);
        // A weekend token is half price.
        assert!(t.apply_usage(&mut a, &mut rt, Some("deepseek"), Some("deepseek-flash"), "m2".into(), "deepseek-flash".into(), Some(weekend), miss));
        assert!((a.cost_usd.unwrap() - 0.45).abs() < 1e-9, "{:?}", a.cost_usd);
        // An unpriced service keeps the tokens and the CLI's own cost.
        let mut b = crate::terminals::test_agent();
        let mut rt2 = AgentRt::default();
        assert!(t.apply_usage(&mut b, &mut rt2, None, None, "m3".into(), "m".into(), None, miss));
        assert_eq!(b.usage.unwrap().input, 1_000_000);
        assert!(b.cost_usd.is_none() && b.usage_cost_usd.is_none());
    }

    #[test]
    fn accounts_can_share_a_folder_of_their_choosing() {
        let shared = tempfile::tempdir().unwrap();
        // TOML literal strings: a Windows path has backslashes.
        let dir = shared.path().to_string_lossy();
        let c = cfg(&format!(
            "[agents.providers.a]\nkind = \"claude\"\nmemory_dir = '{dir}'\n[agents.providers.b]\nkind = \"claude\"\nown_memory = true\nmemory_dir = '{dir}'\n"
        ));
        let (a, b) = (providers::find(&c, Some("a")).unwrap(), providers::find(&c, Some("b")).unwrap());
        let (acct, proj) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let want = shared.path().join("projects").join(transcript::slug(proj.path())).join("memory");
        assert_eq!(shared_memory_dir(&a, acct.path(), proj.path(), &[]), Some(want.clone()));
        assert_eq!(shared_memory_dir(&b, acct.path(), proj.path(), &[]), Some(want), "a folder named is not own_memory");
        // The default account joins too, and the account whose folder it is has nothing to point at.
        assert!(shared_memory_dir(&a, &transcript::claude_dir(None), proj.path(), &[]).is_some());
        assert_eq!(shared_memory_dir(&a, shared.path(), proj.path(), &[]), None);
    }

    #[test]
    fn claude_accounts_each_have_a_folder_to_scan() {
        let g: crate::config::GlobalConfig = toml::from_str(
            r#"
            [agents.providers.claude-work]
            kind = "claude"
            env = { CLAUDE_CONFIG_DIR = "/acct/work" }
            [agents.providers.claude-twin]
            kind = "claude"
            env = { CLAUDE_CONFIG_DIR = "/acct/work" }
            [agents.providers.claude-off]
            kind = "claude"
            enabled = false
            env = { CLAUDE_CONFIG_DIR = "/acct/off" }
            [agents.providers.codex-work]
            kind = "codex"
            env = { CODEX_HOME = "/acct/codex" }
            "#,
        )
        .unwrap();
        let dirs = claude_dirs(&g.agents);
        assert_eq!(dirs[0], transcript::claude_dir(None));
        assert_eq!(&dirs[1..], [PathBuf::from("/acct/work")], "disabled accounts, other kinds and repeats are left out");
    }

    #[test]
    fn argv_for_new_resume_and_fork() {
        let (s, m) = (Path::new("/d/s.json"), Path::new("/d/m.json"));
        let a = build_argv("claude", &SessionArg::New("u1".into()), s, m, &launch(), Some("-starts with a dash"));
        assert_eq!(
            a,
            [
                "claude", "--session-id", "u1", "--settings", "/d/s.json", "--mcp-config", "/d/m.json", "--name", "fix ci", "--model", "haiku",
                "--effort", "high", "--permission-mode", "plan", "--add-dir", "/tmp/x", "--remote-control", "--", "-starts with a dash"
            ]
        );
        let a = build_argv("claude", &SessionArg::Resume("u2".into()), s, m, &AgentLaunch::default(), Some("  "));
        assert_eq!(a, ["claude", "--resume", "u2", "--settings", "/d/s.json", "--mcp-config", "/d/m.json"]);
        let a = build_argv("claude", &SessionArg::Fork { from: "u2".into(), new_id: "u3".into() }, s, m, &AgentLaunch::default(), None);
        assert_eq!(&a[1..6], ["--resume", "u2", "--fork-session", "--session-id", "u3"]);
    }

    #[test]
    fn restricted_is_a_flag_of_claude_code_only_and_never_with_bypass() {
        let (s, m) = (Path::new("/d/s.json"), Path::new("/d/m.json"));
        let l = AgentLaunch { restricted: true, ..Default::default() };
        let a = build_argv("claude", &SessionArg::Resume("u2".into()), s, m, &l, Some("hi"));
        assert_eq!(a, ["claude", "--resume", "u2", "--settings", "/d/s.json", "--mcp-config", "/d/m.json", "--restricted", "--", "hi"]);
        assert!(!build_argv("claude", &SessionArg::New("u".into()), s, m, &AgentLaunch::default(), None).contains(&"--restricted".to_string()));

        let dir = tempfile::tempdir().unwrap();
        let p = project(dir.path(), "");
        let c = cfg("[agents.providers.codex]\nmodel = \"gpt-5.5\"\n");
        let prov = |id: &str| providers::find(&c, Some(id)).unwrap();
        let ask = AgentRequest { restricted: Some(true), ..Default::default() };
        assert!(resolve_launch(&prov("claude"), &c, &p, &ask).unwrap().restricted);
        // Never a default, and `false` is the same as not asking.
        assert!(!resolve_launch(&prov("claude"), &c, &p, &AgentRequest::default()).unwrap().restricted);
        assert!(!resolve_launch(&prov("claude"), &c, &p, &AgentRequest { restricted: Some(false), ..Default::default() }).unwrap().restricted);
        // It is Claude Code's flag: another CLI says so instead of starting open.
        let e = resolve_launch(&prov("codex"), &c, &p, &ask).unwrap_err();
        assert!(e.to_string().contains("no restricted mode"), "{e}");
        // Claude Code refuses bypass in it; so do we, before it starts.
        let both = AgentRequest { restricted: Some(true), permission_mode: Some("bypassPermissions".into()), ..Default::default() };
        assert!(resolve_launch(&prov("claude"), &c, &p, &both).unwrap_err().to_string().contains("refuses bypassPermissions"));
        let plan = AgentRequest { restricted: Some(true), permission_mode: Some("plan".into()), ..Default::default() };
        assert!(resolve_launch(&prov("claude"), &c, &p, &plan).is_ok());
    }

    #[test]
    fn ultracode_is_a_setting_of_claude_code_that_leaves_the_effort_alone() {
        let (s, m) = (Path::new("/d/s.json"), Path::new("/d/m.json"));
        // Not a flag: the effort the user chose stays what `--effort` says, and the settings file carries the switch.
        let l = AgentLaunch { ultracode: true, effort: Some("max".into()), ..Default::default() };
        let a = build_argv("claude", &SessionArg::New("u".into()), s, m, &l, None);
        assert!(a.windows(2).any(|w| w == ["--effort", "max"]) && !a.iter().any(|x| x.contains("ultracode")), "{a:?}");
        let mut on = session_settings("u", "t", None, false, None);
        launch_settings(&mut on, &l, false);
        assert_eq!(on["ultracode"], true);
        let mut off = session_settings("u", "t", None, false, None);
        launch_settings(&mut off, &AgentLaunch::default(), false);
        assert!(off.get("ultracode").is_none(), "off is the absence of the key, so the user's own setting applies");
        let mut said = json!({});
        launch_settings(&mut said, &AgentLaunch { ultracode_off: true, ..Default::default() }, false);
        assert_eq!(said["ultracode"], false, "switched off in the session: the user's own setting does not bring it back");
        // A session started without asking and now in another mode can go back, and only such a one.
        let free = |l: &AgentLaunch| build_argv("claude", &SessionArg::New("i".into()), Path::new("s"), Path::new("m"), l, None).contains(&"--allow-dangerously-skip-permissions".to_string());
        let left = AgentLaunch { can_bypass: true, permission_mode: Some("plan".into()), ..Default::default() };
        assert!(free(&left) && !free(&AgentLaunch { restricted: true, ..left.clone() }) && !free(&AgentLaunch { can_bypass: false, ..left }));

        let dir = tempfile::tempdir().unwrap();
        let p = project(dir.path(), "");
        let c = cfg("[agents.providers.codex]\nmodel = \"gpt-5.5\"\n");
        let prov = |id: &str| providers::find(&c, Some(id)).unwrap();
        let ask = AgentRequest { ultracode: Some(true), ..Default::default() };
        assert!(resolve_launch(&prov("claude"), &c, &p, &ask).unwrap().ultracode);
        // Never a default, and `false` is the same as not asking.
        assert!(!resolve_launch(&prov("claude"), &c, &p, &AgentRequest::default()).unwrap().ultracode);
        let off = resolve_launch(&prov("claude"), &c, &p, &AgentRequest { ultracode: Some(false), ..Default::default() }).unwrap();
        assert!(!off.ultracode && off.ultracode_off, "said: a session moved here had it switched off");
        // It combines with any effort and permission mode, and another CLI says it has none.
        let all = AgentRequest { ultracode: Some(true), effort: Some("low".into()), permission_mode: Some("plan".into()), ..Default::default() };
        let l = resolve_launch(&prov("claude"), &c, &p, &all).unwrap();
        assert_eq!((l.ultracode, l.effort.as_deref(), l.permission_mode.as_deref()), (true, Some("low"), Some("plan")));
        assert!(resolve_launch(&prov("codex"), &c, &p, &ask).unwrap_err().to_string().contains("no ultracode mode"));
        // A launch from before the option has none.
        let old: AgentLaunch = serde_json::from_str(r#"{"effort":"high","restricted":false,"addDirs":[]}"#).unwrap();
        assert!(!old.ultracode);
    }

    #[test]
    fn the_avatar_option_is_kept_for_every_kind_and_refuses_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let p = project(dir.path(), "");
        let c = cfg("[agents.providers.codex]\nmodel = \"gpt-5.5\"\n[agents.providers.mycli]\ncommand = \"mycli\"\n");
        let prov = |id: &str| providers::find(&c, Some(id)).unwrap();
        let ask = AgentRequest { avatar: Some(true), ..Default::default() };
        // Every CLI can have an avatar: no kind refuses the option, and nothing else of the launch changes with it.
        for id in ["claude", "codex", "kimi", "gemini", "aider", "mycli"] {
            let with = resolve_launch(&prov(id), &c, &p, &ask).unwrap();
            let without = resolve_launch(&prov(id), &c, &p, &AgentRequest::default()).unwrap();
            assert!(with.avatar && !without.avatar, "{id}");
            assert_eq!(AgentLaunch { avatar: false, ..with }, without, "{id}");
        }
        // Never a default, and `false` is the same as not asking.
        assert!(!resolve_launch(&prov("claude"), &c, &p, &AgentRequest { avatar: Some(false), ..Default::default() }).unwrap().avatar);
        // It combines with the other options of a session, and is neither a flag nor the session's name.
        let all = AgentRequest { avatar: Some(true), ultracode: Some(true), restricted: Some(true), permission_mode: Some("plan".into()), prompt: Some("fix the build".into()), ..Default::default() };
        let l = resolve_launch(&prov("claude"), &c, &p, &all).unwrap();
        assert!(l.avatar && l.ultracode && l.restricted && l.name.is_none());
        let (s, m) = (Path::new("/d/s.json"), Path::new("/d/m.json"));
        let argv = build_argv("claude", &SessionArg::New("u".into()), s, m, &l, None);
        assert!(!argv.iter().any(|a| a.to_lowercase().contains("avatar")), "{argv:?}");
        // It is kept with the launch (a restart and a restore read it), and a launch from before the option has none.
        let saved = serde_json::to_value(&l).unwrap();
        assert_eq!(saved["avatar"], true);
        assert_eq!(serde_json::from_value::<AgentLaunch>(saved).unwrap(), l);
        let old: AgentLaunch = serde_json::from_str(r#"{"effort":"high","restricted":false,"ultracode":true,"addDirs":[]}"#).unwrap();
        assert!(!old.avatar && old.ultracode);
        // The option is part of a request's body; the terminal a session moves from is not.
        let body: AgentRequest = serde_json::from_value(json!({ "projectId": "p", "avatar": true, "movedFrom": "abc123abc123", "moved_from": "abc123abc123" })).unwrap();
        assert_eq!((body.avatar, body.moved_from), (Some(true), None));
        assert_eq!(serde_json::from_value::<AgentRequest>(json!({ "projectId": "p" })).unwrap().avatar, None);
    }

    #[test]
    fn the_avatar_tools_are_allowed_unasked_only_for_a_session_that_drives_an_avatar() {
        let mut with = session_settings("u", "t", None, false, None);
        launch_settings(&mut with, &AgentLaunch::default(), true);
        assert_eq!(
            with["permissions"],
            json!({ "allow": ["mcp__workbench__avatar_status", "mcp__workbench__avatar_design", "mcp__workbench__avatar_say", "mcp__workbench__avatar_ask", "mcp__workbench__avatar_act"] })
        );
        // One rule per avatar tool and nothing wider: no other Workbench tool, no pattern, nothing denied or to ask about.
        let allow: Vec<&str> = with["permissions"]["allow"].as_array().unwrap().iter().map(|rule| rule.as_str().unwrap()).collect();
        assert_eq!(allow, crate::avatar::PREALLOWED);
        assert!(allow.iter().all(|rule| rule.starts_with("mcp__workbench__avatar_") && !rule.contains(['*', '(', ' '])), "{allow:?}");
        // The rest of the settings is what every session gets.
        let plain = session_settings("u", "t", None, false, None);
        with.as_object_mut().unwrap().remove("permissions");
        assert_eq!(with, plain);

        // A session that drives no avatar gets no such entry, whatever it was started with: after
        // a session was created its avatar's record decides, not the option (the user may have
        // turned the avatar off).
        for l in [AgentLaunch::default(), AgentLaunch { avatar: true, ..Default::default() }, AgentLaunch { ultracode: true, ..Default::default() }] {
            let mut without = session_settings("u", "t", None, false, None);
            launch_settings(&mut without, &l, false);
            assert!(without.get("permissions").is_none(), "{l:?}");
            assert!(!without.to_string().contains("avatar"), "{without}");
        }
        // With ultracode both are there.
        let mut both = session_settings("u", "t", None, false, None);
        launch_settings(&mut both, &AgentLaunch { ultracode: true, avatar: true, ..Default::default() }, true);
        assert_eq!((&both["ultracode"], both["permissions"]["allow"].as_array().map(Vec::len)), (&json!(true), Some(5)));
    }

    #[test]
    fn a_session_is_briefed_by_what_its_avatar_is_now() {
        use crate::avatar::Carried;
        // A fresh start: the option decides.
        assert_eq!(brief_at_start(true, None), Some(BriefVariant::First));
        assert_eq!(brief_at_start(false, None), None);
        // A session that moves here follows the avatar of the terminal it comes from, whatever it
        // was started with: it keeps a look it drew, draws one when it has none, and is told
        // nothing when the user turned the avatar off.
        for asked in [false, true] {
            assert_eq!(brief_at_start(asked, Some(Carried { on: true, designed: true })), Some(BriefVariant::Moved), "{asked}");
            assert_eq!(brief_at_start(asked, Some(Carried { on: true, designed: false })), Some(BriefVariant::First), "{asked}");
            assert_eq!(brief_at_start(asked, Some(Carried { on: false, designed: true })), None, "{asked}");
            assert_eq!(brief_at_start(asked, Some(Carried { on: false, designed: false })), None, "{asked}");
        }
    }

    #[test]
    fn a_first_prompt_travels_in_the_command_line_where_the_launch_puts_it_there() {
        use ProviderKind::*;
        assert!(prompt_in_argv(Claude, false, false, "p") && prompt_in_argv(Claude, true, false, "p") && prompt_in_argv(Codex, false, false, "p"));
        // Codex in a dev container is started like a plain CLI, and every other CLI has its prompt pasted.
        assert!(!prompt_in_argv(Codex, true, false, "p"));
        for kind in [Kimi, Gemini, Aider, Custom] {
            assert!(!prompt_in_argv(kind, false, false, "p") && !prompt_in_argv(kind, true, false, "p"), "{kind:?}");
        }
        // As `split_prompt` decides: a huge prompt is pasted, and so is one a batch file's cmd.exe
        // would read again (Windows). A line break is such a thing: a brief never stands below a
        // prompt there. A dev container's command is no batch file.
        let huge = "x".repeat(MAX_ARGV_PROMPT + 1);
        assert!(!prompt_in_argv(Claude, false, false, &huge) && prompt_in_argv(Claude, false, false, &huge[1..]));
        assert!(prompt_in_argv(Claude, false, true, "fix the build") && !prompt_in_argv(Claude, false, true, "fix\n\nthe build") && !prompt_in_argv(Claude, false, true, "50% done"));
        assert!(prompt_in_argv(Claude, true, true, "fix\n\nthe build"));
        for prompt in ["p", "fix\n\nthe build", "a | b", huge.as_str()] {
            for batch in [false, true] {
                assert_eq!(prompt_in_argv(Codex, false, batch, prompt), split_prompt(Some(prompt.to_string()), true, batch).0.is_some(), "{batch} {:?}", &prompt[..prompt.len().min(20)]);
            }
        }
    }

    #[test]
    fn the_brief_joins_a_prompt_by_how_the_prompt_travels() {
        let brief = |whole: bool| if whole { "<workbench-avatar>[Workbench avatar] B. Start now.</workbench-avatar>".to_string() } else { "[Workbench avatar] B.".to_string() };
        // In the command line: below a blank line.
        assert_eq!(with_brief(Some("fix the build".into()), brief, |_| true), "fix the build\n\n[Workbench avatar] B.");
        // Pasted: one space behind it, so that no line break submits the first part by itself.
        assert_eq!(with_brief(Some("fix the build".into()), brief, |_| false), "fix the build [Workbench avatar] B.");
        // Without a prompt of the user's the brief is the whole prompt, in the form that says so, however it travels.
        for in_argv in [true, false] {
            assert_eq!(with_brief(None, brief, |_| in_argv), "<workbench-avatar>[Workbench avatar] B. Start now.</workbench-avatar>");
        }
        // How it travels is asked of the text that would travel.
        let asked = std::cell::RefCell::new(vec![]);
        with_brief(Some("p".into()), brief, |text| {
            asked.borrow_mut().push(text.to_string());
            true
        });
        assert_eq!(*asked.borrow(), ["p\n\n[Workbench avatar] B."]);

        // The real briefs. Claude Code anywhere and Codex on the host drive the avatar with
        // Workbench's tools and take the prompt in the command line.
        let joined = |kind: ProviderKind, in_container: bool, batch: bool, prompt: Option<&str>| {
            with_brief(prompt.map(str::to_string), |whole| avatar_brief(BriefVariant::First, kind, in_container, whole), |text| prompt_in_argv(kind, in_container, batch, text))
        };
        let tools = avatar_brief(BriefVariant::First, ProviderKind::Claude, false, false);
        assert!(tools.starts_with("[Workbench avatar] This session has a live avatar") && tools.contains("avatar_status") && !tools.contains('\n'));
        for (kind, in_container) in [(ProviderKind::Claude, false), (ProviderKind::Claude, true), (ProviderKind::Codex, false)] {
            assert_eq!(joined(kind, in_container, false, Some("fix it")), format!("fix it\n\n{tools}"), "{kind:?} {in_container}");
        }
        // A batch file (Windows) never gets a line break in its arguments: one space there too.
        assert_eq!(joined(ProviderKind::Claude, false, true, Some("fix it")), format!("fix it {tools}"));
        // Codex in a dev container and every CLI without Workbench's tools: pasted, on one line,
        // with the command that drives the avatar there.
        let inside = joined(ProviderKind::Codex, true, false, Some("fix it"));
        assert!(inside.starts_with("fix it [Workbench avatar] ") && inside.contains("curl") && !inside.contains('\n') && !inside.contains("avatar_status"), "{inside}");
        for kind in [ProviderKind::Kimi, ProviderKind::Gemini, ProviderKind::Aider, ProviderKind::Custom] {
            let pasted = joined(kind, false, false, Some("fix it"));
            assert!(pasted.starts_with("fix it [Workbench avatar] ") && pasted.contains(" avatar guide`") && !pasted.contains('\n') && !pasted.contains("avatar_status"), "{kind:?}: {pasted}");
        }
        // The brief is there once, and when it is the whole prompt it comes wrapped and says what to do now.
        for kind in [ProviderKind::Claude, ProviderKind::Codex, ProviderKind::Custom] {
            assert_eq!(joined(kind, false, false, Some("fix it")).matches(crate::avatar::BRIEF_MARK).count(), 1, "{kind:?}");
            let whole = joined(kind, false, false, None);
            assert!(whole.starts_with("<workbench-avatar>[Workbench avatar] ") && whole.ends_with("</workbench-avatar>") && whole.contains("Start now:"), "{kind:?}: {whole}");
            assert_eq!(whole.matches(crate::avatar::BRIEF_MARK).count(), 1);
        }
        // A restart with a new conversation is told that it still has its avatar, not to draw one.
        let again = avatar_brief(BriefVariant::Again, ProviderKind::Custom, false, true);
        assert!(again.starts_with("<workbench-avatar>[Workbench avatar] This session still has its live avatar") && again.contains("Do not design a new look"), "{again}");
    }

    #[test]
    fn a_restart_tells_a_new_conversation_of_the_avatar_and_no_other() {
        use crate::avatar::Carried;
        // What a restart tells a conversation that starts anew follows the avatar as it is now:
        // on with a look of its own, it still has it; on without one, it is told as at a first
        // start and draws one; off or none, nothing.
        assert_eq!(brief_at_restart(Some(Carried { on: true, designed: true })), Some(BriefVariant::Again));
        assert_eq!(brief_at_restart(Some(Carried { on: true, designed: false })), Some(BriefVariant::First));
        assert_eq!(brief_at_restart(Some(Carried { on: false, designed: true })), None);
        assert_eq!(brief_at_restart(Some(Carried { on: false, designed: false })), None);
        assert_eq!(brief_at_restart(None), None);

        let whole = |variant: BriefVariant, kind: ProviderKind, inside: bool| avatar_brief(variant, kind, inside, true);
        // The brief is the whole prompt, in the words for the session's CLI and its place.
        for variant in [BriefVariant::Again, BriefVariant::First] {
            assert_eq!(told_again(None, Some(variant), ProviderKind::Claude, false), Some(whole(variant, ProviderKind::Claude, false)));
            assert_eq!(told_again(None, Some(variant), ProviderKind::Custom, false), Some(whole(variant, ProviderKind::Custom, false)));
            assert_eq!(told_again(None, Some(variant), ProviderKind::Codex, true), Some(whole(variant, ProviderKind::Codex, true)));
        }
        let again = |kind: ProviderKind, inside: bool| whole(BriefVariant::Again, kind, inside);
        assert!(again(ProviderKind::Claude, false).contains("avatar_status") && again(ProviderKind::Custom, false).contains(" avatar guide`") && again(ProviderKind::Codex, true).contains("curl"));
        assert!(again(ProviderKind::Claude, false).contains("Do not design a new look") && whole(BriefVariant::First, ProviderKind::Claude, false).contains("design your own character"));
        // A conversation that is resumed has heard of it, and a session without an avatar hears nothing.
        assert_eq!(told_again(None, None, ProviderKind::Claude, false), None);
        // A start carries its own prompt, with its own brief: it stays as it is.
        assert_eq!(told_again(Some("fix it".into()), Some(BriefVariant::Again), ProviderKind::Claude, false).as_deref(), Some("fix it"));
        assert_eq!(told_again(Some("fix it".into()), None, ProviderKind::Claude, false).as_deref(), Some("fix it"));
    }

    #[test]
    fn a_first_prompt_that_is_a_command_of_the_cli_goes_alone_and_the_brief_waits() {
        use ProviderKind::*;
        for kind in [Claude, Codex, Kimi, Gemini, Aider, Custom] {
            // A command and its arguments, as the user wrote them; the avatar slice tells the session later.
            // A line for the CLI's shell too (Aider's and Gemini CLI's `!`, Claude Code's bash mode):
            // the brief would become part of the shell command.
            for prompt in ["/add src/main.py", "  /fix-issue 123", "\n/model", "!make test", "  !ls -la"] {
                assert_eq!(first_prompt(Some(prompt.into()), Some(BriefVariant::First), kind, false, false), (Some(prompt.to_string()), true), "{kind:?} {prompt:?}");
            }
            // Any other prompt carries the brief as before, and so does none.
            let joined = first_prompt(Some("fix src/main.rs /tmp".into()), Some(BriefVariant::First), kind, false, false);
            assert_eq!(joined, (Some(with_brief(Some("fix src/main.rs /tmp".into()), |w| avatar_brief(BriefVariant::First, kind, false, w), |t| prompt_in_argv(kind, false, false, t))), false), "{kind:?}");
            assert_eq!(first_prompt(None, Some(BriefVariant::First), kind, false, false), (Some(avatar_brief(BriefVariant::First, kind, false, true)), false), "{kind:?}");
            // Without an avatar nothing waits.
            assert_eq!(first_prompt(Some("/add src/main.py".into()), None, kind, false, false), (Some("/add src/main.py".to_string()), false));
            assert_eq!(first_prompt(None, None, kind, false, false), (None, false));
        }
        // A session that moves here with its avatar starts the same way.
        assert_eq!(first_prompt(Some("/compact".into()), Some(BriefVariant::Moved), Claude, false, false), (Some("/compact".to_string()), true));
    }

    #[test]
    fn titles_and_history_rows_show_the_users_own_prompt_never_the_brief() {
        let brief = avatar_brief(BriefVariant::First, ProviderKind::Claude, false, false);
        let whole = avatar_brief(BriefVariant::First, ProviderKind::Custom, false, true);
        // After the user's prompt, however it was joined.
        assert_eq!(own_prompt(&format!("fix the build\n\n{brief}")), Some("fix the build"));
        assert_eq!(own_prompt(&format!("fix the build {brief}")), Some("fix the build"));
        assert_eq!(own_prompt(&format!("fix the build\n\n{brief}")).map(title_from_prompt).as_deref(), Some("fix the build"));
        // The brief alone is nothing of the user's: wrapped as the whole prompt, or bare.
        assert_eq!(own_prompt(&whole), None);
        assert_eq!(own_prompt(&brief), None);
        assert_eq!(own_prompt(&avatar_brief(BriefVariant::Given, ProviderKind::Claude, false, true)), None);
        // A prompt without one is untouched.
        for prompt in ["fix the build", "see [1] and [Work in progress]", "a < b > c", "what does [this] do…", "tidy up …", "x[W…"] {
            assert_eq!(own_prompt(prompt), Some(prompt));
        }
        // As History reads a prompt: one line, cut short. Wherever the cut falls, no word of the
        // brief is left, and a cut inside the user's own words stays as it is.
        for (joined, max) in [(format!("fix the build\n\n{brief}"), 140), (format!("fix the build {brief}"), 140), (format!("fix the build {brief}"), 200)] {
            assert_eq!(own_prompt(&transcript::clean_line(&joined, max)), Some("fix the build"));
        }
        for max in 2..80 {
            let line = transcript::clean_line(&format!("fix the build\n\n{brief}"), max);
            let own = own_prompt(&line).unwrap_or_default();
            let words = own.trim_end_matches('…').trim_end();
            assert!("fix the build".starts_with(words) && !own.contains('['), "{max}: {line:?} gave {own:?}");
            if max <= 13 {
                assert_eq!(own, line, "a cut inside the user's own words");
            }
            if max >= 17 {
                assert_eq!(own, "fix the build", "{max}: {line:?}");
            }
        }
        assert_eq!(own_prompt(&transcript::clean_line(&whole, 140)), None);

        // The mark alone is no brief: a prompt that quotes it keeps every word, whether or not the
        // session has an avatar. Only where Workbench puts a brief is the prompt cut: at the start,
        // after white space or after the opening tag, followed by how a brief begins.
        for prompt in [
            "[Workbench avatar] briefs are too long, shorten them in brief.rs",
            "fix [Workbench avatar] wording",
            "fix the [Workbench avatar] mark: This session has a live avatar is too long",
            "see x[Workbench avatar] This session has a live avatar",
            "[Workbench avatar]",
        ] {
            assert_eq!(own_prompt(prompt), Some(prompt), "{prompt:?}");
            let cut = transcript::clean_line(prompt, 30);
            assert_eq!(own_prompt(&cut), Some(cut.as_str()), "{prompt:?}");
        }
        // Cut short where no brief begins, it stays as well.
        assert_eq!(own_prompt("the [Workbench avatar] This session is slow…"), Some("the [Workbench avatar] This session is slow…"));
        // Every brief there is begins as `BRIEF_OPENINGS` says, and is cut out wherever it stands
        // and wherever History cuts it short.
        for variant in [BriefVariant::First, BriefVariant::Given, BriefVariant::Moved, BriefVariant::Again] {
            for (kind, in_container) in [(ProviderKind::Claude, false), (ProviderKind::Custom, false), (ProviderKind::Codex, true)] {
                let after = avatar_brief(variant, kind, in_container, false);
                let alone = avatar_brief(variant, kind, in_container, true);
                assert_eq!((own_prompt(&after), own_prompt(&alone)), (None, None), "{variant:?} {kind:?} {in_container}");
                assert_eq!(own_prompt(&format!("fix the build {after}")), Some("fix the build"), "{variant:?} {kind:?}");
                assert_eq!(own_prompt(&format!("fix the build\n\n{after}")), Some("fix the build"), "{variant:?} {kind:?}");
                for max in 17..80 {
                    let line = transcript::clean_line(&format!("fix the build {after}"), max);
                    assert_eq!(own_prompt(&line), Some("fix the build"), "{variant:?} {max}: {line:?}");
                }
            }
        }
    }

    #[test]
    fn settings_carry_hooks_and_optional_status_line() {
        let s = session_settings("http://127.0.0.1:1/api/hooks/claude/abc", "wba_tok", Some("/bin/wb statusline"), true, Some(600));
        let stop = &s["hooks"]["Stop"][0]["hooks"][0];
        assert_eq!(stop["type"], "http");
        assert_eq!(stop["url"], "http://127.0.0.1:1/api/hooks/claude/abc");
        assert_eq!(stop["headers"]["Authorization"], "Bearer wba_tok");
        assert_eq!(s["hooks"]["PreToolUse"][0]["matcher"], "*");
        assert!(s["hooks"]["Stop"][0].get("matcher").is_none());
        // SessionStart cannot be an HTTP hook: it runs the helper command.
        let start = &s["hooks"]["SessionStart"][0]["hooks"][0];
        assert_eq!(start["type"], "command");
        assert_eq!(start["command"], "/bin/wb statusline");
        assert_eq!(s["statusLine"]["command"], "/bin/wb statusline");
        assert_eq!(s["hooks"].as_object().unwrap().len(), HOOK_EVENTS.len() + 1);
        // A hosted session is not moved into Claude Code's background service by a stray `←`.
        assert_eq!(s["disableAgentView"], true);
        let no_status = session_settings("u", "t", Some("/bin/wb statusline"), false, None);
        assert!(no_status.get("statusLine").is_none());
        assert!(no_status["hooks"].get("SessionStart").is_some());
        assert!(session_settings("u", "t", None, true, None).get("statusLine").is_none());
        // A held PermissionRequest outlasts Workbench's wait; the others answer at once.
        assert_eq!(s["hooks"]["PermissionRequest"][0]["hooks"][0]["timeout"], 630);
        assert_eq!(s["hooks"]["PermissionRequest"][0]["matcher"], "*");
        assert_eq!(no_status["hooks"]["PermissionRequest"][0]["hooks"][0]["timeout"], 5);
        let m = mcp_config("http://127.0.0.1:1/mcp", "wba_tok", "abc");
        assert_eq!(m["mcpServers"]["workbench"]["headers"]["X-Workbench-Terminal"], "abc");
    }

    #[test]
    fn detects_user_status_lines() {
        let home = tempfile::tempdir().unwrap();
        let proj = tempfile::tempdir().unwrap();
        assert!(!user_defines_statusline(home.path(), &[proj.path()]));
        std::fs::create_dir_all(proj.path().join(".claude")).unwrap();
        std::fs::write(proj.path().join(".claude/settings.local.json"), r#"{"statusLine":{"type":"command","command":"x"}}"#).unwrap();
        assert!(user_defines_statusline(home.path(), &[proj.path()]));
        std::fs::write(home.path().join("settings.json"), r#"{"model":"opus"}"#).unwrap();
        assert!(!user_defines_statusline(home.path(), &[]));
    }

    #[test]
    fn finds_claude_links() {
        let t = "Visit: https://claude.ai/code?workspace=http://localhost:6/ and \x1b]8;;https://claude.ai/code/session_AB1\x07here\x1b]8;;\x07.";
        assert_eq!(claude_urls(t), vec!["https://claude.ai/code?workspace=http://localhost:6/", "https://claude.ai/code/session_AB1"]);
        assert!(claude_urls("https://claude.ai/login").is_empty());
    }

    #[test]
    fn prompts_never_go_into_dialogs() {
        assert!(accepts_prompt(AgentState::Idle));
        assert!(accepts_prompt(AgentState::Working));
        assert!(!accepts_prompt(AgentState::NeedsPermission));
        assert!(!accepts_prompt(AgentState::NeedsInput));
        assert!(!accepts_prompt(AgentState::Starting));
        assert!(!accepts_prompt(AgentState::Exited));
    }

    #[test]
    fn model_validation() {
        assert!(valid_model("claude-opus-4-5[1m]"));
        assert!(valid_model("haiku"));
        assert!(!valid_model("x; rm -rf /"));
    }

    fn project(dir: &Path, agent_toml: &str) -> Project {
        let file: crate::config::ProjectFile = toml::from_str(&format!("schema = 1\n[project]\nid = \"p\"\nname = \"p\"\nroot = \".\"\n{agent_toml}")).unwrap();
        Project {
            id: "p".into(),
            name: "p".into(),
            root: dir.to_path_buf(),
            config: file,
            remote: None,
            warnings: vec![],
            repo_secret_names: Default::default(),
            overlay_error: None,
            repos: Default::default(),
            repo: 0,
        }
    }

    fn cfg(text: &str) -> AgentsConfig {
        toml::from_str::<crate::config::GlobalConfig>(text).unwrap().agents
    }

    #[test]
    fn launch_settings_per_provider() {
        let dir = tempfile::tempdir().unwrap();
        let p = project(dir.path(), "[agent]\nmodel = \"haiku\"\neffort = \"low\"\npermission_mode = \"plan\"\n");
        let c = cfg("[agents]\neffort = \"high\"\n[agents.providers.codex]\nmodel = \"gpt-5.5\"\npermission_mode = \"bypass\"\n[agents.providers.kimi]\npermission_mode = \"plan\"\n");
        let prov = |id: &str| providers::find(&c, Some(id)).unwrap();
        // Claude: project [agent] over [agents].
        let l = resolve_launch(&prov("claude"), &c, &p, &AgentRequest::default()).unwrap();
        assert_eq!((l.provider.as_deref(), l.model.as_deref(), l.effort.as_deref(), l.permission_mode.as_deref()), (Some("claude"), Some("haiku"), Some("low"), Some("plan")));
        // Codex: the project's Claude settings do not apply; a dangerous default is ignored…
        let l = resolve_launch(&prov("codex"), &c, &p, &AgentRequest::default()).unwrap();
        assert_eq!((l.model.as_deref(), l.effort.as_deref(), l.permission_mode.as_deref(), l.remote_control), (Some("gpt-5.5"), None, None, false));
        // …but an explicit choice selects it.
        let req = AgentRequest { permission_mode: Some("bypass".into()), effort: Some("xhigh".into()), remote_control: Some(true), ..Default::default() };
        let l = resolve_launch(&prov("codex"), &c, &p, &req).unwrap();
        assert_eq!((l.permission_mode.as_deref(), l.effort.as_deref(), l.remote_control), (Some("bypass"), Some("xhigh"), false));
        // Values of another kind are refused.
        let bad = AgentRequest { permission_mode: Some("acceptEdits".into()), ..Default::default() };
        assert!(resolve_launch(&prov("codex"), &c, &p, &bad).is_err());
        let bad = AgentRequest { effort: Some("high".into()), ..Default::default() };
        assert!(resolve_launch(&prov("kimi"), &c, &p, &bad).is_err());
        let l = resolve_launch(&prov("kimi"), &c, &p, &AgentRequest::default()).unwrap();
        assert_eq!(l.permission_mode.as_deref(), Some("plan"));
        // Custom CLIs take no model and no directories.
        let c2 = cfg("[agents.providers.mycli]\ncommand = \"mycli\"\n");
        let mycli = providers::find(&c2, Some("mycli")).unwrap();
        assert!(resolve_launch(&mycli, &c2, &p, &AgentRequest { model: Some("x".into()), ..Default::default() }).is_err());
        let l = resolve_launch(&mycli, &c2, &p, &AgentRequest { add_dirs: vec!["/".into()], ..Default::default() }).unwrap();
        assert!(l.add_dirs.is_empty());
        // Aider takes a model and its dangerous preset only when asked, but no directories;
        // Gemini takes directories.
        let aider = providers::find(&c2, Some("aider")).unwrap();
        let l = resolve_launch(&aider, &c2, &p, &AgentRequest { model: Some("sonnet".into()), add_dirs: vec!["/".into()], ..Default::default() }).unwrap();
        assert_eq!((l.model.as_deref(), l.add_dirs.len(), l.permission_mode.as_deref()), (Some("sonnet"), 0, None));
        let l = resolve_launch(&aider, &c2, &p, &AgentRequest { permission_mode: Some("yes-always".into()), ..Default::default() }).unwrap();
        assert_eq!(l.permission_mode.as_deref(), Some("yes-always"));
        let gem = providers::find(&c2, Some("gemini")).unwrap();
        let l = resolve_launch(&gem, &c2, &p, &AgentRequest { add_dirs: vec!["/".into()], ..Default::default() }).unwrap();
        assert_eq!(l.add_dirs, ["/"]);
        assert!(resolve_launch(&gem, &c2, &p, &AgentRequest { effort: Some("high".into()), ..Default::default() }).is_err());
        // Settings a kind cannot take are dropped (with a warning) instead of failing each start.
        let c3 = cfg("[agents.providers.kimi]\neffort = \"high\"\n[agents.providers.mycli2]\ncommand = \"x\"\nmodel = \"gpt-x\"\n");
        assert!(resolve_launch(&providers::find(&c3, Some("kimi")).unwrap(), &c3, &p, &AgentRequest::default()).is_ok());
        assert!(resolve_launch(&providers::find(&c3, Some("mycli2")).unwrap(), &c3, &p, &AgentRequest::default()).is_ok());
        // A default provider that does not exist is named as such.
        let typo = cfg("[agents]\ndefault_provider = \"codx\"\n");
        let err = find_provider(&typo, None).unwrap_err();
        assert!(err.code == "not_configured" && err.message.contains("[agents].default_provider is \"codx\""), "{}", err.message);
    }

    #[test]
    fn workspace_folders_are_created_private() {
        let data = tempfile::tempdir().unwrap();
        let dirs = workspace_dirs(data.path(), Some("shop"));
        // Native separators (`join("workspace/shop")` would keep the `/` on Windows).
        let root = data.path().join("workspace");
        assert_eq!(dirs, [root.join("shop").display().to_string(), root.join("home").display().to_string()]);
        for d in &dirs {
            crate::util::os::perm::assert_mode(Path::new(d), 0o700);
        }
        // Ids that are not plain names get only the home folder.
        assert_eq!(workspace_dirs(data.path(), Some("../etc")).len(), 1);
        assert_eq!(workspace_dirs(data.path(), None).len(), 1);
    }

    #[test]
    fn workbench_folders_go_to_claude_settings_and_the_users_stay_on_the_command_line() {
        let data = tempfile::tempdir().unwrap();
        let d = data.path();
        let ws = workspace_dirs(d, Some("shop"));
        let handoff = d.join("handoffs").join("abc").display().to_string();
        let mine = tempfile::tempdir().unwrap().path().display().to_string();
        // Folders that only look like Workbench's: a climb out, a sibling, the data folder itself.
        let climb = d.join("workspace").join("..").join("..").join("etc").display().to_string();
        let sibling = d.join("workspace-trash").display().to_string();
        let whole = d.display().to_string();
        assert!(ws.iter().all(|w| is_own_folder(d, w)) && is_own_folder(d, &handoff));
        assert!(![&mine, &climb, &sibling, &whole].iter().any(|x| is_own_folder(d, x)));

        // Next to an avatar's allowed tools, which stay.
        let mut settings = json!({ "hooks": {}, "permissions": { "allow": ["mcp__workbench__avatar_say"] } });
        let all: Vec<String> = [mine.clone()].into_iter().chain(ws.clone()).chain([handoff.clone(), climb.clone()]).collect();
        let argv_dirs = own_folders_into_settings(&mut settings, d, all);
        assert_eq!(argv_dirs, [mine, climb]);
        let want: Vec<String> = ws.into_iter().chain([handoff]).collect();
        assert_eq!(settings["permissions"], json!({ "allow": ["mcp__workbench__avatar_say"], "additionalDirectories": want }));

        // Without any of its own folders, the settings get no permissions entry.
        let mut plain = json!({ "hooks": {} });
        assert_eq!(own_folders_into_settings(&mut plain, d, vec!["/srv/x".into()]), ["/srv/x"]);
        assert!(plain.get("permissions").is_none(), "{plain}");
    }
}
