//! `workbench message`: how a session without Workbench's MCP tools messages other sessions
//! (`messages`). Like `workbench avatar` it takes its Workbench, its id and its token from the
//! session's environment; the token goes to this computer only, in a header.
//!
//! Exit status 0: done (the answer is on standard output). 1: refused, not answered or nothing
//! sent; the reason is on standard error.

use std::io::Read;
use std::time::Duration;

use clap::{Args, Subcommand};
use serde_json::Value;

use super::messages::MAX_MESSAGE;

pub const ABOUT: &str = "Message the project's other agent sessions: for CLIs that have no Workbench tools";

#[derive(Args, Debug)]
pub struct MessageArgs {
    #[command(subcommand)]
    pub action: MessageAction,
}

#[derive(Subcommand, Debug)]
pub enum MessageAction {
    /// List the sessions this one can message, as JSON.
    List,
    /// Send a message to a session.
    Send {
        /// Its terminal id, or its title.
        to: String,
        /// The message. Several words are joined with spaces; - reads standard input.
        #[arg(required = true)]
        text: Vec<String>,
        /// Get a message when that session is idle again.
        #[arg(long)]
        notify_when_idle: bool,
    },
}

/// The route and the token, from the session's environment.
fn session(url: Option<String>, terminal: Option<String>, token: Option<String>) -> Result<(String, String), String> {
    let missing = || "workbench message works inside a Workbench agent session: WORKBENCH_URL, WORKBENCH_TERMINAL_ID and WORKBENCH_AGENT_TOKEN are not all set here.".to_string();
    let (url, terminal, token) = (url.ok_or_else(missing)?, terminal.ok_or_else(missing)?, token.ok_or_else(missing)?);
    if !super::valid_id(&terminal) {
        return Err(missing());
    }
    let hostport = url.strip_prefix("http://").map(|h| h.trim_end_matches('/')).unwrap_or_default();
    let host = hostport.rsplit_once(':').map_or(hostport, |(h, _)| h);
    if !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        return Err("WORKBENCH_URL does not name this computer, and the session's token is sent nowhere else.".to_string());
    }
    Ok((format!("http://{hostport}/api/hooks/message/{terminal}"), token))
}

pub(super) async fn run(action: MessageAction, env: [Option<String>; 3], input: &mut (dyn Read + Send)) -> Result<String, String> {
    let [url, terminal, token] = env.map(|v| v.filter(|v| !v.is_empty()));
    let (route, token) = session(url, terminal, token)?;
    // The token never takes a detour through a proxy or a redirect.
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())?;
    let req = match action {
        MessageAction::List => http.get(&route),
        MessageAction::Send { to, text, notify_when_idle } => {
            let text = if text == ["-"] {
                let mut s = String::new();
                input.take(MAX_MESSAGE as u64 + 1).read_to_string(&mut s).map_err(|e| format!("cannot read the message from standard input: {e}"))?;
                s
            } else {
                text.join(" ")
            };
            let mut query = vec![("to", to)];
            if notify_when_idle {
                query.push(("notifyWhenIdle", "true".to_string()));
            }
            http.post(&route).query(&query).header("content-type", "text/plain; charset=utf-8").body(text)
        }
    };
    let r = req.bearer_auth(token).send().await.map_err(|e| if e.is_connect() { "cannot reach Workbench: is it running?" } else { "Workbench did not answer" }.to_string())?;
    let ok = r.status().is_success();
    let body = r.text().await.map_err(|_| "Workbench's answer could not be read".to_string())?;
    let v: Value = serde_json::from_str(&body).map_err(|_| "Workbench's answer could not be read".to_string())?;
    if !ok {
        return Err(v.pointer("/error/message").and_then(Value::as_str).unwrap_or("Workbench refused the message").to_string());
    }
    Ok(match v.get("note").and_then(Value::as_str) {
        Some(note) => note.to_string(),
        None => serde_json::to_string_pretty(&v).unwrap_or(body),
    })
}

pub fn cli(args: MessageArgs) -> anyhow::Result<()> {
    let env = ["WORKBENCH_URL", "WORKBENCH_TERMINAL_ID", "WORKBENCH_AGENT_TOKEN"].map(|n| std::env::var(n).ok());
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    match rt.block_on(run(args.action, env, &mut std::io::stdin())) {
        Ok(out) => println!("{out}"),
        Err(why) => {
            eprintln!("{why}");
            std::process::exit(1);
        }
    }
    Ok(())
}
