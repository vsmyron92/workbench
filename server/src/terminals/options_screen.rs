//! Options that only the screen of a CLI shows (`options`): Gemini CLI keeps its approval mode and
//! model in memory, and what Aider writes of them goes into a file every session of the repository
//! shares. Texts and layout are those of Gemini CLI 0.61.0 and 0.74.1 (`StatusRow`, `InputPrompt`,
//! `Footer`, `ModelDialog`) and Aider 0.86.2 (`get_announcements`), from their source: neither was run.
//!
//! What a model writes is on the same screen, so nothing counts by its words alone: Gemini's have to be
//! in their place around the input box, Aider's under the command that asks for them.

use std::sync::LazyLock;

use regex::Regex;

/// The approval mode (`providers::GEMINI_MODES`) on the row above Gemini's input box:
///
/// ```text
/// ────────────────────────────────────────
///  auto-accept edits Shift+Tab to plan
/// ▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄
///  >   Type your message or @path/to/file
/// ```
///
/// `None` where it does not say: a dialog, the shell mode, its minimal view.
pub fn gemini_mode(visible: &str) -> Option<&'static str> {
    static MODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:(auto-accept edits|plan|YOLO) )?[^\s ]+(?: to (plan|manual|accept edits))?(?:\s{2}|$)").unwrap());
    let rows: Vec<&str> = visible.lines().map(str::trim).collect();
    let input = rows.iter().rposition(|r| *r == ">" || *r == "*" || r.starts_with("> ") || r.starts_with("* "))?;
    // A dialog below it has the input: this is an older box, or a picture of one.
    if rows[input + 1..].iter().any(|r| r.contains(['│', '╭'])) {
        return None;
    }
    let rule = |r: &str| r.chars().count() >= 10 && r.chars().all(|c| c == '─');
    let at = (input.saturating_sub(5).max(1)..input).rev().find(|i| rule(rows[i - 1]) && !rule(rows[*i]))?;
    let c = MODE.captures(rows[at])?;
    match (c.get(1).map(|m| m.as_str()), c.get(2).map(|m| m.as_str())) {
        (Some("auto-accept edits"), Some("plan" | "manual")) => Some("auto_edit"),
        (Some("plan"), Some("manual")) => Some("plan"),
        (Some("YOLO"), None) => Some("yolo"),
        (None, Some("accept edits")) => Some("default"),
        _ => None,
    }
}

/// The model in Gemini's footer, as `--model` takes it: the value under `/model`.
pub fn gemini_model(visible: &str) -> Option<String> {
    let rows: Vec<Vec<char>> = visible.lines().map(|l| l.chars().collect()).collect();
    let label: Vec<char> = "/model".chars().collect();
    let last = rows.len().checked_sub(2)?;
    let head = (last.saturating_sub(1)..=last).rev().find(|i| rows[*i].windows(label.len()).any(|w| w == label))?;
    let row = &rows[head];
    let at = row.windows(label.len()).position(|w| w == label)?;
    let gap = |r: &[char], i: usize| r.get(i).is_none_or(|c| *c == ' ');
    if (at > 1 && !(gap(row, at - 1) && gap(row, at - 2))) || !gap(row, at + label.len()) {
        return None;
    }
    let value = &rows[head + 1];
    if value.len() <= at || value[at] == ' ' || (at > 0 && value[at - 1] != ' ') {
        return None;
    }
    let text: String = value[at..].iter().collect();
    let text = text.split("  ").next().unwrap_or_default().trim();
    let id = match text {
        "Auto" => "auto",
        "Auto (Gemini 3)" => "auto-gemini-3",
        "Auto (Gemini 2.5)" => "auto-gemini-2.5",
        // Another name for people, or one cut short.
        t if t.contains([' ', '…']) || t.contains("...") => return None,
        t => t,
    };
    Some(id.to_string())
}

/// Whether Gemini shows its model dialog.
pub fn gemini_picks_model(visible: &str) -> bool {
    visible.contains("Select Model") && visible.contains("Remember model for future sessions")
}

