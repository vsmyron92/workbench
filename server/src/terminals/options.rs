//! Session options changed inside a running session (`/effort`, ultracode, `/model`, the permission
//! mode, `/rename`), written back to the `AgentLaunch` the session is started from again. Without this
//! a restart replays the options of the first start: Claude Code restores neither effort nor ultracode
//! when it resumes, and a flag wins over what a CLI does restore.
//!
//! What is followed of Claude Code, and why only that (2.1.358, probed live):
//! * the output of the CLI's own commands in the transcript (`command_row`), at once. A command
//!   typed while a turn runs leaves none;
//! * `ultra_effort_enter` / `ultra_effort_exit` with the next prompt, however it was switched, and
//!   the label on the border of the input box (`ultracode_shown`), also mid-turn;
//! * the status line's effort, also mid-turn. It says what is in effect, chosen or default, so only
//!   a difference from what this process said first is a choice, and none that comes with another model;
//! * the permission mode of prompts, `permission-mode` records and hooks. Where the session was
//!   started without one, only a difference from the first: Claude Code restores that one itself.
//!
//! Never followed: `effort` and `model` of hooks and answers, which are the turn's (a skill may
//! override both), and the status line's model by itself (`opusplan` and `haiku` have another one in
//! plan mode). `restricted`, `remote_control` and the folders never change from here.
//!
//! The other CLIs, from their source only (none was run):
//! * Codex: the settings in its rollout (`codex::Settings`, `Watch::codex`): model and effort, always
//!   both (one flag alone makes Codex take the other from its configuration), and the permission preset;
//! * Gemini CLI: the approval mode and the model on its screen (`options_screen`);
//! * Aider: the model and the reasoning effort on its screen;
//! * Kimi Code restores its own, so a restart leaves its flags out (`launch_plain`).

use std::io::{BufRead, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::codex;
use super::options_screen as screen;
use super::providers::{valid_model, Provider, ProviderKind};
use super::store::AgentLaunch;
use super::transcript::{self, clean_line};

/// One option as the user left it.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// `None`: back to the model's default (`/effort auto`).
    Effort(Option<String>),
    Ultracode(bool),
    /// `/model <name>`: what was asked for, before the answer says whether it was taken.
    ModelAsked(Option<String>),
    /// `/model` was answered with the display name of the model the session has now.
    ModelPicked(String),
    /// A model id the session reports: the user's choice only where it is the one picked.
    ModelNamed(String),
    /// Another model, by the name its CLI takes.
    Model(String),
    PermissionMode(String),
    Name(String),
}

/// How far the transcript was read for changes. Saved with the options it produced, so what was
/// written after it (a crash, the CLI's last records as it is stopped) is read at the next start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReadTo {
    pub path: String,
    pub offset: u64,
}

/// Runtime state of following one process. The default follows nothing.
#[derive(Debug, Default)]
pub struct Watch {
    kind: Option<ProviderKind>,
    efforts: &'static [&'static str],
    /// Not for a model server of your own or a hosted API: their model is part of the
    /// environment Workbench sets up, not just a flag.
    models: bool,
    effort: Option<String>,
    model: Option<String>,
    /// The last status line named another model: an effort that changes with it is that model's own.
    model_changed: bool,
    asked: Option<String>,
    picked: Option<String>,
    /// Started without a permission mode: the first one reported is the CLI's own.
    mode_free: bool,
    first_mode: Option<String>,
    /// The ultracode label of the input box, and whether the last look differed from it.
    label: Option<bool>,
    label_differs: bool,
    /// Codex: a `thread_settings_applied` of this thread was read. From then on only those count: a
    /// running turn repeats the settings it began with.
    applied: bool,
    /// Codex: the file is a fork's, so a `turn_context` before that may be the other conversation's.
    forked: bool,
    /// Gemini: the last look at the screen, to take only what shows twice in a row.
    look: (Option<&'static str>, Option<String>),
    /// Gemini: its model dialog was open since the last look at the model.
    picking: bool,
}

impl Watch {
    pub fn new(p: &Provider, l: &AgentLaunch) -> Self {
        if !matches!(p.kind, ProviderKind::Claude | ProviderKind::Codex | ProviderKind::Gemini | ProviderKind::Aider) {
            return Self::default();
        }
        Watch {
            kind: Some(p.kind),
            efforts: p.efforts_for(l.model.as_deref()),
            models: p.local.is_none() && p.api.is_none(),
            mode_free: l.permission_mode.is_none(),
            ..Default::default()
        }
    }

    /// The changes a status line payload shows.
    pub fn status(&mut self, v: &Value) -> Vec<Change> {
        let mut out = vec![];
        if self.kind != Some(ProviderKind::Claude) {
            return out;
        }
        let mut other_model = false;
        if let Some(m) = v.pointer("/model/id").and_then(Value::as_str).filter(|m| !m.is_empty()) {
            other_model = self.model.replace(m.to_string()).is_some_and(|was| was != m);
            if self.picked.is_some() {
                out.push(Change::ModelNamed(m.to_string()));
            }
        }
        let with_model = std::mem::replace(&mut self.model_changed, other_model) || other_model;
        if let Some(e) = v.pointer("/effort/level").and_then(Value::as_str).filter(|e| !e.is_empty()) {
            if self.effort.replace(e.to_string()).is_some_and(|was| was != e) && !with_model {
                out.push(Change::Effort(Some(e.to_string())));
            }
        }
        out
    }

