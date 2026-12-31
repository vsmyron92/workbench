# Working with agents

Workbench runs your agent CLIs as they are: real sessions in real terminals, with your
own accounts and your own settings. What it adds is everything around them.

## Start a session

The **Agents** column on the left opens on a prompt (Ctrl+Shift+A shows it as a dialog
from anywhere). Pick a provider, type a task (or nothing, for an interactive session) and
start. Sessions, shells and run output are tabs of that column; they follow the
**Agents** button left to right and wrap onto as many rows as they need. **+**, after the
last tab, starts another session or a shell, and closing a tab stops what runs in it (a
session stays in the history and can be resumed). The top bar of the agents window says
how many sessions are working or need you; click it to go to the next one that waits. Options: a name, the model, the
effort, the permission mode, Claude Code's Remote Control, and, when the project has a
running dev container, **Run in dev container**.

**Speak the prompt.** The microphone beside **Start session** takes the task by voice:
click it, say what you want, and the words appear in the prompt at the caret; click it
again to stop. Nothing starts until you press **Start session** (or Ctrl+Enter), so a
misheard word is fixed first, and typing in the prompt stops the listening. The speech
recognition is your browser's (Chrome, Edge and Safari have it, Firefox does not): the
audio goes to the browser's speech service, not to Workbench, and the browser asks for the
microphone the first time. It needs Workbench on `localhost` or over HTTPS (see
[Remote access](remote-access.md)); on plain HTTP the button tells you so. On a touch
screen one tap takes one sentence.

You also start sessions from where the work is:

- **Ask Agent About Selection** in the editor (Ctrl+Shift+A with a selection).
- **Ask agent to fix** on a failed GitLab job, a failed test in a pipeline, or a failed
  GitHub job; the prompt carries the log or the test's output.
- **Ask agent about this stop** in the debugger.
- **Ask agent** on a Workspace card.

A prompt goes to the project's most recently active session that can take it, or starts
a new one. Sessions survive a Workbench restart, and Claude Code's history lets you resume
earlier conversations.

## Permission requests

When a Claude Code session asks to run a command or edit a file, the request appears on
its card, its tab, as a toast, and on your phone, with **Allow**, **For session** and
**Deny**. The prompt in the terminal keeps working too; whichever answer comes first wins.
Only signed-in devices can answer: a session can never approve itself through Workbench.
`[agents] answer_permissions = false` turns this off; `permission_wait` sets how long a
request waits.

## Review Changes