/// The model of Gemini's last answer to `/model set <name>`.
pub fn gemini_model_set(visible: &str) -> Option<String> {
    visible.lines().rev().find_map(|l| l.trim().strip_prefix("ℹ Model set to ")).map(|m| m.trim_end_matches(" (persisted)").trim().to_string())
}

/// What an Aider command changed, as Aider says after it.
#[derive(Debug, Clone, PartialEq)]
pub enum Aider {
    /// `/model <name>`: the model, and the reasoning effort that is left.
    Model(String, Option<String>),
    /// `/reasoning-effort <level>`.
    Effort(Option<String>),
}

/// The changes on Aider's screen, in order: a `/model` or `/reasoning-effort` with a value, and below it
/// what Aider announces then:
///
/// ```text
/// > /model sonnet
/// Aider v0.86.2
/// Main model: anthropic/claude-sonnet-4-20250514 with diff edit format, reasoning high
/// Weak model: …
/// ```
pub fn aider(visible: &str) -> Vec<Aider> {
    static COMMAND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:[a-z][a-z -]*)?> /(\S+)(?:\s+(\S+))?").unwrap());
    static SAYS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:Main model|Model): (\S+) with \S+ edit format(?:,|$)").unwrap());
    static EFFORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r", reasoning ([^\s,]+)(?:,|$)").unwrap());
    const NEXT: [&str; 4] = ["Editor model:", "Weak model:", "Git repo:", "Repo-map:"];
    let rows: Vec<&str> = visible.lines().map(str::trim_end).collect();
    let mut out = vec![];
    for (i, row) in rows.iter().enumerate().skip(1) {
        if !(row.starts_with("Main model: ") || row.starts_with("Model: ")) || !rows[i - 1].starts_with("Aider v") {
            continue;
        }
        // On a narrow screen the line goes on below.
        let mut said = row.to_string();
        let mut whole = false;
        for more in rows[i + 1..].iter().take(3) {
            whole = NEXT.iter().any(|n| more.starts_with(n));
            if whole || more.is_empty() {
                break;
            }
            said.push(' ');
            said.push_str(more);
        }
        // Warnings about the model may come in between, another command not.
        let command = rows[..i].iter().rev().take(12).find_map(|r| COMMAND.captures(r));
        let (Some(model), Some(command), true) = (SAYS.captures(&said), command, whole) else { continue };
        let effort = EFFORT.captures(&said).map(|c| c[1].to_string());
        match (&command[1], command.get(2)) {
            ("model", Some(_)) => out.push(Aider::Model(model[1].to_string(), effort)),
            ("reasoning-effort", Some(_)) => out.push(Aider::Effort(effort)),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_with(mode: &str, mark: &str) -> String {
        let rule = "─".repeat(60);
        format!("✦ done\n\n                              ? for shortcuts\n{rule}\n {mode}\n{}\n {mark}   Type your message or @path/to/file\n{}\n workspace (/directory)       sandbox          /model\n ~/shop                       no sandbox       gemini-2.5-pro", "▄".repeat(60), "▀".repeat(60))
    }

    #[test]
    fn the_approval_mode_of_gemini_is_read_above_its_input_box() {
        for (row, mark, want) in [
            ("Shift+Tab to accept edits", ">", Some("default")),
            ("auto-accept edits Shift+Tab to plan", ">", Some("auto_edit")),
            ("auto-accept edits Shift+Tab to manual                     1 MCP server", ">", Some("auto_edit")),
            ("plan Shift+Tab to manual", ">", Some("plan")),
            ("YOLO Ctrl+Y", "*", Some("yolo")),
            ("YOLO Ctrl+Y      raw markdown mode", "*", Some("yolo")),
            ("shell mode enabled (esc to disable)", ">", None),
            ("plan to rename the parser", ">", None),
        ] {
            assert_eq!(gemini_mode(&box_with(row, mark)), want, "{row}");
        }
        // Without true colours the box has blank lines or a rule instead.
        let on = box_with("plan Shift+Tab to manual", ">");
        assert_eq!(gemini_mode(&on.replace(&"▄".repeat(60), &"─".repeat(60))), Some("plan"));
        assert_eq!(gemini_mode(&on.replace(&"▄".repeat(60), "")), Some("plan"));
        // What it answers looks like anything: only the last box counts, and none while a dialog has the input.
        let quoted = box_with("YOLO Ctrl+Y", "*");
        assert_eq!(gemini_mode(&format!("{quoted}\n{on}")), Some("plan"));
        assert_eq!(gemini_mode(&format!("{quoted}\n╭────╮\n│ ? Shell make\n│ 1. Allow once\n╰────╯")), None);
        assert_eq!(gemini_mode("auto-accept edits Shift+Tab to plan\n> hello"), None);
        assert_eq!(gemini_mode(""), None);
    }

    #[test]
    fn the_model_of_gemini_is_read_from_its_footer() {
        // From its own snapshots (`Footer.test.tsx.snap`).
        let wide = " workspace (/directory)                                               sandbox              /model               context\n ~/project/foo/bar/and/some/more/directories/to/make/it/long          no sandbox           gemini-pro          14% used";
        let narrow = " workspace (/directory)                    sandbox       /model        context\n ...me/more/directories/to/make/it/long    no sandbox    gemini-pro        14%";
        for s in [wide, narrow] {
            assert_eq!(gemini_model(s).as_deref(), Some("gemini-pro"));
            assert_eq!(gemini_model(&s.replace("gemini-pro  ", "Auto (Gemini 3)  ")).as_deref(), Some("auto-gemini-3"));
        }
        assert_eq!(gemini_model(&box_with("x", ">")).as_deref(), Some("gemini-2.5-pro"));
        assert_eq!(gemini_model(&narrow.replace("gemini-pro", "gemini-3…")), None, "cut short");
        assert_eq!(gemini_model(" sandbox\n no sandbox"), None);
        assert_eq!(gemini_model("see docs/model for more\n and then"), None);
        assert_eq!(gemini_model_set("ℹ Model set to a\n\nℹ Model set to gemini-2.5-flash (persisted)\n").as_deref(), Some("gemini-2.5-flash"));
    }

    #[test]
    fn aider_is_believed_below_the_command_that_changed_it() {
        let said = |cmd: &str, line: &str| format!("> {cmd}\nAider v0.86.2\n{line}\nWeak model: w\nGit repo: .git with 3 files\n\n> ");
        let model = |m: &str, e: Option<&str>| Aider::Model(m.into(), e.map(str::to_string));
        assert_eq!(aider(&said("/model sonnet", "Main model: anthropic/claude-sonnet-4-20250514 with diff edit format, infinite output")), [model("anthropic/claude-sonnet-4-20250514", None)]);
        assert_eq!(aider(&said("/model o3", "Main model: o3 with diff edit format, reasoning high, prompt cache")), [model("o3", Some("high"))]);
        assert_eq!(aider(&said("/reasoning-effort low", "Model: o3 with diff edit format, reasoning low").replace("> /", "architect> /")), [Aider::Effort(Some("low".into()))]);
        // Wrapped, and with a warning about the model before it.
        let narrow = said("/model o3", "Main model: o3 with diff edit format,\nreasoning high").replace("\nAider v", "\nWarning for o3: Unknown context window\n\nAider v");
        assert_eq!(aider(&narrow), [model("o3", Some("high"))]);
        // In order, and only what a command changed.
        let two = said("/model a", "Model: a with diff edit format") + &said("/model b", "Model: b with diff edit format").replacen("> ", "", 1);
        assert_eq!(aider(&two), [model("a", None), model("b", None)]);
        for nothing in [
            said("/model", "Model: a with diff edit format"),
            said("/chat-mode ask", "Model: a with ask edit format"),
            said("fix the /model page", "Model: a with diff edit format"),
            said("/model a", "Model: a is a good choice"),
            "Aider v0.86.2\nModel: a with diff edit format\nGit repo: none\n> ".to_string(),
            "> /model a\nModel: b with diff edit format\nGit repo: none".to_string(),
        ] {
            assert_eq!(aider(&nothing), [], "{nothing}");
        }
    }
}