    /// Whether `screen` has something to look for.
    pub fn reads_screen(&self) -> bool {
        matches!(self.kind, Some(ProviderKind::Claude | ProviderKind::Gemini | ProviderKind::Aider))
    }

    /// The changes the screen shows.
    pub fn screen(&mut self, visible: &str) -> Vec<Change> {
        match self.kind {
            Some(ProviderKind::Claude) => self.ultracode_label(visible).into_iter().collect(),
            Some(ProviderKind::Gemini) => self.gemini(visible),
            Some(ProviderKind::Aider) => screen::aider(visible)
                .into_iter()
                .flat_map(|a| match a {
                    screen::Aider::Model(m, e) => vec![Change::Model(m), Change::Effort(e)],
                    screen::Aider::Effort(e) => vec![Change::Effort(e)],
                })
                .collect(),
            _ => vec![],
        }
    }

    /// The approval mode, whenever it shows; the model only where its user picked it: Gemini changes it
    /// by itself too, when one is out of quota.
    fn gemini(&mut self, visible: &str) -> Vec<Change> {
        let mut out = vec![];
        let mode = screen::gemini_mode(visible);
        if let Some(m) = mode.filter(|_| self.look.0 == mode) {
            out.push(Change::PermissionMode(m.to_string()));
        }
        self.picking |= screen::gemini_picks_model(visible);
        let model = screen::gemini_model(visible);
        if let Some(now) = model.as_ref().filter(|_| self.look.1 == model) {
            let asked = self.picking || screen::gemini_model_set(visible).as_ref() == Some(now);
            if self.model.replace(now.clone()).is_some_and(|was| was != *now) && asked {
                out.push(Change::Model(now.clone()));
            }
            self.picking = false;
        }
        self.look = (mode, model);
        out
    }

    /// A Codex rollout that begins with another conversation's records.
    pub fn codex_fork(&mut self) {
        self.forked = true;
    }

    /// The changes in what Codex says the thread `own` runs with. What it says first is a choice only
    /// where the session was started with something else.
    pub fn codex(&mut self, l: &AgentLaunch, own: &str, s: &codex::Settings) -> Vec<Change> {
        if self.kind != Some(ProviderKind::Codex) || s.thread.as_deref().is_some_and(|t| t != own) || (!s.applied && (self.applied || self.forked)) {
            return vec![];
        }
        self.applied |= s.applied;
        let mut out = vec![];
        if let Some(model) = s.model.clone() {
            let first = self.model.is_none();
            let was = if first { (l.model.clone().filter(|_| self.models).or_else(|| Some(model.clone())), l.effort.clone().or_else(|| s.effort.clone())) } else { (self.model.clone(), self.effort.clone()) };
            // Plan mode's own effort is not the one to come back with; nor is none, where one was asked for.
            let effort = if s.plan || (first && s.effort.is_none()) { was.1.clone() } else { s.effort.clone() };
            if was != (Some(model.clone()), effort.clone()) {
                out.extend([Change::Model(model.clone()), Change::Effort(effort.clone())]);
            }
            (self.model, self.effort) = (Some(model), effort);
        }
        out.extend(s.mode.map(|m| Change::PermissionMode(m.to_string())));
        out
    }

    /// The label came or went, twice in a row (a redraw can hide it).
    fn ultracode_label(&mut self, visible: &str) -> Option<Change> {
        let shown = ultracode_shown(visible)?;
        if *self.label.get_or_insert(shown) == shown {
            self.label_differs = false;
            return None;
        }
        if !std::mem::replace(&mut self.label_differs, true) {
            return None;
        }
        self.label = Some(shown);
        self.label_differs = false;
        Some(Change::Ultracode(shown))
    }

    /// Write one change into the launch options. Returns whether they changed.
    pub fn apply(&mut self, l: &mut AgentLaunch, c: Change) -> bool {
        let Some(kind) = self.kind else { return false };
        let before = l.clone();
        match c {
            Change::Effort(None) => {
                l.effort = None;
                // The status line says the default next: that is no choice.
                if kind == ProviderKind::Claude {
                    self.effort = None;
                }
            }
            // Codex and Aider know levels of their own, by model.
            Change::Effort(Some(e)) if self.efforts.contains(&e.as_str()) || (kind != ProviderKind::Claude && is_level(&e)) => l.effort = Some(e),
            Change::Effort(Some(_)) => {}
            Change::Ultracode(on) => {
                l.ultracode = on;
                l.ultracode_off = !on;
            }
            Change::Model(m) => self.set_model(l, m),
            Change::ModelAsked(m) => self.asked = m,
            Change::ModelPicked(name) => match self.asked.take().or_else(|| named_in(&name)) {
                Some(asked) => {
                    self.picked = None;
                    self.set_model(l, asked);
                }
                None => match self.model.clone().filter(|id| is_model(&name, id)) {
                    Some(id) => self.set_model(l, id),
                    // Its id comes with the status line or the next prompt.
                    None => self.picked = Some(name),
                },
            },
            Change::ModelNamed(id) => {
                if self.picked.take_if(|name| is_model(name, &id)).is_some() {
                    self.set_model(l, id);
                }
            }
            Change::PermissionMode(m) => self.set_mode(l, &m),
            // Only over a `--name` that would undo it: Claude Code restores the name otherwise.
            Change::Name(n) => {
                let n = clean_line(&n, 80);
                if l.name.is_some() && !n.is_empty() {
                    l.name = Some(n);
                }
            }
        }
        *l != before
    }