Workbench's Local History records every file a Claude Code session writes, attributed to
that session. **Review Changes** (a session's menu) lists them: each file's version from
before the session against the file now, with **Revert File**, **Delete File** for files
it created, **Restore File** for files it deleted, and **Revert All**. Changes made by
other people since are flagged before you revert.

## What agents can do in Workbench

Claude Code and Codex sessions get Workbench's MCP server, with tools grouped by what
they touch. Every tool is confined to the session's own project, except the debugger's
(below).

| Tools | What they are for |
| --- | --- |
| `workbench_*` | Open a file, a diff, Markdown or a URL in your window; notify you; list sessions and read their output; start another session and write to it; propose a commit message; read changelists |
| `gitlab_*`, `github_*` | Pipelines and runs, job logs, failed tests, merge and pull requests with their diffs; comments, retries and new MRs/PRs |
| `confluence_*`, `jira_*` | Search, read and write pages, comments, attachments and labels; issues, transitions and boards |
| `workspace_*` | Create Workspace cards and add their steps: the way an agent hands you a report |
| `run_*`, `env_status` | Start and read run configurations; environment health |
| `code_*`, `debug_*`, `files_local_history` | Diagnostics and symbols from running language servers; driving the debugger (start, attach, step, evaluate, breakpoints) and reading its state; Local History |
| `data_*` | Fill the data viewer and read statistics back ([data viewer](data-viewer.md)) |
| `avatar_*` | Draw the session's own avatar, say a line, ask a question, play a gesture, read it back ([avatars](avatar.md)) |
| `devcontainer_status` | Whether the dev container runs |

An agent can hand a separate piece of work to **another agent session** (`workbench_start_session`:
any provider, a prompt, an optional name and folder, and optionally an avatar). The new session opens
as a tab beside yours and runs on its own, with its permission requests coming to you like any other.
It is held to what its starter may do: the same project and a folder inside it; the same CLI starts in
the permission mode the starter runs in; it never runs without asking (or Codex without its sandbox)
unless its starter already does; sessions started by sessions go two levels deep, and at most 8 of
them run in a project at once. Beyond that, the agent is told to ask you. A session that was started
**Restricted** (below) starts only restricted ones. With `avatar: true` the new session starts with a
live avatar, as with the composer's **Avatar** option; where **Settings › Avatar** says **When I give
them one** or **Off**, or you turned the starting session's own avatar off, that start is refused and
nothing is started.

### Messages between sessions

Sessions of a project can write to each other, whatever CLI and account they run on: Claude Code on any of
your accounts or on DeepSeek, Codex, Kimi Code, Gemini CLI, Aider. Ask for it in your own words ("tell the
Codex session the parser changed, and let me know what it says").

- **Claude Code and Codex** use the tool `workbench_send_message` (the other session's terminal id or title,
  the text, and `notifyWhenIdle` to hear when that session is done). Being a tool that changes something, it
  passes through the CLI's own permission prompt.
- **Kimi Code, Gemini CLI, Aider and custom CLIs** have no Workbench tools, so they run a command:
  `workbench message list` and `workbench message send <id or title> <text>` (`--notify-when-idle`; `-` reads
  the text from standard input). A message they receive names the command that answers it; to have one write
  first, tell it of the command. Codex in a dev container is told a `curl` form.

The message arrives as a prompt that says which session wrote it, that it is not from you, and how to answer.
It waits while the other session shows a dialog, is starting, or has text you typed and have not sent;
into any CLI but Claude Code it goes only between turns. Messages keep their order. One that cannot go in for
30 minutes, or whose session ends, is reported back to its sender. Waiting messages are lost when Workbench
restarts.

What a session may ask of another is what it may start: sessions of its own project only. One that asks
before it acts cannot write to one that does not (a dangerous permission mode, Codex without its sandbox),
except to answer it, and a **Restricted** session writes only to restricted ones. A session sends at most 30
messages in 10 minutes. A custom CLI's session can write but not be written to: Workbench cannot tell its
dialogs from its prompt. The text goes to the model provider of the session that receives it; set
`own_messages = true` on an account that should keep to itself
([More than one account](#more-than-one-account)).

Claude Code sessions also have messages of their own (`SendMessage` and `ListAgents`, by session name). These
reach every Claude Code session on this computer, in any project and started in a terminal too, whichever of
your Claude accounts it runs on. A session in another permission mode may hold such a message for its user.

**Restricted** (New session › options, Claude Code): the session starts with `claude --restricted`, for
a repository you do not trust: no shell or code-running tools, no web fetch, files confined to the
project, your own Claude settings files ignored, and no `bypassPermissions`. It stays restricted when
it restarts or moves to another account (an account of another CLI refuses it), and it starts only
restricted Claude Code sessions itself. Workbench's own tools still work for it (files, CI, Confluence…),
except `run_start`, which is refused as it is for a sandboxed Codex session: a run's command comes from
files of the repository. The debugger's tools are not confined for any session, restricted or not.

**Ultracode** (New session › options, Claude Code): Claude plans a workflow of subagents for each
substantive task instead of waiting to be asked, at whatever effort level the session runs at. It
uses far more tokens, so a usage limit comes sooner, and it needs dynamic workflows to be on for your
account and a model that takes `xhigh` effort (Claude Code leaves it off otherwise). Workbench turns
it on with `"ultracode": true` in the session's own settings, so the Effort choice is untouched, a
restart or a move to another Claude account keeps it, and the session's tab and card show an
**Ultracode** badge. Switch it in the session with `/effort ultracode` and `/effort ultracode off`; the
badge follows. A session never starts another one in ultracode: that is your choice for each
session.

**Options you change inside a session stay changed.** In a Claude Code session, effort, ultracode, the
model, the permission mode and the session's name are kept as you last left them, and a restart, a
restart of Workbench or of the computer, or a move to another account starts the session with those.
The limits:

- A permission mode changed with Shift+Tab is known from your next prompt on, or when the session ends
  regularly (not in a crash). So is a `/model` typed while a turn is running, but from then on only if
  the session was started without a model of its own.
- A mode that never asks (`bypassPermissions`) comes back only in a session you started with it.
- Remote Control and folders added with `/add-dir` in the session are not followed.
- On a model server of your own or a hosted API, the model stays the one the session was started with.
- In a dev container only ultracode and the permission mode are followed.
- An account on another service's API keeps its own model and effort when a session moves there, and
  after `/effort auto` a move starts with the effort configured for the new account.

The other CLIs:

- **Codex:** the model, the effort and the permission preset, also when the session moves to another
  account. **Full access** chosen inside the session comes back only if you started the session with it
  (**Bypass approvals and sandbox**). A permission profile of your own is not followed, nor is anything in a
  dev container.
- **Kimi Code** restores its model, effort, permission and plan mode itself, and a restart leaves them
  alone. A move to another account starts with the options of the first start, and so does a session in a dev
  container, where each start is a new one.
- **Gemini CLI:** the approval mode, and the model you pick with `/model`. Workbench reads both from Gemini's
  screen, so they are missed with its footer hidden or in its minimal view. **YOLO** comes back only if you
  started with it.
- **Aider:** the model and the reasoning effort, from `/model` and `/reasoning-effort`, read from its screen.

These four follow the CLIs' published source (Codex 0.157 and 0.180, Kimi Code 2.1 and 2.12, Gemini CLI 0.61
and 0.74, Aider 0.86); they were not tried with the CLIs themselves.

**Avatar** (New session › options, after Ultracode, every CLI): the session gets a live avatar, a
small animated character that it draws itself and that walks about the workspace window, says the
short version of what the session does aloud or as captions, asks you questions you answer by
click, typing or voice, and shows the session's state. Drawing the look takes about half a minute and a few
thousand tokens. A running session can be given one later (**Avatar: Give This Session an
Avatar** in the palette, or the avatar widget's menu in the status bar). By default a session may
also take one itself, the first time it uses one, and start another session with one;
**Settings › Avatar** can leave giving them to you (**When I give them one**) or switch them off.
You can turn any session's avatar off. The session's tab and card show an **Avatar** badge while
its avatar is on. See [Avatars](avatar.md).

Tools never deploy, never run destructive git operations, never start a language server,
never query a database, never update or restart Workbench and never answer a permission
request. Run configurations that deploy or release are refused to agents; you start them.
The debugger's tools are the exception to two rules: an agent may start, attach, step and
evaluate, and may name any project. What they start (the configuration's build step, a debug
server, gdb commands) runs on your computer outside the sandbox of an agent such as Codex, so
your agent's own permission prompts treat them as the writes they are
([security](security.md)).

## Skills

Skills are the instructions your agents load on demand. The **Skills** tool window shows
which ones each agent can use in the project, where each comes from and what the lot costs
every session, and offers a few optional skills that teach an agent to use Workbench's
tools. See [Agent skills](agent-skills.md).

## Workspace cards

A Workspace card is a deliverable with tabs: a report, a gallery of images, a PDF, a 3D
comparison, a Markdown note. Agents create them with the `workspace_*` tools; you see them
in the Workspace tool window, pinned or by freshness, and open them next to the code.

![A Workspace card: a release readiness report prepared by an agent](assets/workspace.png)

Reports are HTML files served sandboxed: they cannot read Workbench's cookies or storage,
reach the page around them, or call its API. Reports that link `../_shared/report.css`
and `../_shared/report.js` and set `data-wb-report="document"` on `<html>` get the
standard dark look and a click-to-zoom image lightbox. The **Hand work to an agent**
example in Home has prompts to try and a report template that uses all of it. A
repository with its own `workspace/workspace.json` (the same registry format) shows
those cards too.

**Charts and live dashboards.** Reports can draw charts with Chart.js, which Workbench serves
to them (`../_shared/chart.umd.js`, then `../_shared/report-charts.js` for the dark look and
a palette), so an agent needs no CDN. In a card of a project a report can also read live
data with `workbench.query`: the project's agent sessions, git branches and changes, recent
CI runs and data-viewer series. The first time a report asks, a strip above it says what it
wants to read and waits for **Allow**. It can only read, only this project, and never in
Home, the Sandbox or a card that comes from a repository; the pulse button in the toolbar
turns it off again. A report you allowed can send what it reads to other sites, so allow only
reports you trust. The Sandbox's **Dashboard** tab is a working example that shows sample
data until it is in a project.

**Pages on claude.ai.** Claude Code's own `Artifact` tool publishes a page to claude.ai,
private to your account until you share it. The permission request says so ("Permission to
publish out/ci.html to claude.ai"), and the session's tab and card show the link afterwards.
A Workspace card keeps the page inside Workbench; ask for a claude.ai page only when you
want to share it from there.

## Other agent CLIs

Codex, Kimi Code, Gemini CLI and Aider are presets: install one and it appears in the
composer. Any other CLI is a `[agents.providers.<name>]` entry with its `command`. Codex
sessions get the MCP tools and their state from Codex's own session log; Kimi Code, Gemini
CLI, Aider and custom CLIs run without the MCP tools (their MCP settings live in files
Workbench does not change) and show activity from their output; they drive an
[avatar](avatar.md) with the `workbench avatar` command on the host, or `curl` in a dev container
(as Codex does there), instead of its tools, and may ask you before they run it. Permission
requests answered from Workbench and Review Changes are Claude Code's.

## More than one account

A second subscription of Claude Code, Codex, Kimi Code or Gemini CLI is an **account**: the
same CLI with its own login, history and settings in a folder of its own. Aider has no login,
so its account is its own `.env` file of API keys. Manage them in **Settings → Agents →
Accounts** (or with the **Account** button beside the CLIs in the new session composer): a
name, a label and the folder, such as `~/.claude-work`. An account appears in the picker
beside the CLI as "Claude · Work", and its sessions carry that name. A new account holds no
login yet: press **Sign in** on its row (see below), or start a session with it, which shows
the CLI's own sign-in the first time.

Accounts may share a folder. Two that sign in with a login in one place are one login with settings
of their own (a model, an effort, a permission mode), and share their history; the form says so, and
such an account is no use as the other's fallback, since they reach the same usage limit. An account on
a hosted API or a model of your own has no login in its folder, so it may use the folder of another
account, the default `~/.claude` included.

Behind the form this is `[agents.providers.claude-work]` with `kind = "claude"` and
`env = { CLAUDE_CONFIG_DIR = "~/.claude-work" }`. The variable is `CODEX_HOME` for Codex,
`KIMI_CODE_HOME` for Kimi Code, `GEMINI_CLI_HOME` for Gemini CLI (the folder that holds its
`.gemini`) and `AIDER_ENV_FILE` for Aider. Model, effort and extra arguments can be set per
account in `config.toml`, which stays the place to edit by hand (Settings → Raw config).
Conversation history, Remote Control links and the live sessions listed on Home follow each
session's account. Workbench never reads or copies a login or a key. An Aider account's file
must exist before a session starts (Aider would otherwise run on the default keys without
saying so); Aider keeps its chat history in each repository, shared by all its accounts.

**Memory is shared.** Each CLI keeps its memory inside the account's folder, so a second account
would start with none. Workbench makes every account of a CLI use the default account's:

- **Claude Code**: sessions are pointed at `~/.claude/projects/<project>/memory` (the default
  account's memory for the same working directory) through `autoMemoryDirectory` in the session's
  `--settings`.
- **Codex**: the account's `memories` folder becomes a link to `~/.codex/memories`.
- **Gemini CLI**: the account's `.gemini/GEMINI.md`, where `save_memory` writes, becomes a link to
  `~/.gemini/GEMINI.md`. Gemini's private per-project notes stay with each account.
- **Kimi Code** (`AGENTS.md` is written by hand) and **Aider** (no memory) are left alone.

To share a memory other than the default account's, give the accounts the same `memory_dir`
(`~/shared-memory`) in `[agents.providers.<name>]`, or fill **Shared memory folder** in the account's
form. The folder is laid out like an account's folder: Claude Code's memory is
`<dir>/projects/<project>/memory`, Codex's `<dir>/memories`, Gemini CLI's `<dir>/.gemini/GEMINI.md`. The
default account can name it too (`[agents.providers.claude]`), and an account whose own folder it is
is left alone. A `memory_dir` wins over `own_memory`.

Set `own_memory = true` in `[agents.providers.<name>]` to give an account a memory of its own.
Memory the account already has is never replaced: a link is made only where its folder or file is
missing or empty. For Claude Code an `autoMemoryDirectory` in the account's own `settings.json` (or the
project's `.claude/settings.local.json`) wins, and so does `CLAUDE_COWORK_MEMORY_PATH_OVERRIDE` in
the account's `env`. Two sessions writing memory at once can overwrite each other. Sessions inside a
dev container keep the container's memory, and on Windows, where links need a privilege, Codex and
Gemini accounts keep their own.

**Claude Code's own messages reach the sessions of all accounts.** (For Codex and the others, see
[Messages between sessions](#messages-between-sessions).) Claude Code lists the sessions it can
message in the account's folder (`sessions`), so the sessions of a second account would not see the first
one's. When Workbench starts a session on an account, it makes that folder a link to the default account's
(`~/.claude/sessions`). From then on the sessions of every account, the ones you start in a terminal too,
find each other with `ListAgents` and reach each other with `SendMessage` as those of one account do, with
Claude Code's own rules: a session in another permission mode may hold a message for you. Only the list of
running sessions is shared, not logins, history or settings. A message is sent to the model of the account
that receives it, so for an account that should keep to itself (an employer's, a hosted API) set
`own_messages = true` in `[agents.providers.<name>]`: its sessions and the others' no longer list each
other from its next session on, and Workbench carries no messages between them either (this half works for
an account of any CLI, at once). A `sessions` folder that is a link of your own, or that holds anything but
Claude Code's session records, is left alone. Sessions inside a dev container, and accounts on Windows,
where links need a privilege, have Claude Code's own messages only within their account;
`workbench_send_message` reaches them all the same.

### Signing an account in

Each account of Claude Code, Codex, Kimi Code or Gemini CLI shows whether it is signed in, and a
**Sign in** button. The button runs the CLI's own login in a terminal tab ("Sign in · Claude · Work"),
with the account's folder in its environment: `claude auth login` or `codex login`; Gemini CLI and Kimi
Code are started as they are and ask by themselves. You finish it in your browser. Claude Code prints a
link and asks for the code the page gives you, so it also works when Workbench runs on another
computer; Codex's own login completes on the computer Workbench runs on, so from elsewhere use the
device-code login that `codex login --help` lists, in a terminal of that account. A second click while a sign-in is
open shows that tab; restarting it signs in the same account. The account's folder is made if it does
not exist yet.

The status ("Signed in · Claude subscription · max", "Signed out") is what the CLI says when asked
(`claude auth status`, `codex login status`) under the account's own folder, reused for a few seconds
and asked again when a sign-in ends. Gemini CLI and Kimi Code cannot say without a session, so they
show none. An account on a model of your own or an API key has no login to sign in to, and neither has
Aider. Workbench never reads a login file, a token or the email of the account: what leaves the server
is a yes or no, one of a few fixed words for how the account signs in, and the plan's short name. The
sign-in and the status are for a signed-in device; an agent's own credentials are refused.

## Local models

Claude Code, Codex and Aider can run on a model of your own: **Settings → Agents → Accounts → Add
local model** takes the server (Ollama, LM Studio, or any OpenAI- or Anthropic-compatible one such as
llama.cpp's `llama-server` or vLLM), its address and a model, and **Find models** lists what the server
serves. Sessions of that account talk only to your server: nothing of the vendor's login or API key is
passed on, and a session does not start at all if the server's setup is incomplete, instead of reaching
the vendor. Claude Code needs a server with the Anthropic Messages API (Ollama 0.14+, LM Studio 0.4.1+,
llama.cpp, vLLM, or a gateway); Codex needs `/v1/responses` (Ollama 0.13.4+, LM Studio 0.3.29+); Ollama
recommends a context of 64k or more for both. Local sessions have no Remote Control and no usage limits.

Set the model's **context window** (64k or more; Claude Code's own instructions and tools fill a small
one, and at 32k it compacted the conversation at once in a test) and give the server the same
(`OLLAMA_CONTEXT_LENGTH`; Ollama starts at 4096 and cuts off what does not fit).

**DeepSeek and other open models.** Any model your server serves can be named, so DeepSeek, Qwen,
GLM, Kimi, gpt-oss or Devstral run as long as the server can make **tool calls** with them, which an
agent needs (Aider does not). On Ollama that is a capability a model has or has not, shown by
`ollama show <model>`: from its source and third-party listings, `qwen3-coder`, `gpt-oss`, `glm-4.6`,
`kimi-k2`, `devstral` and `deepseek-v3.1`/`v3.2` have it, recent pulls of `deepseek-r1` do (small
ones work poorly for agents), `deepseek-v3` and `deepseek-coder-v2` do not. llama.cpp needs `--jinja`;
vLLM needs `--enable-auto-tool-choice` and a `--tool-call-parser` for the model (`deepseek_v3` for
DeepSeek), and a served model name without `/`. **Hosted** DeepSeek and other open-model services work with an API key: see "Hosted APIs" below.

```toml
[agents.providers.claude-local]
kind = "claude"
model = "qwen3-coder:30b"
env = { CLAUDE_CONFIG_DIR = "~/.claude-local" }   # its own sessions and history
local = { server = "ollama" }                     # url defaults to http://localhost:11434
```

## Usage limits and failover

Workbench shows how full each account is and, when one is at its limit, can use the next. It learns
the usage from what the CLIs report about themselves (Claude Code's status line, Codex's session log,
and the message a CLI prints when it refuses a turn); it asks no vendor and reads no login, except
for a hosted DeepSeek account that asked for its balance (`api.balance`, see "Hosted APIs"). Give an
account a `fallback` list, in Settings (**Edit**, or the built-in Claude Code row) or in `config.toml`:

```toml
[agents]
failover = "new"                  # "off", "new" (default) or "session"

[agents.providers.claude]         # the default login
fallback = ["claude-work", "claude-local"]
```

With `new`, a session you start (or an agent starts) skips an account that is at its limit and runs on
the first one of the list that is not, and says so. With `session`, a running session that hits its limit
also continues on the next account: a new session in the same folder, told what the old one was doing and
where its conversation is; the old one is left as it is. Without `session`, the toast of a session
that hit its limit offers **Continue on …**. If the CLIs' reports are wrong or not enough, mark an account
at its limit or usable by hand in its **Edit** dialog.

## Hosted APIs

An account can use a hosted model API with an API key instead of a subscription login: **Settings →
Agents → Accounts → Add… → A hosted API with an API key**. Pick the CLI, the service, the model as the
service names it, and the **secret** that holds the key.

| CLI | Services |
|---|---|
| Claude Code | DeepSeek, OpenRouter, Z.ai, Moonshot, Fireworks (all through their Anthropic-compatible endpoints), the Anthropic API, or any other service with the Anthropic Messages API |
| Codex | DeepSeek, the OpenAI API, or any service with the Responses API (`/v1/responses`) |
| Aider | DeepSeek, OpenRouter, the OpenAI API, the Anthropic API, or any OpenAI-compatible service |

The key is never in `config.toml`: `key` names an entry of `[secrets]`, which says where the key lives
(a file, an environment variable, the keyring, a command). The server reads it when a session starts,
passes it to the CLI in its environment (not on its command line), and masks it if the session prints it;
the browser only ever sees the secret's name. Your code and conversation go to that service, billed to the
key. If the key cannot be read, or the account's settings are incomplete, the session does not start (it
never falls back to the CLI's own login). A service that reports an exhausted balance moves new sessions
on to the next account, like a usage limit.

```toml
[secrets]
deepseek = { file = "~/.deepseek-key" }          # keep it private: chmod 600

[agents.providers.claude-deepseek]
kind = "claude"
model = "deepseek-flash[1m]"                      # as DeepSeek's documentation names it
env = { CLAUDE_CONFIG_DIR = "~/.claude-deepseek" }
api = { service = "deepseek", key = "deepseek", context = 1000000,
        helper_model = "deepseek-flash", subagent_model = "deepseek-flash",
        balance = true }
```

Service addresses are those the services document for Claude Code; change `url` if a service moves
them, and check the service's own page for its model names. An address must be `https://` (plain
`http://` only for this computer). With the Anthropic API Claude Code may ask once, in the terminal,
whether to use the key: answer Yes.

**DeepSeek.** Its V4 models take a 1M-token window (`deepseek-flash[1m]` in Claude Code; `deepseek-flash`
or `deepseek-v4-pro` in Codex). Set `context = 1000000`, and Workbench also tells Claude Code to
compact at 75% of it (`CLAUDE_CODE_AUTO_COMPACT_WINDOW`), as DeepSeek's own guide does. `helper_model`
and `subagent_model` let Claude Code's cheap helper and its sub-agents ask another model (DeepSeek's
guide runs them on Flash while the main agent may be Pro); without them every role asks `model`.
Claude Code's own names still work too: DeepSeek maps `opus` to Pro and `sonnet`/`haiku` to Flash.
Its Anthropic-compatible endpoint ignores `cache_control`, `budget_tokens` and
`disable_parallel_tool_use`, and refuses a named `tool_choice` in thinking mode; its automatic prefix
cache is on regardless, which is what the cache share below measures. `deepseek-v4-pro` takes no
images (`deepseek-flash` does); attaching one to a Pro session says the service will replace it with
"Unsupported Image" instead of failing quietly. Codex on DeepSeek gets its
Responses API, the key instead of a ChatGPT login, and DeepSeek's
standalone web search. Codex 0.164 or newer is needed; Workbench passes the provider, key, web
search and window, and leaves DeepSeek's model catalog (its long Codex instructions) to DeepSeek's
own setup script if you want it. This path is not run against the real service in Workbench's tests.
`balance = true` asks DeepSeek's read-only `GET /user/balance` once a minute
while Settings → Agents → Accounts is open: the account's balance is shown, and new sessions stop
while it is empty. That is the only vendor request Workbench makes; without it, usage comes only
from what the CLIs report.

A Claude Code session's transcript (and a Codex session's rollout) records its token usage, so
Workbench shows how much of the input came from the service's cache. For DeepSeek the cost is
estimated from those tokens at DeepSeek's own prices
(peak and off-peak, cache hit and miss — cache hits are about 2% of a miss), and Claude Code's own
cost estimate, priced for Anthropic's models, is not shown. The estimate ignores Chinese public
holidays, so a holiday is priced at the peak rate.

## Moving a conversation to another account

**Continue on another account…** in a session's menu (or the toast of a session that hit its limit, or
`failover = "session"`) starts a new session in the same folder on the account you pick. What it carries
depends on the two CLIs:

- **The same CLI** (Claude Code to another Claude Code account, Codex to Codex, also onto a local
  model): the conversation itself. Workbench copies the session's own file into the other account's
  folder and resumes it, so the model sees the whole history, tool calls included. No login is read or
  copied, only the conversation file.
- **A different CLI** (Claude Code or Codex to Codex, Aider, Kimi…): what was said, as text. The user's
  and the assistant's words and one line per tool call, without tool output, are written to a Markdown
  file the new session reads first (short conversations go in its prompt). The first turn and the most
  recent ones are kept when it is long. The conversation goes to that CLI's service, or stays on your
  network for a local model.
- **Otherwise** (Kimi, Gemini, Aider or a custom CLI as the source, or **Only a short note** chosen):
  a note on where the old session stopped.

The old session is left as it is. `[agents] transfer = "notes"` makes the note the default.

## On Windows

Windows support is in progress ([windows-port.md](windows-port.md)); this is how agents and
terminals behave there.

- Terminals run PowerShell 7 (`pwsh`) when it is installed, else Windows PowerShell. Set
  `[terminals] shell` in `config.toml` for another shell, such as Git Bash's `bash.exe`.
- Claude Code's native `claude.exe` in `%USERPROFILE%\.local\bin` (where its installer puts
  it) is used before the npm package's `claude.cmd`. CLIs installed with npm (Codex, Gemini
  CLI and others) start as `node` and their script, never through cmd.exe.
- A CLI that is a batch file of its own (`.bat` or `.cmd`, not an npm shim) gets its first
  prompt pasted instead of passed on the command line when the prompt holds
  `% ! ^ & | < > "` or a line break, which cmd.exe would read as its own. It does not start
  when another of its arguments or its own path holds one.
- A cmd.exe among an agent's processes (a batch-file CLI's own, or one the agent starts)
  never runs a program from the project folder by a bare name
  (`NoDefaultCurrentDirectoryInExePath`). A terminal's shell keeps Windows' usual lookup,
  since you type its commands.
- Killing or closing a terminal ends every process started in it, programs with windows
  included. Only a program that asks to leave the terminal's job keeps running, as the
  service that `workbench service install --enable` starts does.