    fn set_model(&self, l: &mut AgentLaunch, model: String) {
        if self.models && valid_model(&model) && !model.starts_with('-') {
            l.model = Some(model);
        }
    }

    /// A mode that never asks is not taken from what a session reports, unless its user started it that
    /// way: a dangerous preset is an explicit choice (`resolve_launch`). Such a session keeps the choice
    /// open while it is in another mode (`can_bypass`), as it does within one process.
    fn set_mode(&mut self, l: &mut AgentLaunch, reported: &str) {
        let Some(kind) = self.kind else { return };
        // Claude Code reports `manual` by its older name.
        let mode = if kind == ProviderKind::Claude && reported == "default" { "manual" } else { reported };
        let preset = |m: &str| kind.permission_modes().iter().find(|p| p.id == m);
        let Some(p) = preset(mode) else { return };
        // A default of the user's or the repository's settings stays theirs to change.
        if self.mode_free && self.first_mode.get_or_insert_with(|| mode.to_string()) == mode {
            l.permission_mode = None;
            return;
        }
        // Gemini asks in a folder it does not trust, whatever it was started with.
        if kind == ProviderKind::Gemini && !self.mode_free && self.first_mode.is_none() {
            self.first_mode = Some(mode.to_string());
            return;
        }
        let was_dangerous = l.permission_mode.as_deref().and_then(preset).is_some_and(|p| p.dangerous);
        if p.dangerous && !was_dangerous && !l.can_bypass {
            return;
        }
        l.can_bypass |= was_dangerous && !p.dangerous;
        l.permission_mode = Some(mode.to_string());
    }
}

fn is_level(e: &str) -> bool {
    (1..=20).contains(&e.len()) && e.starts_with(|c: char| c.is_ascii_alphanumeric()) && e.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// Whether the input box on screen has Claude Code's ultracode label on its top border
/// (`──── ultracode ─`); `None` without an input box (a dialog, a full-screen view).
fn ultracode_shown(visible: &str) -> Option<bool> {
    const EDGE: &str = "──────────";
    let rows: Vec<&str> = visible.lines().map(str::trim_end).collect();
    let bottom = rows.iter().rposition(|r| r.starts_with(EDGE) && r.chars().all(|c| c == '─'))?;
    let prompt = rows[..bottom].iter().rposition(|r| r.starts_with('❯'))?;
    let top = rows[prompt.checked_sub(1)?];
    top.starts_with(EDGE).then(|| top.ends_with(" ultracode ─"))
}

/// The model a `/model` answer names by itself: `fable (claude-fable-5-2)`, or a mode of two models.
fn named_in(name: &str) -> Option<String> {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\((claude-[A-Za-z0-9._:\[\]-]+)\)").unwrap());
    let low = name.to_lowercase();
    ID.captures(name).map(|c| c[1].to_string()).or_else(|| (low.contains("opus") && low.contains("plan")).then(|| "opusplan".into()))
}

/// Whether `id` is the model shown as `name` (`Opus 4.6 (1M context)`: `claude-opus-4-6[1m]`). A name
/// of another form is taken to be the model that comes next.
fn is_model(name: &str, id: &str) -> bool {
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z]+) (\d+(?:\.\d+)?)(?:$| )").unwrap());
    static MORE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^-\d{1,2}(?:\D|$)").unwrap());
    let Some(c) = NAME.captures(name) else { return true };
    let want = format!("{}-{}", c[1].to_lowercase(), c[2].replace('.', "-"));
    let low = id.to_lowercase();
    // `opus-5` is not in `claude-opus-5-6`; a date may follow.
    low.split_once(&want).is_some_and(|(_, rest)| !MORE.is_match(rest)) && low.contains("[1m]") == name.contains("(1M")
}

// ---------------------------------------------------------------- transcript

static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new("\x1b\\[[0-9;]*[A-Za-z]").unwrap());
static WITH_EFFORT: LazyLock<Regex> = LazyLock::new(|| Regex::new("`([a-z]+)` effort").unwrap());

/// What Claude Code notes of a command of its own (`/effort`, `/model`), and only that: what
/// anybody writes into the session, however it looks, is a prompt, and a prompt's record has a
/// permission mode or an origin.
fn command_row(v: &Value) -> Option<&str> {
    let s = |k: &str| v.get(k).and_then(Value::as_str);
    match s("type")? {
        "user" => {
            if v.get("permissionMode").is_some() || v.get("origin").is_some_and(|o| !o.is_null()) || s("rowSource").is_some_and(|r| r != "local") {
                return None;
            }
            v.pointer("/message/content")?.as_str()
        }
        "system" if s("subtype") == Some("local_command") => s("content"),
        _ => None,
    }
}

fn of_row(row: &str) -> Vec<Change> {
    if let Some(out) = row.strip_prefix("<local-command-stdout>").and_then(|r| r.strip_suffix("</local-command-stdout>")) {
        return of_output(out);
    }
    if row.starts_with("<command-name>/model</command-name>") {
        let asked = row.split_once("<command-args>").and_then(|(_, r)| r.split_once("</command-args>")).map(|(a, _)| a.trim());
        return vec![Change::ModelAsked(asked.filter(|a| !a.is_empty() && *a != "default" && valid_model(a)).map(str::to_string))];
    }
    vec![]
}

fn of_output(text: &str) -> Vec<Change> {
    let text = ANSI.replace_all(text.trim(), "");
    let word = |s: &str| s.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default().to_string();
    if let Some(rest) = text.strip_prefix("Set effort level to ") {
        let level = word(rest);
        // Claude Code before 2.1.284: ultracode was a level of its own, at `xhigh`.
        if level == "ultracode" {
            return vec![Change::Effort(Some("xhigh".into())), Change::Ultracode(true)];
        }
        let mut out = vec![Change::Effort(Some(level))];
        if text.ends_with("· Ultracode off") {
            out.push(Change::Ultracode(false));
        } else if text.ends_with("· Ultracode on") {
            out.push(Change::Ultracode(true));
        }
        return out;
    }
    if text.starts_with("Effort level set to auto") {
        return vec![Change::Effort(None)];
    }
    if let Some(rest) = text.strip_prefix("Ultracode ") {
        return match word(rest).as_str() {
            "on" => vec![Change::Ultracode(true)],
            "off" => vec![Change::Ultracode(false)],
            _ => vec![],
        };
    }
    if let Some(rest) = text.strip_prefix("Set model to ") {
        // The name is in backticks, or (`/config`) all there is.
        let name = rest.strip_prefix('`').and_then(|r| r.split_once('`')).map_or(rest, |(n, _)| n);
        let mut out = vec![Change::ModelPicked(name.trim().to_string())];
        out.extend(WITH_EFFORT.captures(&text).map(|c| Change::Effort(Some(c[1].to_string()))));
        return out;
    }
    if text.starts_with("Kept model as ") {
        return vec![Change::ModelAsked(None)];
    }
    vec![]
}

/// The option changes one transcript record of the session itself (no subagent's) shows. Permission
/// modes are `transcript::Record::PermissionMode`.
pub fn of_record(v: &Value) -> Vec<Change> {
    let at = |p: &str| v.pointer(p).and_then(Value::as_str);
    match at("/type") {
        Some("user" | "system") => command_row(v).map(of_row).unwrap_or_default(),
        Some("custom-title") => at("/customTitle").map(|n| vec![Change::Name(n.to_string())]).unwrap_or_default(),
        Some("attachment") => match at("/attachment/type") {
            Some("ultra_effort_enter") => vec![Change::Ultracode(true)],
            Some("ultra_effort_exit") => vec![Change::Ultracode(false)],
            Some("model") => at("/attachment/identity/modelId").map(|m| vec![Change::ModelNamed(m.to_string())]).unwrap_or_default(),
            _ => vec![],
        },
        _ => vec![],
    }
}

/// Where reading a transcript for missed changes begins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum From {
    Offset(u64),
    /// Records written after this time (ms). For a session from before `ReadTo` was kept: its
    /// options are those of its creation.
    Time(i64),
}

/// Lines worth parsing: a transcript can be large, and nearly all of it is something else.
static WORTH: LazyLock<regex::bytes::Regex> =
    LazyLock::new(|| regex::bytes::Regex::new("ermissionMode\"|<local-command-stdout>|<command-name>/model<|\"ultra_effort_|\"custom-title\"|\"modelId\"").unwrap());

/// The changes in the transcript at `path` from `from` on, in order (blocking).
pub fn missed(path: &Path, from: From) -> std::io::Result<Vec<Change>> {
    let mut out = vec![];
    read_from(path, from, &WORTH, |line| out.extend(transcript::parse_line(line).into_iter().filter_map(|r| r.option())))?;
    Ok(out)
}

/// The settings in the Codex rollout at `path` from `from` on, in order (blocking).
pub fn missed_codex(path: &Path, from: From) -> std::io::Result<Vec<codex::Event>> {
    static WORTH: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new("\"turn_context\"|\"thread_settings_applied\"|\"forked_from_id\"").unwrap());
    let mut out = vec![];
    read_from(path, from, &WORTH, |line| out.extend(codex::parse_line(line).into_iter().filter(|e| matches!(e, codex::Event::Settings(_) | codex::Event::Forked))))?;
    Ok(out)
}

fn read_from(path: &Path, from: From, worth: &regex::bytes::Regex, mut take: impl FnMut(&[u8])) -> std::io::Result<()> {
    let mut f = std::fs::File::open(path)?;
    let mut after = None;
    match from {
        From::Offset(o) => {
            f.seek(SeekFrom::Start(o))?;
        }
        From::Time(t) => after = Some(t),
    }
    let mut r = std::io::BufReader::with_capacity(256 * 1024, f);
    let mut line = vec![];
    loop {
        line.clear();
        if r.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if !worth.is_match(&line) {
            continue;
        }
        // Records are in order; those without a time belong to the ones around them.
        if let Some(t) = after {
            if transcript::line_time(&line).is_none_or(|at| at <= t) {
                continue;
            }
            after = None;
        }
        take(&line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn watch(l: &AgentLaunch) -> Watch {
        let cfg = crate::config::GlobalConfig::default();
        Watch::new(&super::super::providers::find(&cfg.agents, Some("claude")).unwrap(), l)
    }

    fn said(text: &str) -> Value {
        json!({ "type": "user", "isSidechain": false, "rowSource": "local", "message": { "role": "user", "content": format!("<local-command-stdout>{text}</local-command-stdout>") } })
    }

    /// The options after `records`, for a session started with `l`.
    fn after(mut l: AgentLaunch, records: &[Value]) -> AgentLaunch {
        let mut w = watch(&l);
        for v in records {
            for r in transcript::parse_line(v.to_string().as_bytes()) {
                if let Some(c) = r.option() {
                    w.apply(&mut l, c);
                }
            }
        }
        l
    }

    #[test]
    fn effort_and_ultracode_follow_what_the_cli_answers() {
        let start = || AgentLaunch { ultracode: true, effort: Some("max".into()), ..Default::default() };
        let got = |t: &str| {
            let l = after(start(), &[said(t)]);
            (l.effort, l.ultracode, l.ultracode_off)
        };
        let is = |e: &str, on: bool, off: bool| (Some(e.to_string()), on, off);
        assert_eq!(got("Ultracode off. Effort stays max."), is("max", false, true));
        assert_eq!(got("Ultracode on (this session only): dynamic workflows on every task. Effort stays max."), is("max", true, false));
        assert_eq!(got("Set effort level to high (saved as your default for new sessions): Comprehensive"), is("high", true, false));
        assert_eq!(got("Set effort level to low (this session only): Quick · Ultracode off"), is("low", false, true));
        assert_eq!(got("Set effort level to ultracode (this session only): xhigh + dynamic workflow orchestration"), is("xhigh", true, false));
        assert_eq!(got("Effort level set to auto"), (None, true, false));
        for nothing in ["Current effort level: medium (x)", "Cancelled", "Unknown option: default. Options: low, ultracode [on|off]", "Not applied: CLAUDE_CODE_EFFORT_LEVEL=high overrides effort", "Ultracode isn't available on Haiku", "Set effort level to warp"] {
            assert_eq!(got(nothing), is("max", true, false), "{nothing}");
        }
        // The markers that come with the next prompt say it too (a switch made during a turn).
        let mark = |t: &str| json!({ "type": "attachment", "isSidechain": false, "attachment": { "type": t } });
        assert!(after(start(), &[mark("ultra_effort_exit")]).ultracode_off);
        let on = after(AgentLaunch::default(), &[mark("ultra_effort_enter")]);
        assert!(on.ultracode && !on.ultracode_off);
        // The last word counts.
        let l = after(start(), &[said("Ultracode off. Effort stays max."), mark("ultra_effort_exit"), said("Ultracode on (this session only): x"), mark("ultra_effort_enter")]);
        assert!(l.ultracode && !l.ultracode_off);
    }

    #[test]
    fn only_the_cli_itself_changes_an_option() {
        let start = AgentLaunch { ultracode: true, effort: Some("low".into()), permission_mode: Some("manual".into()), ..Default::default() };
        let text = "Ultracode off. Effort stays low.";
        let tag = format!("<local-command-stdout>{text}</local-command-stdout>");
        let edit = |k: &str, x: Value| {
            let mut v = said(text);
            v[k] = x;
            v
        };
        for forged in [
            // Typed, pasted, sent by another session or by a tool: a prompt, or content in blocks.
            edit("permissionMode", json!("manual")),
            edit("origin", json!({ "kind": "peer" })),
            edit("rowSource", json!("harness")),
            edit("isSidechain", json!(true)),
            edit("isMeta", json!(true)),
            edit("message", json!({ "content": [{ "type": "text", "text": tag }] })),
            edit("message", json!({ "content": [{ "type": "tool_result", "tool_use_id": "t", "content": tag }] })),
            edit("message", json!({ "content": format!("see {tag}") })),
            edit("message", json!({ "content": text })),
            json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": tag }] } }),
            json!({ "type": "system", "subtype": "informational", "content": tag }),
        ] {
            assert_eq!(after(start.clone(), std::slice::from_ref(&forged)), start, "{forged}");
        }
        // Older versions do not say where a row comes from.
        let mut old = said(text);
        old.as_object_mut().unwrap().remove("rowSource");
        assert!(after(start, &[old]).ultracode_off);
    }

    #[test]
    fn the_model_is_taken_by_id_once_the_user_picked_one() {
        let named = |id: &str| json!({ "type": "attachment", "attachment": { "type": "model", "identity": { "modelId": id } } });
        let asked = |a: &str| {
            let mut v = said("");
            v["message"]["content"] = json!(format!("<command-name>/model</command-name>\n            <command-message>model</command-message>\n            <command-args>{a}</command-args>"));
            v
        };
        let model = |r: &[Value]| after(AgentLaunch { model: Some("opus".into()), ..Default::default() }, r).model.unwrap();
        assert_eq!(model(&[named("claude-sonnet-5-6")]), "opus", "nobody picked it");
        // By name: as it was asked for.
        assert_eq!(model(&[asked("sonnet"), said("Set model to `Sonnet 5.6` and saved as your default for new sessions")]), "sonnet");
        assert_eq!(model(&[asked("opusplan"), said("Set model to `Opus Plan` and saved")]), "opusplan");
        assert_eq!(model(&[asked("sonnet"), said("Kept model as `Opus 5.6 (default)`")]), "opus");
        // In the picker: the id that fits the name it shows (plan mode has another one for a while).
        let picked = said("Set model to `Haiku 5.5` for this session only");
        assert_eq!(model(&[asked(""), picked.clone(), named("claude-sonnet-5-6")]), "opus");
        assert_eq!(model(&[asked(""), picked, named("claude-sonnet-5-6"), named("claude-haiku-5-5-20261001")]), "claude-haiku-5-5-20261001");
        assert_eq!(model(&[asked("bad model"), said("Set model to \u{1b}[1mfable (claude-fable-5-2)\u{1b}[22m")]), "claude-fable-5-2");
        let l = after(AgentLaunch::default(), &[said("Set model to `Opus 5.6` for this session only with `max` effort"), named("claude-opus-5-6")]);
        assert_eq!((l.model.as_deref(), l.effort.as_deref()), (Some("claude-opus-5-6"), Some("max")));
        for (name, id, fits) in [
            ("Opus 5 (1M context)", "claude-opus-5[1m]", true),
            ("Opus 5 (1M context)", "claude-opus-5", false),
            ("Opus 5", "claude-opus-5-6", false),
            ("Opus 5.6 (default)", "claude-opus-5-6", true),
            ("My gateway model", "x/y", true),
        ] {
            assert_eq!(is_model(name, id), fits, "{name} {id}");
        }
    }

    #[test]
    fn the_status_line_counts_only_where_it_changes() {
        let status = |e: &str, m: &str| json!({ "effort": { "level": e }, "model": { "id": m, "display_name": "x" } });
        let mut l = AgentLaunch { model: Some("opusplan".into()), ..Default::default() };
        let mut w = watch(&l);
        let see = |w: &mut Watch, l: &mut AgentLaunch, v: Value| {
            for c in w.status(&v) {
                w.apply(l, c);
            }
            (l.effort.clone(), l.model.clone().unwrap())
        };
        let is = |e: Option<&str>, m: &str| (e.map(str::to_string), m.to_string());
        // A default nobody chose stays one.
        assert_eq!(see(&mut w, &mut l, status("medium", "claude-sonnet-5-6")), is(None, "opusplan"));
        // Another model by itself (plan mode), with its own default effort, in this payload or the next.
        assert_eq!(see(&mut w, &mut l, status("high", "claude-opus-5-6")), is(None, "opusplan"));
        assert_eq!(see(&mut w, &mut l, status("high", "claude-sonnet-5-6")), is(None, "opusplan"));
        assert_eq!(see(&mut w, &mut l, status("medium", "claude-sonnet-5-6")), is(None, "opusplan"));
        assert_eq!(see(&mut w, &mut l, status("low", "claude-sonnet-5-6")), is(Some("low"), "opusplan"));
        // `/effort auto`: the default it shows next is no choice either.
        w.apply(&mut l, Change::Effort(None));
        assert_eq!(see(&mut w, &mut l, status("medium", "claude-sonnet-5-6")), is(None, "opusplan"));
        // The status line may know the picked model before or after the transcript says so.
        see(&mut w, &mut l, status("medium", "claude-opus-5-6"));
        w.apply(&mut l, Change::ModelPicked("Opus 5.6".into()));
        assert_eq!(l.model.as_deref(), Some("claude-opus-5-6"));
        w.apply(&mut l, Change::ModelPicked("Sonnet 5.6".into()));
        assert_eq!(see(&mut w, &mut l, status("medium", "claude-sonnet-5-6")), is(None, "claude-sonnet-5-6"));
        // Another CLI, or a watch not set up, changes nothing.
        let mut off = Watch::default();
        assert!(off.status(&status("low", "a")).is_empty() && !off.apply(&mut l, Change::Ultracode(true)));
    }

    #[test]
    fn the_label_of_the_input_box_shows_a_switch_made_during_a_turn() {
        let edge = "─".repeat(40);
        let on = format!("✻ Working…\n      ● high · ultracode · /effort\n{edge} ultracode ─\n❯ a draft\n  of two lines\n{edge}\n  Opus 5.6\n  ⏵⏵ auto mode on");
        let off = on.replace(" ultracode ─", "─").replace("● high · ultracode · /effort", "Ultracode off. Effort stays high.");
        assert_eq!((ultracode_shown(&on), ultracode_shown(&off)), (Some(true), Some(false)));
        assert_eq!(ultracode_shown(&format!("{edge} ultracode ─\n❯ quoted\n{edge}\n\n{edge}\n❯\n{edge}")), Some(false), "the box, not what is above it");
        for none in ["", "Do you want to proceed?\n❯ 1. Yes\n  2. No", edge.as_str()] {
            assert_eq!(ultracode_shown(none), None, "{none}");
        }
        let mut w = watch(&AgentLaunch::default());
        let seen: Vec<_> = [&on, &off, &on, &off, &off, &off, &on, &on].iter().map(|s| w.screen(s)).collect();
        assert_eq!(seen, [vec![], vec![], vec![], vec![], vec![Change::Ultracode(false)], vec![], vec![], vec![Change::Ultracode(true)]]);
        // What it shows first is how it started, whatever was asked for.
        assert_eq!((watch(&AgentLaunch { ultracode: true, ..Default::default() }).screen(&off), Watch::default().screen(&on)), (vec![], vec![]));
    }

    #[test]
    fn a_mode_that_never_asks_comes_back_only_where_the_user_started_with_it() {
        let run = |start: Option<&str>, modes: &[&str]| {
            let mut l = AgentLaunch { permission_mode: start.map(str::to_string), ..Default::default() };
            let mut w = watch(&l);
            for m in modes {
                w.apply(&mut l, Change::PermissionMode(m.to_string()));
            }
            (l.permission_mode.unwrap_or_default(), l.can_bypass)
        };
        assert_eq!(run(Some("plan"), &["acceptEdits"]), ("acceptEdits".into(), false));
        assert_eq!(run(Some("plan"), &["default"]), ("manual".into(), false));
        // Started without one: the first is the CLI's own default, and going back to it is none again.
        assert_eq!(run(None, &["acceptEdits", "acceptEdits"]), (String::new(), false));
        assert_eq!(run(None, &["auto", "plan"]), ("plan".into(), false));
        assert_eq!(run(None, &["bypassPermissions", "plan", "bypassPermissions"]), (String::new(), false));
        assert_eq!(run(None, &["default", "bypassPermissions"]), (String::new(), false));
        assert_eq!(run(Some("plan"), &["auto", "bypassPermissions"]), ("auto".into(), false));
        assert_eq!(run(Some("bypassPermissions"), &["plan"]), ("plan".into(), true));
        assert_eq!(run(Some("bypassPermissions"), &["plan", "bypassPermissions"]), ("bypassPermissions".into(), true));
        assert_eq!(run(Some("plan"), &["sudo"]), ("plan".into(), false));
    }

    fn of_kind(kind: &str, l: &AgentLaunch) -> Watch {
        let cfg = crate::config::GlobalConfig::default();
        Watch::new(&super::super::providers::find(&cfg.agents, Some(kind)).unwrap(), l)
    }

    #[test]
    fn codex_settings_count_where_they_change_and_only_for_this_thread() {
        let turn = |model: &str, effort: Option<&str>, approval: &str, sandbox: &str| json!({ "type": "turn_context", "payload": { "model": model, "effort": effort, "approval_policy": approval, "sandbox_policy": { "type": sandbox } } });
        let applied = |thread: &str, model: &str, effort: &str, profile: Value, plan: bool| json!({ "type": "event_msg", "payload": { "type": "thread_settings_applied", "thread_id": thread, "thread_settings": {
            "model": model, "reasoning_effort": effort, "approval_policy": "on-request", "active_permission_profile": profile, "collaboration_mode": { "mode": if plan { "plan" } else { "default" } } } } });
        let fork = json!({ "type": "session_meta", "payload": { "id": "me", "forked_from_id": "other" } });
        let run = |mut l: AgentLaunch, records: &[Value]| {
            let mut w = of_kind("codex", &l);
            for v in records {
                for e in codex::parse_line(v.to_string().as_bytes()) {
                    match e {
                        codex::Event::Forked => w.codex_fork(),
                        codex::Event::Settings(s) => {
                            for c in w.codex(&l, "me", &s) {
                                w.apply(&mut l, c);
                            }
                        }
                        _ => {}
                    }
                }
            }
            (l.model.unwrap_or_default(), l.effort.unwrap_or_default(), l.permission_mode.unwrap_or_default())
        };
        let is = |m: &str, e: &str, p: &str| (m.to_string(), e.to_string(), p.to_string());
        let none = AgentLaunch::default;
        let ws = || turn("a", Some("high"), "on-request", "workspace-write");
        // Its own defaults are nobody's choice, and going back to its first mode is none again.
        assert_eq!(run(none(), &[ws(), ws()]), is("", "", ""));
        assert_eq!(run(none(), &[ws(), turn("a", Some("high"), "never", "workspace-write"), ws()]), is("", "", ""));
        // Model and effort go together: one flag alone would take the other from the configuration.
        assert_eq!(run(none(), &[ws(), turn("a", Some("low"), "on-request", "read-only")]), is("a", "low", "read-only"));
        assert_eq!(run(none(), &[ws(), turn("b", None, "on-request", "workspace-write")]), is("b", "", ""));
        assert_eq!(run(none(), &[ws(), turn("b", Some("ultra"), "untrusted", "workspace-write")]), is("b", "ultra", ""), "levels of its own; no preset");
        // Started with something: the first record may already say that it is another.
        let given = || AgentLaunch { model: Some("a".into()), effort: Some("max".into()), permission_mode: Some("never-ask".into()), ..Default::default() };
        assert_eq!(run(given(), &[turn("a", Some("max"), "never", "workspace-write")]), is("a", "max", "never-ask"));
        assert_eq!(run(given(), &[turn("a", None, "never", "workspace-write")]), is("a", "max", "never-ask"));
        assert_eq!(run(given(), &[ws()]), is("a", "high", "workspace-write"));
        // Never without a sandbox, unless it was started so.
        assert_eq!(run(given(), &[turn("a", Some("max"), "never", "danger-full-access")]).2, "never-ask");
        let bypass = AgentLaunch { permission_mode: Some("bypass".into()), ..Default::default() };
        assert_eq!(run(bypass.clone(), &[turn("a", None, "never", "danger-full-access"), ws()]).2, "workspace-write");
        assert_eq!(run(bypass, &[ws(), turn("a", None, "never", "danger-full-access")]).2, "bypass");
        // A setting that changed, then the running turn's older ones; another thread's; plan mode's effort.
        let ro = || json!({ "id": ":read-only" });
        assert_eq!(run(none(), &[ws(), applied("me", "b", "low", ro(), false), ws()]), is("b", "low", "read-only"));
        assert_eq!(run(none(), &[ws(), applied("other", "b", "low", ro(), false)]), is("", "", ""));
        assert_eq!(run(none(), &[ws(), applied("me", "a", "medium", ro(), true)]), is("", "", "read-only"));
        assert_eq!(run(none(), &[ws(), applied("me", "a", "high", json!({ "id": "mine" }), false)]), is("", "", ""));
        assert_eq!(run(none(), &[ws(), applied("me", "a", "high", json!({ "id": ":read-only", "extends": "x" }), false)]), is("", "", ""));
        // A fork begins with the other conversation's.
        assert_eq!(run(none(), &[fork.clone(), turn("z", Some("low"), "never", "workspace-write"), applied("me", "a", "high", ro(), false)]), is("", "", ""));
        assert_eq!(run(none(), &[fork, applied("me", "a", "high", ro(), false), applied("me", "b", "high", ro(), false)]), is("b", "high", ""));
        // Nothing that could be another flag.
        assert_eq!(run(none(), &[ws(), turn("--yolo", Some("-x"), "on-request", "workspace-write")]), is("", "", ""));
    }

    #[test]
    fn gemini_changes_its_model_by_itself_and_its_mode_in_folders_it_does_not_trust() {
        let edge = "─".repeat(40);
        let screen = |mode: &str, model: &str, above: &str| format!("{above}\n{edge}\n {mode}\n{edge}\n >   Type your message\n{edge}\n sandbox      /model\n no sandbox   {model}");
        let (ask, edit, plan) = ("Shift+Tab to accept edits", "auto-accept edits Shift+Tab to plan", "plan Shift+Tab to manual");
        let run = |mode: Option<&str>, looks: &[String]| {
            let mut l = AgentLaunch { model: Some("pro".into()), permission_mode: mode.map(str::to_string), ..Default::default() };
            let mut w = of_kind("gemini", &l);
            for s in looks {
                for _ in 0..2 {
                    for c in w.screen(s) {
                        w.apply(&mut l, c);
                    }
                }
            }
            (l.model.unwrap(), l.permission_mode.unwrap_or_default())
        };
        let is = |m: &str, p: &str| (m.to_string(), p.to_string());
        let at = |mode: &str, model: &str| screen(mode, model, "");
        assert_eq!(run(Some("auto_edit"), &[at(ask, "pro")]), is("pro", "auto_edit"), "not trusted: it asks, whatever it was started with");
        assert_eq!(run(Some("auto_edit"), &[at(edit, "pro"), at(ask, "pro")]), is("pro", "default"));
        assert_eq!(run(None, &[at(ask, "pro"), at(plan, "pro"), at(ask, "pro")]), is("pro", ""));
        assert_eq!(run(None, &[at(ask, "pro"), at("YOLO Ctrl+Y", "pro")]), is("pro", ""));
        // The model: by command, in the dialog, by itself.
        assert_eq!(run(None, &[at(ask, "pro"), screen(ask, "flash", "ℹ Model set to flash")]), is("flash", ""));
        let dialog = "╭───╮\n│ Select Model\n│ Remember model for future sessions: false\n╰───╯".to_string();
        assert_eq!(run(None, &[at(ask, "pro"), dialog.clone(), at(ask, "Auto (Gemini 3)")]), is("auto-gemini-3", ""));
        assert_eq!(run(None, &[at(ask, "pro"), at(ask, "flash")]), is("pro", ""));
        assert_eq!(run(None, &[at(ask, "pro"), dialog, at(ask, "pro"), at(ask, "flash")]), is("pro", ""), "closed without a choice");
        // One look is not enough.
        let mut w = of_kind("gemini", &AgentLaunch::default());
        assert!(w.screen(&at(ask, "pro")).is_empty() && w.screen(&at(plan, "pro")).is_empty());
    }

    #[test]
    fn a_rename_replaces_a_name_the_start_would_put_back() {
        let title = |n: &str| json!({ "type": "custom-title", "customTitle": n });
        assert_eq!(after(AgentLaunch { name: Some("a".into()), ..Default::default() }, &[title("b\nc")]).name.as_deref(), Some("b c"));
        assert_eq!(after(AgentLaunch::default(), &[title("b")]).name, None);
    }

    #[test]
    fn missed_changes_are_read_from_where_it_stopped_or_from_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.jsonl");
        let at = |mut v: Value, t: &str| {
            v["timestamp"] = json!(t);
            format!("{v}\n")
        };
        let old = at(said("Ultracode on (this session only): x"), "2026-12-01T10:00:00.000Z") + "{\"type\":\"permission-mode\",\"permissionMode\":\"plan\"}\n";
        let new = at(said("Ultracode off. Effort stays max."), "2026-12-01T12:00:00.000Z") + "{\"type\":\"permission-mode\",\"permissionMode\":\"auto\"}\n{\"type\":\"custom-ti";
        std::fs::write(&p, format!("{old}{new}")).unwrap();
        let want = vec![Change::Ultracode(false), Change::PermissionMode("auto".into())];
        assert_eq!(missed(&p, From::Offset(old.len() as u64)).unwrap(), want);
        let noon = chrono::DateTime::parse_from_rfc3339("2026-12-01T11:00:00Z").unwrap().timestamp_millis();
        assert_eq!(missed(&p, From::Time(noon)).unwrap(), want);
        assert_eq!(missed(&p, From::Time(0)).unwrap().len(), 4);
        assert!(missed(&dir.path().join("none"), From::Time(0)).is_err());
    }
}
