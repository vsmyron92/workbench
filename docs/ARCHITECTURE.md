# Workbench architecture

Workbench is an AI-centric developer workspace. Claude Code sessions sit at the center, and everything you or an agent needs to see is around them:
- code, diffs and git history;
- CI pipelines and merge requests;
- Confluence and Jira;
- the running local, staging and production apps.

The goal is to stop switching between CLion, Atlassian and GitLab tabs. It is a generalization of Mr. Mak Workspace (Windows, Tauri + Node) to any project, running on Linux first and usable remotely from a phone.

## Process model

```
browser (desktop app window via chrome --app, or a phone)
   │  HTTPS/HTTP, cookie auth, one events WebSocket + one WebSocket per open terminal
   ▼
workbench (single Rust binary, axum)
   ├─ serves the React SPA (embedded in release; read from web/dist in debug)
   ├─ REST  /api/**      ── feature slices
   ├─ WS    /api/events/ws   (server → UI events)
   ├─ WS    /api/terminals/{id}/ws   (PTY I/O)
   ├─ MCP   /mcp          (hosted Claude sessions drive Workbench: open files, read Confluence, CI logs…)
   ├─ hooks /api/hooks/** (Claude Code HTTP hooks → precise agent state, held permission requests)
   ├─ /sw.js, /manifest.webmanifest (installable app, Web Push to the browsers' push services)
   ├─ language servers (stdio) and debug adapters (DAP) per project, started only on the user's say-so
   └─ PTYs: claude, shells, run configurations, deploy/log commands, debuggees
```

Why Rust:
- It is one small, fast binary with no runtime to install.
- PTY fan-out, file watching, ripgrep-speed search and many concurrent HTTP integrations are all comfortable in tokio.
- Axum + React is a common, well-supported pairing.

Python would have been fine for I/O, but Rust is lower overhead and fits better.

**Remote control has two layers:**
1. **Workbench itself.** Bind it to a LAN or Tailscale address and pair devices. The phone UI is a separate `MobileShell`.
2. **Claude Code Remote Control.** Sessions can start with `--remote-control`. Their claude.ai link is shown per session, and `claude remote-control` servers can run per project.

**Local helpers always reach `http://127.0.0.1:<port>`** (`AppState::local_base_url`): agent hooks, the MCP URL in each session's settings, `WORKBENCH_URL`, git askpass and the rebase editor helper, the statusline helper, `workbench avatar` (which sends a session's token to a loopback URL only) and `workbench open`. When `server.bind` does not cover 127.0.0.1 (just a Tailscale or LAN address, `[::1]`, `127.0.0.2`), `main.rs` also listens on `127.0.0.1:<port>` with plain HTTP (`app::loopback_listen_addr`) and refuses to start if that port is taken.

## Repository layout

```
server/            Rust crate `workbench`
  src/main.rs        CLI: serve | open | url | askpass | git-editor | statusline | avatar | service | update (and the hidden avatar-draw: the process an avatar's picture is drawn in)
                     (and git/ssh's askpass call on Windows: WORKBENCH_HELPER=askpass <prompt>)
  src/bin/workbenchw.rs  Windows launcher behind `workbench service` (GUI subsystem; a stub elsewhere)
  src/app.rs         AppState + router assembly (core)
  src/auth.rs        token → device cookie, pairing, Host/Origin guard, agent tokens (core)
  src/config/        global config.toml + project model (layered TOML) (core)
  src/projects.rs    project registry (core)
  src/events.rs      event bus + /api/events/ws (core)
  src/secrets.rs     secret references → values (core)
  src/mcp.rs         MCP tool type + in-process REST dispatch (core)
  src/util/          atomic writes, path containment, process runs, ANSI strip, git helpers (core)
  src/util/os/       the operating-system layer: Unix and Windows bodies behind one interface (core)
  src/terminals/     SLICE terminals: PTYs, agents, hooks, history, remote control, permission requests
  src/files/         SLICE files: tree, read/write, watch, search, quick open, local history (history/)
  src/git/           SLICE git: CLion-style VCS, line staging, interactive rebase, changelists, shelf, bisect
  src/lsp/           SLICE lsp: language servers → Monaco (process manager, trust gate, URI mapping, editor socket)
  src/debug/         SLICE debug: Debug Adapter Protocol sessions, launch configurations, breakpoints, remote (embedded) targets
  src/data/          SLICE data: the data viewer: series (analog, digital, events), lane plots, I/Q plots (constellation, spectrum, waterfall, eye), followed capture files and SDR recordings, MCP data_* tools
  src/skills/        SLICE skills: which skills each agent CLI can load (folders, plugins, settings, the newest session's listing), what they cost, and Workbench's own optional skills (install, update, remove)
  src/avatar/        SLICE avatar: a session's live avatar: records and their files (store), the look validator (look: an SVG subset into a closed, typed tree),
                     pictures of a look for the session (preview: the stored look drawn as a PNG with resvg; draw: in a process of its own, `workbench avatar-draw`;
                     builtin: Workbench's built-in motion made from the stored look as the browser makes it),
                     one line of plain text (text), what a session may do (session) and what only devices do (device), device and hook routes,
                     MCP avatar_* tools, `workbench avatar` (cli), the brief and the guide (brief, guide*.md)
  src/browser/       SLICE browser: Workbench's browser: a headless Chrome on a pipe (chrome: finding it, its profiles, the sign-ins copy, the launch;
                     cdp: the DevTools protocol), its pages (tab: state, screencast, input, reading and acting; page.js: the reader injected into an
                     isolated world; keys), device routes and the page socket (routes), MCP browser_* tools (tools)
  src/gitlab/        SLICE gitlab: MRs, pipelines, jobs, envs, issues, registry
  src/github/        SLICE github: PRs, Actions runs/jobs/logs, issues, releases
  src/workspace/     SLICE workspace: Mr. Mak-style deliverable cards and Home examples, sandboxed report serving, trash
  src/forge.rs       core: GitLab/GitHub dispatch (commit_ci_status) for forge-agnostic features
  src/atlassian/     SLICE atlassian: Confluence + Jira
  src/apps/          SLICE apps: run configurations, environments, auto-detection
  src/db/            SLICE db: the Database tool window's PostgreSQL data sources, schema browsing, SQL consoles
  src/devcontainer/  SLICE devcontainer: devcontainer.json review, engines, terminals and runs inside, bridge listener
  src/platform/      SLICE platform: MCP server, remote access, settings, notifications, Web Push (push/), service install, updates (update/)
  src/spa.rs         core: the embedded SPA, its CSP, /sw.js and /manifest.webmanifest
  .cargo/config.toml Windows (MSVC) builds link the C runtime statically
web/               React 19 + TS + Vite 8
  public/            manifest.webmanifest, sw.js (service worker), icons/ (from scripts/icons.mjs)
  src/api/           fetch client, events socket, shared types, shared queries (core)
  src/shell/         desktop + mobile shells, dock, palette, dialogs, feature registry, the bridges features ask through (agentBridge.ts,
                     devcontainerBridge.ts, avatarBridge.ts) (core)
  src/ui/            shared components (core)
  src/theme/         tokens.css (design tokens), palette.ts (Monaco/xterm colours) (core)
  src/lib/           monacoSetup, languages.ts (file → Monaco language), vhdl.ts (grammar) (core)
  src/features/<slice>/   one folder per slice; index.ts exports a FeatureModule (features/avatar/: the always-loaded provider, widget and
                          commands, the overlay as a lazy chunk, lib/ for its pure modules)
docs/              this file
skills/            Workbench's own optional agent skills (text only), embedded in the binary: `skills/<name>/SKILL.md` and `references/`
                   (skills/workbench-avatar/: how a session draws, rigs and drives its avatar)
packaging/linux/   install.sh shipped in the Linux release archive
packaging/windows/ install.ps1 and CONPTY_NOTICE.md, shipped in the Windows release archive; workbench.ico (from web/scripts/icons.mjs) and workbench.manifest, embedded in the Windows executables
.github/workflows/ ci.yml (web and server build + tests, Linux and Windows), release.yml (tag → Linux archive, Windows zip when `RELEASE_WINDOWS` is set, + GitHub release)
```

**Ownership rule.** A slice owns `server/src/<slice>/**` and `web/src/features/<slice>/**`. Core files change only when the contract changes. `Cargo.toml` and `package.json` already list everything a slice is expected to need; adding a dependency is allowed but should be rare.

## Configuration

- `~/.config/workbench/config.toml` (`%APPDATA%\workbench\config.toml` on Windows) holds global settings (`config/global.rs`). It is written with detected defaults on first run.
  - It contains `[server]` (bind, allowed_hosts, public_url, tls), `[projects]` (roots, include, exclude), `[agents]` defaults (with `answer_permissions`, `permission_wait` and `failover`) and `[agents.providers.*]` (also `fallback`, `[agents.providers.<name>.local]` and `.api`) and `transfer`, `[terminals]` (`shell`: the argv of new shells; default `$SHELL -l`, on Windows PowerShell), `[gitlab]`, `[github]`, `[atlassian]`, `[notify]`, `[push]` (subject, extra_endpoint_hosts), `[update]` (`check`, `repo`, `api`: see "Updates"), `[avatar]` (`enabled`, default true; `sessions`, `asked` or `any`, default `any`: see "Avatar"), `[browser]` (`enabled`, default true; `signins`, `own` or `chrome`, default `own`; `chrome_profile`; `program`; `password_store`; `autofill`, default false; `agent_autofill`, `ask`, `always` or `never`, default `ask`: see "Browser"), `[lsp]` (`idle_minutes`, `[lsp.servers.*]`), `[debug]` (`default_adapter`, `[debug.adapters.*]`, `[debug.servers.*]`), `[devcontainer]` (docker, cli, engine), `extra_roots` and `[secrets]`.
  - Settings saves edit config.toml in place (`platform::config_edit`): comments and layout survive, for every section.
  - Settings saves apply at once. Edits made outside Workbench (an editor, a setup hint followed by hand) apply too: `platform::settings::watch_config` watches the config directory and applies a valid `config.toml` like a raw save (config swapped, secret cache cleared, projects reloaded, `settings.changed`). A file that does not parse or fails the hard checks is reported once (`ui.notify`) and the running config stays; the watcher never writes the file.
- **Project ids** are the directory name as a slug (`api`, then `api-2`… for another directory of that name) and are bound to the directory for good in `data_dir/project-ids.json` (canonical path → id). Everything keyed by an id belongs to that directory: the overlay `projects/<id>.toml` with its secrets, `data_dir/workspace/<id>`, terminals and agent sessions (`projectId`, hence their MCP confinement). Scan order (roots, then includes) only decides the id the first time a directory is seen; adding a root with a same-named repository or removing the first of two never moves an id, and a new directory never gets an id the file gives to another one, even one that is gone or excluded. A moved repository therefore gets a new id: rename its overlay to follow it.
- **Scratch files** (CLion's Scratches) are the hidden project `wb-scratches` (`projects::SCRATCH_ID`, a reserved id like `home` and `all`): the folder `data_dir/scratches`, with no detection or config layers. It is never listed (`ProjectRegistry::list`, so `/api/projects`, the switcher, pollers and settings see only real projects), but `get` / `require` and `find_by_path` reach it (and the file watchers, via `list_with_scratches`), so every `/api/projects/wb-scratches/files/**` route works: editor buffers, Local History, the HTTP Client (env files next to the scratches). `resolve_in_root` keeps them inside the folder, away from the data dir's token and sessions. The UI (files slice, `scratches.ts`, `scratchStore.ts`): the Files tool window's Scratches view (its notebook button; per browser; Locate follows the file shown), **New Scratch File…** (Ctrl+Alt+Shift+Insert: a language popup, then `scratch.<ext>`, `scratch_2.<ext>`… created with `etag: null` so it never overwrites), Show Scratch Files, and a Scratches group in Recent Files (Ctrl+E). No git queries are made for them.
- The project model (`config/project.rs`) merges three layers, lowest priority first:
  1. `apps::detect(root)`, which is never written to disk;
  2. `<repo>/.workbench.toml`, which can be committed and holds no secrets;
  3. `~/.config/workbench/projects/<id>.toml`, a machine-local overlay for hosts and secret references.
- `[[run]]`, `[[env]]`, `[[component]]`, `[[debug]]` (launch configurations) and `[[database]]` (data sources) entries merge by `name`; a later layer replaces the whole entry.
- **Repository config is untrusted.** Layers 1 and 2 come from repository content (a third-party clone, someone else's branch). `config::project::merge_layers` applies these rules before merging them, and every removal becomes a project warning:
  - `[secrets]` is ignored: secret references (`command`, `file`, `dotenv`…) are read only from the overlay and config.toml.
  - Secret *names* used by repository entries (env `auth.password`, `repo.gitlab.token`, `links.*.token`, `database.password` / `database.url`) resolve only against the overlay's `[secrets]`, never config.toml's (`Project::repo_secret_names`, enforced in `AppState::secret`).
  - `agent.env`, `agent.add_dirs` and any `agent.permission_mode` other than `manual`, `plan` or `dontAsk` are ignored.
  - Language servers, debug adapters and debug servers are commands: only config.toml defines them (`[lsp.servers.*]`, `[debug.adapters.*]`, `[debug.servers.*]`); a repository's `[[debug]]` launch configuration names an adapter (and, in `[debug.remote]`, a server) by id, never a command, and its `${secret:…}` env resolves only against the overlay. What a repository's `[debug.remote]` adds (server arguments, gdb commands, a `connect` address) runs only when the user starts that configuration, like `pre_launch`, and the Start view shows it first.
  - Nothing runs by itself: a service run's `status` (polled in the background) and an env health probe over ssh (`via_host`, unless its host is an overlay `[hosts]` entry) are dropped.
  - Repository config never reaches `[avatar]`: it is a section of config.toml alone (`GlobalConfig.avatar`), and no project layer has one, so a repository can neither switch avatars on nor give sessions one.
  - A token-less `links.confluence`/`links.jira` keeps its `site` only when it is the configured site or an `https://*.atlassian.net` site, so config.toml's Atlassian token never goes elsewhere.
  - A token-less `repo.gitlab` gets config.toml's `[gitlab]` token only when its base URL, **scheme included**, is the configured host (`gitlab::client::global_host_matches`), so an `http://` twin of an https host never receives it.
  - Commands that run on a click (runs, deploys, env logs and commands) stay: like any IDE's run configurations, the owner sees and starts them.
  - An overlay entry with the same name replaces the repository's entry, and with it these restrictions. `git::askpass` applies the same rules (`load_layers`).
- **Secrets:** config holds references only, e.g. `gitlab = { file = "~/.gitlab_token" }`, or `env`, `keyring`, `dotenv` or `command`.
  - Values are resolved in the backend (`AppState::secret(project, name)`).
  - They never go to the browser, never go into argv, and are never logged.
  - Text streamed to the UI can be passed through `secrets::redact`.
  - A machine overlay that does not parse is left out whole (a project warning). A secret missing for that reason answers with the overlay's error in one line (`Project::overlay_error`), not with advice to add it there.
- **Environment overrides:**
  - `WORKBENCH_CONFIG_DIR` and `WORKBENCH_DATA_DIR` isolate instances. Every test or dev run that is not the owner's real instance must set both.
  - `WORKBENCH_LOG` sets the tracing filter.

Data dir (`~/.local/share/workbench/`; on Windows `%LOCALAPPDATA%\workbench`, apart from the roaming config in `%APPDATA%`), all files mode 0600 (on Windows a protected DACL for the user and SYSTEM only, set at creation and passed on by the data dir to everything inside; `util::os::perm`):
- `token`: the master token.
- `auth.json`: device sessions, stored as SHA-256 hashes.
- `runtime.json`: pid and URL of the running server.
- `update.json`: the last look for a newer release (see "Updates"); `update/` holds a release's archive while it is being installed.
- `project-ids.json`: which directory each project id belongs to (see Configuration).
- `scratches/` (0700): scratch files (see "Scratch files").
- Slice state such as terminal metadata and screens (`terminals/`) also lives here, and `devcontainer/<id>.json`: dev container approvals (sha256 of approved plans), settings and the last start.
- `avatar/<terminal id>.json` (0600 in a 0700 directory, compact JSON): what a session's avatar keeps across restarts, `{version, on, via, name, designed, look, voice}`, and `unbriefed` (the session has yet to be told of it) and `unreadable` (the switch of its file could not be read) each only while it is true. A file that does not pass the validator is kept aside as `<terminal id>.json.corrupt` (its `on` still holds when it is JSON with a boolean `on`; otherwise the avatar is off until the user turns it on); both go with the terminal, and stay while a terminal that was not loaded at a start still has its `meta.json`. The transcript, the open question and the leases are memory only (see "Avatar").
- Third phase: `lsp/<id>.json` (code intelligence enabled for that directory), `debug/<project>.json` (breakpoints, watches) and `debug/adapter/` (the adapters' working directory), `push/vapid.json` and `push/subscriptions.json`, `local-history/<project>/` (index and zstd blobs), `git/changelists/<project>.json`, `data/<project>.json` (the data viewer's series definitions and plots; never samples), `git/shelf/<project>/`, `git/rebase/` (a running interactive rebase's staging), `workspace-trash/<scope>/`.

## Repositories of a project

A project is a directory, and it may hold **several git repositories**: a folder of services cloned side by side, a monorepo with a submodule, a root that is no repository itself. `projects/repos.rs` (core) models them.

- **`RepoEntry`**: `id`, `name`, `dir`, `remote`, `config` (what `[repo]` holds). The id is `.` for the repository the project root belongs to (the root may be a subfolder of it), else the working tree's directory relative to the root, `/`-separated (`services/api`). `Project.repos` lists them (`.` first); the **default repository** is the first one, so a project with a single repository behaves exactly as before. `GET /api/projects` lists them as `repos` (`{id, name, path, default, remote, gitlab, github}`; the summary's `gitlab`, `github` and `branch` are the default repository's), and `workbench_projects` names them to agents when there are several.
- **Where they come from**: `[[repository]]` entries (`path`, `name`, then the keys of `[repo]`: `remote`, `default_branch`, `[repository.gitlab]`, `[repository.github]`, `[repository.ci]`) in `.workbench.toml` or the machine overlay, merged by `path` field by field like `[repo]`; and a bounded search below the root (`find_nested`: three levels, symbolic links not followed, hidden, dependency and build folders skipped, no search inside a repository it found, linked worktrees are not repositories; off with `[project] nested_repos = false`). A `[[repository]]` path must stay inside the root (`..` and absolute paths are refused with a project warning) and must be the top of a repository. A folder under a projects root counts as a project when it holds a `.git` **or a `.workbench.toml`**, which lists a folder of repositories that is none itself; such a project has no `.` repository and its first nested one is the default.
- **Trust**: `[[repository]]` comes from repository content like `[repo]`. Its `gitlab.token` / `github.token` are secret *names* that resolve only against the machine overlay's `[secrets]` (`secret_names_not_replaced_by` covers them); the detected forge of a nested repository carries no token name.
- **Scope**: the git, GitLab and GitHub slices work on one repository at a time. Every route of `/api/projects/{pid}/git/**`, `/gitlab/**` and `/github/**` takes **`?repo=<id>`** (percent-encoded; absent or empty: the default repository); an unknown id answers `404 unknown_repo`. `ProjectRegistry::require_repo(pid, repo) -> Arc<Project>` is the one resolver: the returned `Project` is the project *seen through* that repository (`Project::scoped`): same `id`, `root`, secrets and warnings, but `remote`, `config.repo` and `repo_dir()` are the repository's, so `gitlab()`, `github()` and the forge clients need no other change. `Project::repo_id()`, `repo_dir()`, `scope_key()` and `nested_repo_dirs()` complete it.
- **Per-repository state** (changelists, shelves, running remote operations, forge caches and pollers, git write locks) is keyed by `scope_key(project_id, repo_id)`: the project id for `.` (existing data stays where it is), else `<id>@<repo id>` with every byte outside `[A-Za-z0-9._-]` as `~XX`.
- **Paths stay project-relative.** The git slice translates between a repository's own paths and the project's (`Repo.prefix` for a repository that contains the root, `Repo.base` for one below it), so every path a client sends or receives is relative to the project root, whichever repository it is in; the editor, diff panels and the files tree need no repository logic. A path that belongs to another repository than the one asked for is refused (`400`). `GET …/git/repos` lists the repositories with their branch and state; `GET …/git/status?repo=all` is the files-tree view: every repository's changed files in one `GitStatus` (see "Cross-slice data contracts").
- **Events** keep `projectId` = the project and add `repo` (the repository id) to `data` where a repository is meant (`git.changed`, `git.op`, `git.changelists`, `git.shelf`, `gitlab.*`, `github.*`), so a client refreshes the project's views and the one repository's.
- **Web**: git, GitLab and GitHub views address a repository by a **scope id** (`web/src/api/repos.ts`): the project id for the default repository, `<project id>::<repo id>` for another (project ids are slugs and never hold `:`). Query keys and panel params carry it, URL builders split it into `/api/projects/{pid}/…?repo=`, and anything that needs the real project (opening a file, asking an agent, run configurations) uses `splitScope(scope).projectId`. The active repository is chosen per project in the repository switcher (top bar and phone), stored in `wb.repo.v1`.
- **Git slice details.** `git::Repo` carries `id`, `scope` and `base` (a repository below the root: its top relative to the root; `prefix` is for one that contains the root) and translates paths both ways; `inner` lists the project's other repositories inside it, whose paths belong to them (a path of another repository is `400 bad_request`) and whose root entries, and the untracked/ignored directories above them, are not its changes. The routes take the selection through the `RepoSel` extractor, which `repo_for`, `mutate` and `mutate_waiting` require, so a handler that forgets it does not compile; background operations keep the resolved `Arc<Repo>`. Remote operations set `WORKBENCH_REPO_ID` for askpass.
- **Files slice.** A repository below the root is governed by its own ignore files, as in git: `IgnoreChecker::for_dir` stops at the nearest folder with a `.git`, and `gitignore::walk(start, nested)` (Go to File, Find in Files, TODO, the watcher's directories, Local History's new folders, `changed_since`) walks each nested working tree as a start of its own (`Project::nested_repo_dirs`) and leaves it out of the walk from the root, so a root `.gitignore` that lists the clones (`web/`) does not hide them. (The `ignore` crate still reads the ignore files above every start, so a root pattern such as `*.log` reaches into a clone's walk.) The watcher also watches each nested repository's git dirs (`NestedGit`): HEAD, index or refs moving there is `git.changed {repo}`.
- **Not repository-scoped**: files, search, terminals, agents, runs, environments, debugging, language servers and the Workspace belong to the project as a whole. A deploy's CI gate (`forge::commit_ci_status`) looks at the default repository. Git credentials (`git::askpass`) are answered for the GitLab hosts of the `[repo]` and every `[[repository]]` of the project.

## Security model

- **Host pinning:** requests are accepted only for `localhost` and loopback IP literals, the bind IP, `server.allowed_hosts` and the `public_url` host (`auth::host_accepted`, also used by Settings). A DNS name that merely starts with `127.` is not loopback. This defends against DNS rebinding.
- **Auth:**
  - `/api/**` and `/mcp` need a device cookie (`wb_session_<port>`, HttpOnly, SameSite=Strict) or `Authorization: Bearer <master token>`.
  - The login URL `/auth?token=…` swaps the token for a cookie and redirects.
  - Pairing uses `POST /api/auth/pair`, which gives a 10-minute one-time code redeemed at `/pair?code=…`.
  - `workbench open` (and the desktop launcher, `serve --open`) never put the master token on a browser's command line, where every local process could read it (`/proc/<pid>/cmdline`): it asks the running server for a one-time code (`POST /api/auth/pair {launch: true}` with the token in the `Authorization` header; only the master token mints launch codes) and opens `/pair?code=…`. `workbench url` still prints a token URL for the user to copy.
  - **A browser that signs in again keeps its session.** When `/auth` or `/pair` is opened with a live session cookie of this port (the launcher, clicked every day), the session stays (same id, name and push subscription; the cookie's lifetime is renewed) and gains a new device key in the fragment instead of a new session per launch. The session's earlier keys keep working (`DeviceSession.other_keys`, up to 8, least recently used dropped first; use is recorded at most once a minute), so the browser's open tabs stay signed in; the page keeps its stored key while it works (`settleDeviceKey`).
- **Device keys:** browsers send 127.0.0.1 cookies to *every* local port, so any other local server the browser talks to (a dev server, an app preview) receives the cookie.
  - A cookie alone therefore only reads (GET). Non-GET requests and WebSocket upgrades also need the session's device key: header `X-Workbench-Key`, or `?wbk=` on WebSocket URLs.
  - The key is handed over once at sign-in: `/auth` and `/pair` redirect to `/#wbk=<key>` (a URL fragment never reaches a server; the SPA stores it in its origin's `localStorage` and removes it from the URL), and `POST /api/auth/login` returns `{ok, key}`. Any page can open `/#wbk=junk`, so a handed-over key replaces a stored one only when the stored key no longer signs the browser in (`settleDeviceKey`, checked with `GET /api/auth/status` before the first request).
  - `api/client.ts` adds the key to every request and `wsUrl()`. `GET /api/auth/status` reports `authenticated` only with the key, so a browser without it (or a session from before device keys) signs in again.
- **Ending a session** (revoke in Settings, logout, 30-day expiry) also closes that device's open WebSockets with close code `4401`: socket loops select on `state.auth.watch(caller).ended()`. The SPA then shows the login screen.
- **CSRF:** cookie-authenticated non-GET requests and WebSocket upgrades must be same-origin (`Origin` host equals `Host`).
- **Content-Security-Policy** on the SPA document (`spa::CSP`): only the app's own scripts run; `object-src 'none'`, `frame-ancestors 'none'`.
- **Rendered Markdown is untrusted** (`ui/Markdown.tsx`). Raw HTML goes through `rehype-sanitize` with GitHub's schema: no scripts, iframes, event handlers, `style` or `javascript:` URLs, and ids and names from the document are prefixed `user-content-` so they cannot clobber the app's globals. Heading ids (`md-`) and alert classes are added after sanitizing. Mermaid diagrams render with `securityLevel: 'strict'`. The CSP is the second line: nothing inline can run.
- **Logs:** request spans carry the method and path only, never the query string (`/auth?token=…`, `?wbk=`).
- **Agent tokens:** `auth.issue_agent_token(terminal_id)` is put into a hosted session's environment (`WORKBENCH_AGENT_TOKEN`). It is valid only on `/api/hooks/**` and `/mcp`, whose handlers check it with `auth.agent_from_headers`.
  - A hosted session is confined to its own project over MCP. Tools resolve the project with `McpCtx::project_for`, which refuses a `projectId` naming another project; terminal tools show only what `McpCtx::may_see_project` allows. Only a caller that is not a session (the master token without `X-Workbench-Terminal`) may name any project. The one exception is the debug slice's agent tools (`debug_start`, `debug_attach`, `debug_restart`, `debug_evaluate`, `debug_control`, `debug_breakpoints`): the owner decided they take any `projectId` (default: the session's own).
- **Git credentials** (`git::askpass`): remote ops (fetch, pull, push, rebase) let git ask `workbench askpass`, which answers only for the GitLab hosts Workbench has a token for (the project's `[repo.gitlab]` and each `[[repository]]` GitLab section with a token of its own, the one of the repository the operation runs in first (`WORKBENCH_REPO_ID`), then `[gitlab]`; a token only ever answers the host that names it), only over https, and only when the prompt names that host unambiguously: git before its CVE-2024-50349 fix prints user names decoded, so `Password for 'https://gitlab.com/@evil.example': ` (user `gitlab.com/`) is refused. For those hosts the ops also empty git's credential helper list (`-c credential.https://<host>.helper=` for each, `askpass::reset_helpers_keys`), so no helper (Git Credential Manager, `store`, `cache`, a keychain) is asked for them or handed the token to store; other hosts keep the user's helpers.
- **Paths:** every client path goes through `util::paths::resolve_in_root`, or through `resolve_absolute_in` for extra roots. These reject `..` escapes and symlinks leaving the root.
  - Whether a string is an absolute path, and the Windows rules, live in `util::os::path`. On Windows client paths use `/` only (a `\` could slip past checks that split on `/`), and names that alias another file or a device are refused (`:`, device names like `NUL` or `com1.txt`, a trailing dot or space, 8.3 short names like `GIT~1`); roots compare without regard to ASCII case; UNC roots (`\\server\share`, `\\wsl$`, also spelled `\\?\UNC\…` or `\??\UNC\…`) are refused: adding one as a project answers `unsupported_platform` (`networkRoots`), so does a path that resolves to one (a mapped network drive), and config.toml entries naming one are skipped at reload before anything opens them. Canonical paths drop `\\?\` wherever a plain path names the same file and have an uppercase drive letter; comparisons take `\\?\C:\` for `C:\`. Linux keeps its rules: a `\` is part of a name, in the paths clients send and in the relative paths the server answers with, which `os::path::to_slash` writes with `/` on Windows only (`util::paths::relative_to`, listings, search, quick open, the watcher).
  - **Links to other computers are never followed** (Windows): opening a link to `\\host\share` signs in to that host with the user's credentials, and repositories can hold such links. `os::path::canonicalize` resolves links one at a time, reading each target before following it, and refuses UNC, device and NT targets (`is_refused_link`: `resolve_in_root` answers 403, a listing shows a broken link); `os::path::leaves_machine` / `leaves_machine_below` check a path before Workbench opens it by itself (detection, `.workbench.toml`, ignore files and walks, the watcher, run and debug configurations, the project's MCP files, the projects under a root). Linux follows links as before.
- **PTY input is code execution.** Every authenticated device is fully trusted, so remote exposure requires pairing and should use TLS (a proxy such as `tailscale serve` or Caddy, or `[server.tls]`).
- **Dev containers:** a `devcontainer.json` (with its Dockerfile and compose files) is repository content that runs code on the host's Docker. Nothing builds or starts without the user's approval of the exact plan (a sha256 the server checks); agents can only read the status. The bridge listener on a container network's gateway serves only `/api/hooks/**` and `/mcp`, only with agent tokens. See "Dev containers".
- **Docker (Services)** is root on this computer: `/api/docker/**` acts only for devices (agent tokens are not valid there; in-process callers get 403 on every route that changes something or opens a terminal). Details and `inspect` mask values of secret-looking names (`*PASSWORD*`, `*TOKEN*`, `*_KEY`, `*SECRET*`…), passwords in URLs, and those inside JSON labels (`devcontainer.metadata`'s `remoteEnv`).
- **Databases** (`/api/projects/{pid}/db/**`): a console runs what the user types with the database user's rights, so everything but the list refuses in-process callers (agents over MCP get 403; agent tokens are not valid there at all). Credentials are secret names resolved in the backend; the list shows the names, never values; a password typed into the browser is refused. Connection errors are redacted of the secrets used.
- **Language servers, debug adapters and debug servers** run project code. Their commands come only from config.toml; a project's servers start only after the user enabled code intelligence for that directory (`data_dir/lsp/<id>.json`), a debug session only on a click; debug adapters start in `data_dir/debug/adapter` so a repository's modules cannot shadow the adapter's (debugpy). Every write route of both slices refuses in-process callers: agents (MCP) read diagnostics and symbols (`code_*`), and never enable code intelligence. The debugger has tools of its own for agents (`debug_start`, `debug_attach`, `debug_restart`, `debug_evaluate`, `debug_control`, `debug_breakpoints`, beside the read-only `debug_state`): the owner decided they start, step and evaluate with no opt-in, so what holds them is the agent's own permission prompts (the tools are `mutating`) and the Activity view. See "Code intelligence" and "Debugger" (*Agents*).
- **The data viewer** (`/api/projects/{pid}/data/**`) holds measurements, which are numbers, levels and short notes: filling it and making plots is what agents are for, so nothing there is refused to an in-process caller (MCP `data_*` tools, confined to the session's project like every project tool). What it can reach is bounded: `data_follow` reads only files inside the project by the rules of every agent file read (no hidden or key-like files, nothing `sensitive`, symbolic links resolved and checked first; Windows' network paths are refused like everywhere), text from files is cut to one short line, and memory is capped (per series, per request, and 30 million samples across projects). A script posts with `POST /api/hooks/data/{terminalId}/append`, which accepts only that terminal's own agent token (or the master token): the project is the terminal's, so a token never writes into another project; agent tokens remain invalid on the rest of `/api`. See "Data viewer".
- **Report live data** (`workbench.query`, 0.20.0) is read-only, per card and by the user's choice: a sandboxed report asks the framing SPA page, which answers a fixed list of
  reads of the card's own project after the user allowed that card (never a repository's card, never outside a project), with checked parameters, field-by-field
  answers and size and rate bounds. A report that is allowed can still send what it reads away by navigating (see "Workspace"). Pages an agent publishes to claude.ai
  with Claude Code's `Artifact` tool are named in the permission request as leaving the computer; Workbench only keeps the link (see "Pages published to claude.ai").
- **Skills** (`/api/projects/{pid}/skills/**`, `/api/skills/**`) are instructions an agent follows, so the overview reads and never runs: `SKILL.md` and file names are read (text capped at 256 KB, only plain files are opened, folder walks and skill counts are bounded), nothing in a skill is executed, a skill of content someone else wrote (a repository, a plugin, claude.ai's sync: `Root.boundary`) whose file resolves outside it (a link to a private file) is listed with the `link_out` warning and never read (`Located.readable`; the detail and file routes refuse it), while a personal skill may link anywhere, and the client never names a path: a skill is found by an id the scan made and a file by a name inside its folder (`resolve_in_root`: `..` and links that leave the folder are refused). Repository skills are untrusted text, rendered like any repository Markdown. Installing and removing Workbench's own skills (`POST /api/skills/install|remove`) refuses in-process callers (403: agents have no tool for it, and no agent token is valid under `/api`); the folders written are the accounts' own (`<account folder>/skills/<name>/`, from config, never from the request); only files Workbench wrote (listed with their SHA-256 in the folder's `.workbench-skill.json`) are replaced or removed, an edited skill needs `force`, and a folder without Workbench's marker is never touched, not even with `force`. The marker is data on the user's disk that anything able to write there could have written, so it is trusted only after every path it lists resolves inside the skill's folder (`trusted_marker`: an absolute path, a `..`, or a link that leaves the folder makes the folder `foreign`, and nothing is read, replaced or deleted through it); writes into an existing folder resolve their paths the same way. Only a skill directly in the skills folder of a Claude Code or Codex account can be labelled Workbench's, and only a skill of the bundle whose marker holds up (a repository could forge the marker). A repository that is the home folder is no boundary for a project inside it: its links must stay inside the project. See "Agent skills".
- **Permission requests** of Claude Code sessions are answered only by signed-in devices (`POST /api/agents/{id}/permission`: agent tokens 401, the master token and in-process calls 403), so a session never approves itself through Workbench. One-tap Allow (the attention toast, a push notification) is offered only for a request shown whole: `pendingPermission.complete` and at most 300 characters on 4 lines. See "Approvals".
- **Web Push** posts to a browser-supplied endpoint: an SSRF boundary. Only the browsers' push services (FCM, Mozilla, Apple, WNS) and `[push] extra_endpoint_hosts` are accepted, https on the default port, no IP literals, no redirects; payloads carry titles and short summaries only. The service worker answers Allow / Deny with the device key it keeps in IndexedDB (as exposed as the page's `localStorage` copy). See "Phone app and push".
- **Voice input** uses the browser's own speech recognition: the microphone permission is the browser's, Workbench receives no audio and has no endpoint for it, and a transcript is only text in the new-session prompt until the user starts the session, so a misheard word never reaches an agent by itself. See "Voice input" under TypeScript.
- **Avatars** (`/api/avatar/**`, `/api/hooks/avatar/**`, MCP `avatar_*`) show and say what a session writes, so all of it is untrusted, and a session acts on nothing but its own avatar. See "Avatar".
  - **Who may do what.** A tool takes no terminal id: it acts on the calling session's avatar (`McpCtx::terminal_id`), and a caller that is not a running agent session gets 400. A hook route accepts only the agent token of the terminal in its path; another session's token and the master token get 401 there. What answers for the user (a reply, dismissing a question, turning an avatar on or off, resetting its look, claiming a line and reporting what became of it) is a POST under `/api/avatar/{terminalId}` for signed-in devices only (`Caller::Device`, so also the device key and the same origin): the master token, a file a session could read, and in-process calls get 403, agent tokens 401. The two GETs only read. With `[avatar] sessions = "any"` (the default) a session gets an avatar with its first design, say, ask or act call and may start another session with one (`workbench_start_session` `avatar`); with `sessions = "asked"` only the user gives one to a session that has none (the Avatar option, or "give" from a device; avatars sessions have already stay until the user turns each off), and a session that asks to start another with one gets 409, as does a session whose own avatar the user turned off. That refusal concerns the `avatar` argument only: under `any` a session started without it may still take one itself. The master token is the user's own: `POST /api/agents` with it and `avatar: true` starts a session with one, as the composer does. A session never turns on one the user turned off.
  - **What a session sends is bounded and masked.** Its artwork never reaches a browser as markup: the server parses it into a closed, typed tree and stores and sends only that, and the browser checks the tree again and builds elements from literal tables. The pictures a session asks for of its own avatar are drawn from the stored tree, read again as untrusted data: the SVG the renderer reads is written from its own tables and nothing outside the look is resolved (no files, images or network). The server never renders: each picture is drawn in a process of its own (`workbench avatar-draw`) that limits its own memory and processor time, is killed after a few seconds and with a caller that goes away, so whatever a look does to the renderer loses one picture. A design call draws the new look there before it stores it, and refuses one that cannot be drawn at rest or would cost more than a picture may at the costliest moment its motion moves it to. Two pictures are drawn at a time for all sessions, one per session, and none for an avatar the user turned off. Every text (a name, a line, a question, a choice, SVG `text`) is one line of plain text with the session's secrets masked (`text::plain` with `Terminals::redact_text`). A refusal that quotes what the session sent masks the quote before it is cut, a refused design that holds a secret is answered from a masked copy of the call (`look::apply_masked`), and the platform masks the error of a failed MCP call in the Activity view and `mcp.call` as it masks the argument summary. Every size, count, rate and wait has a named limit, refused attempts count, and a hook body (256 KiB at most) is parsed only after the token and the rate were checked. The session's identity around its words is Workbench's (provider icon, tab title, project); the agent's own name only follows it, in quotation marks, and a notification of a question nobody saw has Workbench's own title.
  - **What reaches a session.** Nothing under the hook routes puts text into one. A reply pastes a fixed frame, the question's id and the user's own words or the choice that was clicked, never the question or other text the session wrote, through `POST /api/agents/ask` (refused while the session shows a dialog or is starting; the Enter is withheld when a dialog opened during the paste; the echo of what Workbench typed there is not taken for a dialog, one beside it is). Telling a running session of its avatar (given or turned on from a device, or once it is idle when it was not told yet) pastes Workbench's fixed brief; turning an avatar off pastes nothing. The avatar never shows Allow or Deny: while its session needs a permission or an answer, `say` and `ask` answer 409 and the bubble offers to open the session.
  - **Voice is the browser's.** Workbench sends and receives no audio and has no speech endpoint. A line is said aloud only after the user chose voice in that browser with a click, with an online voice (which sends the line to the browser maker's speech service) only after the user allowed online voices, and never while a dictation is live. A dictated reply is text until the user sends it. Hidden means silent: a browser that hides its avatars shows no figure or caption and says nothing, and its visible tabs report the lines `hidden`.
- **Workbench's browser** (`/api/browser/**`, MCP `browser_*`) holds sign-ins: its own profile, or a copy of a Chrome profile's cookies when the user chose `signins = "chrome"`. See "Browser".
  - Chrome is driven over a pipe (`--remote-debugging-pipe`, fds 3 and 4), never a debugging port, so no other local process can drive a browser that holds the user's sign-ins. It runs headless, with Workbench's environment variables and the Claude session's taken out (`util::proc::clean_env`), in its own process group that dies with Workbench, and its stderr goes to a 0600 log.
  - **Workbench itself is out of its reach**, because the browser's cookies for 127.0.0.1 would be a device session: `check_url` refuses Workbench's port and public host before a page loads (403); every page's `Fetch` patterns fail requests to that port and host inside the browser (a link, a redirect, a script's fetch: `BlockedByClient`); at each start the browser's data for Workbench's origins is cleared and `wb_session_*`/`wb_preview_*` cookies are deleted. Only http(s) and `about:blank` open; `javascript:`, `file:`, `data:`, `chrome:` and URLs with user info are refused. Downloads are denied.
  - The routes are devices' only (in-process callers 403; agent tokens are not valid under `/api`). Agents use the tools: a session sees and uses only its own project's pages (`may_see_project`), and `browser_act` is `mutating`, since a click acts with the user's accounts. What a page shows is untrusted text to an agent, like any web content.
  - **The Chrome copy** (`signins = "chrome"`): at each start the profile's sign-in files (cookies, local storage, IndexedDB up to 256 MB, preferences, `Local State`) are copied into `data_dir/browser/chrome-copy` (0700), which is deleted when the browser stops. Nothing is written back to the user's Chrome, and no cookie value is read or logged by Workbench. Chrome 136+ refuses a debugger on the user's own profile folder, so a copy is the only way.
  - **Filling from Chrome** (`autofill = true`, off by default; `autofill.rs`). Saved passwords are decrypted one at a time on the server, only to fill a page, held in `Zeroizing` buffers, and handed to Chrome as a `Runtime.callFunctionOn` argument in the isolated world: never in a URL, argv, a log, an error text, a REST answer, a socket message or a tool result. The keyring secret is read from Secret Service and never unlocked by Workbench. The page's origin is checked inside the same call that sets the values (a page that navigated meanwhile gets nothing), and a login fills only a page of its own site (host, port, and the scheme or http → https). In the page, a filled password field is masked even when its type turns to text, copy, cut and drag are refused in it, and `describe`/`selection` give `••••` and nothing. The device routes list usernames and address labels, never a password or an address's fields. Agents (`browser_fill`, `mutating`) fill only the page's own site's logins, and, by default (`agent_autofill = "ask"`), only after the user allowed it on a card over that page and chose the login; refusing tells the agent not to ask again. One request per page at a time; it times out after 2 minutes, and closing the page ends it.
- **Updates** replace the program Workbench runs from, so only config.toml (or the release build itself) says where releases come from, never a repository's config; the source is https (plain http only for this computer), no token is sent, and redirects go to https only. Nothing is installed without a click or `workbench update`: `POST /api/platform/update/install` and `POST /api/platform/restart` refuse in-process callers (agents over MCP get 403; agent tokens are not valid under `/api`), and there is no MCP tool for either. A download is installed only when its SHA-256 matches the release's checksum file (and GitHub's own digest when the API gives one), the archive holds the program as a regular file, and that program reports the release's version when run. The checksum comes from the same release as the archive: it catches a damaged download; TLS to the release host is what vouches for the publisher (releases are not signed). See "Updates".
- **Environment hygiene:** child processes never inherit the Claude session variables of whatever started Workbench (`util::proc::SESSION_ENV_VARS`).
- **Remote services:** never echo upstream error bodies that could contain credentials. Build URLs without userinfo.

## Contracts

### Rust

| Item | Owner | Used by |
|---|---|---|
| `Terminals::{spawn, spawn_redacted, respawn_redacted, info, list, kill, write, send_text, subscribe_output, exit_watch, screen_text}` and `SpawnSpec`, `TerminalInfo`, `AgentInfo`, `ExitInfo` | terminals | apps (runs, deploy/logs), platform (MCP), git (optional), debug (pre-launch commands, `runInTerminal` debuggees) |
| `terminals::{PendingPermission, permission_wait_secs}`, `AgentInfo.pending_permission` (the request a session waits on; `complete` and `detail` decide one-tap Allow) | terminals | platform (push: Allow / Deny, the push TTL) |
| `terminals::in_container(&TerminalInfo)`, `terminals::PASTED_NOT_SENT` (the refusal of `POST /api/agents/ask` whose text went in and whose Enter was withheld) | terminals | files (local history: a dev-container agent's paths), avatar (how a session drives its avatar, the form of its brief and guide; a brief left in the input box counts as told, and a reply left there as delivered, `inBox`) |
| `terminals::{valid_id, on_disk}` (whether a string has the form of a terminal id; whether a terminal's `meta.json` is on disk, true also when that cannot be told) | terminals | avatar (a stored file is named only by a valid id; the file of a terminal that was not loaded at a start is kept while it is on disk), devcontainer (`valid_id`: a wrapped terminal's pid file) |
| `Terminals::redact_text(terminal_id, text)` (the session's secret values and what looks like a credential masked, as permission details are; it answers from `text` alone, an unknown terminal's text unchanged) | terminals | avatar (every text a session sends, every quote of it in a refusal, a reply as it is stored and broadcast), platform (the Activity summary and error of a session's MCP call, `mcp.call.summary` and `mcp.call.error`) |
| `avatar::{enabled, sessions, active, carried, conversation_started, room_at_start, no_room_at_start, via_for, session_brief}`, `Sessions` (`Asked`, `Any`), `Brief`, `BriefVariant` (`First`, `Moved`, `Again`, `Given`), `Carried {on, designed}`, `Via`, `PREALLOWED`, `BRIEF_MARK`, `BRIEF_TAGS`, `avatar::session::{SWITCHED_OFF, NOT_YOURS_TO_GIVE, NOT_WITH_YOURS_OFF}`. `active`, `carried`, `conversation_started` and `room_at_start` may read the stored avatars, which asks the terminals slice for terminal infos: never call them with a terminal's record lock held; `active` (asked at a restart) holds room for a session back from History, or puts its avatar away when there is none, and `room_at_start` holds room for the new terminal | avatar | terminals (`room_at_start` before the brief and `meta.avatar` of a start with the option or a carried avatar: without room no brief, no option, no `meta.movedFrom`, and the answer's `meta.noAvatar` (`no_room_at_start`, never stored), which `workbench_start_session` answers as `avatar`; the Avatar option, refused with `SWITCHED_OFF` while avatars are off; `workbench_start_session`'s `avatar` (400 for a value that is neither true nor false), refused with `NOT_YOURS_TO_GIVE` (409) while avatars are on and `sessions` is not `Any`, and with `NOT_WITH_YOURS_OFF` (409) when `carried` of the caller says its own avatar is off; `supports.avatar`, `avatarVia`, `avatarViaContainer` in the defaults; the brief joined into a first prompt, or `meta.avatarBrief: "later"` for a first prompt that is a command, and cut from titles and History rows; Claude Code's `permissions.allow`; the brief of a moved or restarted session, asked on a blocking thread; `conversation_started(state, terminal_id, told)` whenever a restart starts a new conversation; failover keeps the option) |
| `terminals::agent_accounts(&AgentsConfig) -> Vec<AgentAccount>` (id, kind, label, enabled, `installed`: a PATH lookup, the configured folder, whether it gets MCP tools), `terminals::claude_project_dir(claude_dir, cwd)` | terminals | skills (the accounts whose folders are read; where Claude Code keeps a project's transcripts) |
| `files::history::agent_hook(state, terminal_id, payload)` (every Claude hook payload: Write/Edit attribution) | files | terminals (hook route) |
| `files::history::auto_label(state, pid, text)` ("Before git checkout main", best effort) | files | git (before every operation that rewrites the working tree) |
| `apps::runs::{start, needs_confirmation, resolve_cwd, RunState}`, `apps::expand::{run_env, base_vars, placeholders, shell_quote}` | apps | debug (a launch configuration's `pre_launch` run and its variables) |
| `apps::detect::venv_python(root, Dialect)` (the project's virtualenv interpreter, relative to its root, in that dialect's form) | apps | debug (derived Python launches, with `Dialect::HOST`) |
| `Terminals::sandboxed_agent(state, terminal_id) -> Option<String>` (the calling session runs its commands in its CLI's sandbox) | terminals | apps (`run_start` refuses such sessions) |
| `forge::commit_ci_status(state, project, sha)`, `forge::forge_of(project)` | core | apps (deploy gate), CI widgets |
| `gitlab::commit_ci_status(state, project, sha)`, `github::commit_ci_status(state, project, sha)` (same `CiStatus`) | gitlab, github | `forge` |
| `apps::detect(root) -> ProjectFile` | apps | projects registry |
| `devcontainer::{summary, running_target, exec_target, uses_container, run_inside, port_route, agent_command, container_has_curl, write_into, kill_inside, workspace_mount, require_supported, docker::exec}`, `ExecTarget::{wrap, map_path, describe}` | devcontainer | projects (`ProjectSummary.devcontainer`), terminals (`meta.inContainer`), apps (runs inside, readiness, previews), lsp and debug (servers and adapters inside, path mapping), files (`workspace_mount`: agent paths back to the host), terminals and lsp (`require_supported`: `unsupported_platform` before a shell, an agent session or a language server is asked to run inside a container) |
| `<slice>::mcp_tools() -> Vec<McpTool>` | each slice | platform (`/mcp` server via `mcp::all_tools`) |
| `McpTool::{acts, quiet}` (builder calls on what `mcp::tool(…)` returns; fields `acts`, `quiet`) | core | avatar (its tools), platform (`tools/list` annotations, the Activity ring and `mcp.call`) |
| `ToolOutput::Images { text, png }` (a tool's text followed by PNG pictures; the Activity record and `mcp.call` are made from the arguments and the error, never from the pictures) | core | avatar (`avatar_design`, `avatar_status` with `picture`, `pose` or `frames`), platform (`tools/call`: one `image` content block of base64 PNG per picture, after the text block) |
| `<slice>::{router, start}`, `terminals::shutdown`, `apps::shutdown`, `lsp::shutdown`, `debug::shutdown`, `avatar::shutdown` (`avatar::start` right after `terminals::start`; `avatar::shutdown` right before `terminals::shutdown`) | each slice | app.rs |
| `git::{cli_askpass, cli_git_editor}`, `terminals::cli_statusline`, `avatar::{cli, DRAW_COMMAND, draw_child}`, `platform::service::cli`, `platform::update::cli` | git, terminals, avatar, platform | main.rs (`askpass`, `git-editor`, `statusline`, `avatar`, the hidden `avatar-draw`, `service`, `update`; `cli_askpass` also for `util::os::helper::askpass_prompt`) |
| `state.platform.update.restart_requested()` (a restart was asked for: shut down, then `util::os::proc::reexec`; a stop signal that came first wins) | platform | main.rs (`serve`) |
| `mcp::call_api(state, method, path, body, ctx)` (a route's error keeps its status and message, and its code when it is one of Workbench's own, `error::CODES`: `not_configured`, `unsupported_platform` with its `feature`…; any other is `upstream`) | core | any MCP tool that reuses a REST route; avatar (a reply or a brief pasted into a session through `POST /api/agents/ask`) |
| `McpCtx::{project_for, may_see_project}` | core | every MCP tool that takes a project or reads another terminal |
| `AppState::secret`, `events.emit/ui_open/ui_open_id/notify`, `projects.require/find_by_path` | core | everyone |
| `Project::{gitlab, github}() -> Option<(host, path)>` | core | gitlab, github, forge, apps, UI (`ProjectSummary.gitlab/github`) |
| `auth.watch(caller)` → `SessionWatch::ended`, `auth::session_ended_close()` | core | every WebSocket handler (events, terminals, lsp) |
| `auth.sessions_ended()` (a watch bumped when device sessions end), `auth.session_active(id)` | core | platform (push subscriptions end with their session) |
| `lsp::LspConfig`, `debug::DebugConfig`, `platform::push::PushConfig`, `avatar::AvatarConfig` | lsp, debug, platform, avatar | core config (`GlobalConfig.{lsp, debug, push, avatar}`: config.toml `[lsp]`, `[debug]`, `[push]`, `[avatar]`) |

**Terminals spawned by other slices:**
- `spawn_redacted(state, spec, secrets)` masks the given secret values (`${secret:…}` in a run's env) in the output at the source: the screen, saved screens, the WebSocket, `screen_text` and MCP never see them. On Windows a value is also masked when ConPTY's repainting puts escape sequences between its characters.
- `POST /api/terminals/{id}/restart` re-runs a run/command terminal only when that is safe without its owner: log follows (`meta.action = "logs"`), Remote Control servers, or `meta.restartable = true`. Run configurations restart through apps; deploys and env commands only from their environment, so gates and confirmation run again. Others get `409 not_restartable`.
- `TerminalInfo.lingering` counts processes the exited process left running in its session; kill, close and restart end them.
- A terminal's processes are a session of `util::os::session`, keyed by the leader's pid: a Unix session (hang-up: SIGHUP and SIGCONT to its process groups, SIGKILL after the grace period), on Windows a Job Object the leader joins right after the spawn (a process that asks to leave it may: `JOB_OBJECT_LIMIT_BREAKAWAY_OK`), in a pseudoconsole (ConPTY). There the hang-up closes the pseudoconsole (CTRL_CLOSE_EVENT to every attached process) and `TerminateJobObject` ends the rest; the pseudoconsole also closes once the leader has exited and the job is empty, since ConPTY gives no EOF of its own; `lingering` counts the job's live processes. A GUI program is a member like any other: a browser or editor that a terminal's program starts when it was not running yet ends with the terminal, where on Linux its launcher usually puts it in a session of its own (a known Windows difference, windows-port.md §1.F). `Pty::spawn` always hands portable-pty an absolute program (`util::os::exe::launch`: a relative path from the terminal's cwd, a bare name from its own `PATH` first): npm shims run as node and their script, a batch file only with a path and arguments cmd.exe reads as they are and with `NoDefaultCurrentDirectoryInExePath=1`, and an agent's initial prompt is pasted instead of passed to a batch file when it holds `% ! ^ & | < > "` or a line break. Every terminal but an interactive shell's (runs, pre-launch steps, commands, agent CLIs) gets `util::os::exe::child_env` last, so a cmd.exe among its processes never runs a program from the current directory; a shell keeps the lookup its user types commands for (in cmd.exe `build` runs the `build.bat` there). Every terminal's `PATH` is `util::os::env::fresh_path()` (`base_env`; a spec's own `PATH` wins): the one a new sign-in gets, then Workbench's own absolute entries it lacks, so a program installed since Workbench started is found (portable-pty lays the registry's `Environment` values over Workbench's environment anyway).

**Handlers:**
- Return `ApiResult<Json<T>>`. JSON is camelCase (`#[serde(rename_all = "camelCase")]`).
- Errors come from the `ApiError` constructors. Use `not_configured` for a missing token, site or similar, which makes the UI show setup help.
- A feature the OS leaves out answers `ApiError::unsupported(feature, reason)`: HTTP 501, `{error: {code: "unsupported_platform", message, feature}}`. The table of such features is `util::os::support` (`Feature`, `unsupported(f)`, `require(f)`, `require_root(path)`); everything is supported on Linux. MCP tools return the same reason.
- Use `conflict` for optimistic-concurrency failures and `upstream` for remote failures.
- A slice's own code (`ApiError::new(status, code, …)`, such as `port_in_use`) is also listed in `error::CODES`, so an MCP tool that calls the route through `mcp::call_api` gets it too; a test checks the list against the source.

### Operating-system layer (util::os)

`server/src/util/os/` (core) holds everything that differs between Linux and Windows: a file
per area with its `cfg(unix)` body (the code Workbench always had) and its `cfg(windows)`
body; `win32.rs` has the Windows helpers they share (handle and `LocalFree` guards, wide
strings, registry values). **Call sites stay free of `cfg(unix)` / `cfg(windows)`** (tests
excepted): a slice that needs something OS-specific adds it to an area here, and Linux
behaviour does not change.
The plan and its status are in [windows-port.md](windows-port.md).

| Area | What callers get | Where Windows differs |
|---|---|---|
| `perm` | private files and directories: `apply(path, mode)`, `create_dir_private`, `open_new`, `open_append`, `set_len` (use it, not `File::set_len`, on a file opened for appending), `privacy`, `owned_by_me`, `dir_writable`; `util::fs::write_atomic` sits on it | A mode without group or other bits (0600, 0700) is a protected DACL for the user and SYSTEM, set at creation and inherited inside a directory; other modes inherit the folder's ACL. `privacy` reads the DACL; a replacement gets the replaced file's DACL. An append handle may not truncate (std's `set_len` on it is access denied): `set_len` reopens it for writing. |
| `fs` | `rename_noreplace`, `rename_exchange`, symlinks, `trash`, `read_text` (a text file the user wrote), `NATIVE_CRLF`, `FOREIGN_OWNERS` | `MoveFileExW` without replacing; no atomic exchange (`rename_unsupported`, callers fall back); creating a symlink needs Developer Mode or an administrator; the Recycle Bin (`SHFileOperationW`; a path of MAX_PATH characters or more through `IFileOperation`, whose progress sink refuses a delete for good), which `trash` answers `not_recyclable` (422, with why and how to delete it instead) for what it does not take (no bin on the drive, the bin off, a file larger than it, a long path the shell cannot open or the bin does not take); `read_text` also decodes UTF-16LE and UTF-8 with a byte order mark (Windows PowerShell 5.1's files). |
| `proc` | `ProcGroup` (a child and what it starts), `pid_alive`, `kill_pid`, `exit_text`, `current_exe`, `exe_replaced` (another file took the executable's place on disk), `reexec` (this process becomes that file: a restart in place), `user_processes`, `debugger_attached`, `shutdown_signal(data_dir)`, `enable_ctrl_c` | Job Objects instead of process groups: a child gets a hidden console of its own and joins a job with `KILL_ON_JOB_CLOSE`; `terminate` and `kill` both end the job (the graceful step is the protocol's: LSP exit, DAP disconnect). Process lists through sysinfo. The server stops on Ctrl-C, Ctrl-Break, the console closing or the event `Local\workbench-<hash of data_dir>` (`request_stop`; one per Windows session, `session_of`). `serve` clears the inherited "ignore Ctrl-C" first (`enable_ctrl_c`), so Ctrl-C works in its terminals however it was started. `exe_replaced` is always false (a running image is renamed aside and keeps its old path) and `reexec` always fails: Windows has no `exec`. |
| `shell` | `interactive()` (terminals), `run_argv` / `run_command` (runs, pre-launch steps, service commands), `plain_command` (the notify command), `quote` for that shell, `posix_quote` for POSIX shells elsewhere (ssh hosts, containers), `helper_command` | PowerShell: `pwsh`, else Windows PowerShell. Commands run as `-NoProfile -EncodedCommand` (UTF-16LE, base64), which no argv quoting can alter, and keep the failing program's exit code (127 when not found). `readable_stderr` (what `util::proc::run_cmd` keeps) turns the CLIXML PowerShell writes its own records in on a pipe (errors, warnings, progress) into the console's text, without colour escapes. No `-OutputFormat Text`: pwsh would then write warnings to stdout. |
| `exe` | `resolve` / `which`, `is_executable`, `configured(argv)` (a config.toml command), `launch(argv, cwd, env) -> Result<Launch, String>` (a terminal's argv and what its environment gets on top; on Windows `Err` when the program is not found or is a batch file cmd.exe would misread), `python()`, `rustup_proxy`, `child_env`, `program_env` (what a program the server starts by itself gets), `INSTALLED_SINCE` (the end of a "not found on PATH" message) | Lookup over `PATH` × `PATHEXT`, then `%USERPROFILE%\.local\bin` and `%APPDATA%\npm`, never the current directory. An npm `.cmd` shim starts as `node.exe <script>` (`Kind::NpmShim`); another batch file only when `batch_args_safe` (BatBadBut). `child_env` (`NoDefaultCurrentDirectoryInExePath=1`) goes to what `run_cmd`, `command`, `configured` and `shell::command` start, language servers and every terminal but an interactive shell's. A lookup that misses then tries the folders only a new sign-in's `PATH` has (`env::path_added`), so a program installed after the server started is found. What `command`, `configured` and `shell::command` start and language servers get those folders after the server's own `PATH` (`program_env`: `child_env` and `env::child_path`, before the caller's variables), so such a program finds what it runs in turn (gopls its `go`). git, started by name through std, keeps the server's own `PATH`, and its message says to restart (`INSTALLED_SINCE`). |
| `env` | `user_default()` (the environment a new sign-in of the user gets), `fresh_path()` (a terminal's `PATH`), `child_path()` (the `PATH` of a program the server starts by itself, `exe::program_env`) | `CreateEnvironmentBlock` for the process's token without its own variables, re-read once HKLM's or HKCU's `Environment` key changes (`RegNotifyChangeKeyValue`); `fresh_path` is its `Path`, then the process's own absolute entries it lacks; `child_path` is the process's own `PATH`, then that `Path`'s absolute entries it lacks (`None` when there are none). `None` on Unix: terminals, the programs the server starts and the service keep the process's environment. |
| `path` | `is_absolute_str`, `check_component` / `check_relative`, `stays_inside`, `to_slash`, `canonicalize`, `leaves_machine` / `leaves_machine_below` / `ancestors_leave`, `is_refused_link`, `strip_prefix`, file-URI helpers, `data_home`, `private_dirs`, `pgpass_file` | Drive letters and `\`; device names, `:` streams, 8.3 names and trailing dots refused; UNC roots unsupported; links followed one at a time and never to a network path or a device; dunce and an uppercase drive letter; case-insensitive comparisons (see "Paths" in the security model). Data in `%LOCALAPPDATA%`, config in `%APPDATA%`. |
| `net` | `interfaces`, `bind` (the server's socket), `kill_port_holders` | `GetAdaptersAddresses`; `[::]` made dual-stack; port owners from `GetExtendedTcpTable`, only the same user's processes. |
| `desktop` | `open_url`, `notify_send` | A Chromium browser from App Paths with `--app=`, else `ShellExecuteW`, for http(s) URLs only; no desktop notifications yet. |
| `session` | a terminal's processes: `register` (its `Handle` keeps the sid naming that session while a clone lives: the lingering processes follow it), `wait` (the leader's exit: portable-pty's code and signal, and `terminated` when a hang-up, terminate, kill or interrupt signal ended it, whatever code portable-pty adds; `ExitInfo::terminated`, with Workbench's own kills), `leader_exited`, `members`, `kill(sid, grace, leader_gone)` (returns once the session is empty and `leader_gone()` holds, or right after the forced end), `holders` (who holds a file open), `held_outside`, `runs_outside`, the PTY's `Output` (the redaction hold-back), and `PARENT_TERMINAL_VARS` (this OS's variables of the terminal Workbench was started from, cleared in its terminals) | Windows Terminal's `WT_SESSION` and `WT_PROFILE_ID` are cleared; a Job Object per terminal (`ProcGroup::attach_terminal`: what it starts may leave on request, `JOB_OBJECT_LIMIT_BREAKAWAY_OK`) in a pseudoconsole; hang-up is `ClosePseudoConsole`, then `TerminateJobObject`; the reader gets EOF once the job is empty (every job reports that to one completion port, read by one `pty-jobs` thread for all terminals, which also looks every second: the reports are not guaranteed), so `leader_exited` returns at once while something the leader started runs on; `wait` never says `terminated` (Task Manager's End task leaves exit code 1, like a program that exits with 1), so only Workbench's own kills count; the session stays registered, its job holding the leader's pid, until that and every `Handle` are over (Windows reuses pids at once); `RmGetList` for open files; sysinfo for cwd and command lines. |
| `watch` | `debouncer` (the files, config and Workspace watchers), `RECURSIVE`, `FOLDERS_MODIFY`, `RESCAN_IS_OVERFLOW` | Our own `ReadDirectoryChangesW` watcher, one recursive watch per root, overflow as `Flag::Rescan`, no file-id cache. |
| `helper` | `askpass_env` (the environment that makes git ask Workbench for credentials: `GIT_ASKPASS`, a `#!/bin/sh` wrapper on Unix), `askpass_prompt` (main.rs, before clap) | No script: `GIT_ASKPASS` and ssh's `SSH_ASKPASS` name `workbench.exe`, with `WORKBENCH_HELPER=askpass`, `SSH_ASKPASS_REQUIRE=force` and `GCM_INTERACTIVE=never`. |
| `support` | `Feature`, `unsupported`, `require`, `require_root`, `require_local_root` (a root the user names, links on the way included): what this OS leaves out (`/api/health`, `unsupported_platform`) | Dev containers, desktop notifications, gdb attach, rust-gdb's printers, network or WSL roots and installing updates (`selfUpdate`: looking for one works) are unsupported; Services is experimental. Everything is supported on Linux. |
| `autostart` (Windows only) | the `Run` value, `StartupApproved`, Start Menu shortcuts, `start_detached` / `start_apart` (in the caller's environment or a given one), `elevated`, `interactive`, `message_box` | `workbench service` on Windows (`platform/service_windows.rs`, "Service install"). |
| `dll` | `restrict_search()`, called at the start of `serve` | `SetDefaultDllDirectories`: a DLL loaded by name (portable-pty's `conpty.dll`) comes only from the executable's folder or System32, never the current directory or `PATH`. A no-op on Unix. |

Windows builds use the MSVC target with a static C runtime (`server/.cargo/config.toml`). The
release archive adds `conpty.dll` and `OpenConsole.exe` from Microsoft's ConPTY package next to
`workbench.exe`, where portable-pty loads them instead of the console host built into Windows
(`os::dll` keeps it from finding a `conpty.dll` anywhere else).

### TypeScript

- A `FeatureModule` (`web/src/shell/types.ts`) has these parts:
  - `panels`: center-area kinds;
  - `toolWindows`: side tool windows;
  - `column`: the desktop's column left of the workspace area (one feature provides it: the agents slice), and `startPanel`: the panel a project's dock opens while it has no tabs of its own (the workspace slice's `workspace.home`);
  - `commands`: the palette, with an optional `shortcut` (and `global: true` for the rare shortcut that must also fire inside terminals and editors);
  - `topbar` (the workspace window's), `columnbar` (the agents window's, at its right end: the agents slice's attention pill, and the avatar slice's place for its compact face) and `statusbar` widgets;
  - `mobileTabs`, each with an optional `when(project)` (like tool windows: the phone shows only the tabs that apply, and a saved tab that does not apply falls back to the first one) and an optional `openPanel(panel) → boolean`: on a phone, `openPanel` selects the first visible tab that takes the panel (agents takes `terminal` and `agents.home`); panels no tab takes are not opened there;
  - `providers`: global components (listeners, dialog hosts). They wrap the app (`App.tsx` nests them around the shell), so each must render its `children`.
  - `searchProviders`: tabs of **Search Everywhere** (double Shift, `shell/SearchEverywhere.tsx`), each `{id, title, order, minQuery?, inAll?, when?, search(query, ctx, signal) → SearchItem[], hint?}`. Files (10) and Text (40, Find in Files) come from files, Symbols (20, `workspace/symbol` of running language servers; it never enables code intelligence) from lsp, and Actions (30, the palette's commands) from the shell. "All" shows the best few of each; Tab / Shift+Tab switch tabs, Enter opens, Shift+Enter opens to the side. Double Shift is two quick taps of Shift alone, watched in the capture phase without consuming anything, so it works in terminals and editors too.
- **Tabs per project** (`shell/Dock.tsx`): the dock keeps one layout (tabs and splits) per project in localStorage, `wb.layout.v2.<projectId>`. Switching project saves the layout being left, clears the dock and restores the other one, so each project keeps its own tabs. `wb.layout.v1`, the single layout of earlier versions, is restored once, for the first project that loads. Panels tied to no project (Settings, Help) belong to the layout they were opened in. A project whose dock has no tabs opens on `startPanel` (the Workspace cards).
- **Desktop layout** (`shell/DesktopShell.tsx`): two windows side by side, then the status bar. The **agents window** on the left has its own top bar (the logo, the project switcher and, at the right end, every feature's `columnbar` widget (the attention pill: "2 working", "1 needs you") and the button that collapses the other window) over the agents column. The **workspace window** holds everything else: its top bar (every feature's `topbar` widget: branch, run selector, environments, CI, debug, dev container; and Commands), then, left to right, the left stripe, the left tool window, the dock with the bottom tool window under it, the right tool window and the right stripe. The left stripe lists the left tool windows (Workspace first, then Files), the bottom ones under them and **Settings** last (`openSettings`, Ctrl+,). Collapsing the workspace window (Alt+F12, `useUi().workOpen`) gives the agents window the whole width; the window stays mounted, so the dock keeps its tabs, and showing a tool window or opening a dock panel expands it again. In an app window (`chrome --app`, an installed app; a normal tab refuses) the browser window follows it (`shell/windowFit.ts`): collapsing resizes it to the agents window's width at the same position and remembers the width freed (`wb.work.freed.v1`), expanding gives that width back. Meanwhile the page stays the desktop layout although it is narrower than the phone breakpoint (`desktopHeld`). `useIsMobile()`, in the same file, says which shell is on screen (`?mobile`, a narrow window or a touch screen up to tablet width, except a desktop window narrowed by collapsing): `App.tsx` mounts the shell by it, and the avatar overlay picks its form by it.
- **Agents column** (`features/agents/AgentColumn.tsx`, the agents slice's `column`; width and open state in `useUi().column`): agent sessions and terminals are tabs of this column, not of the dock, and there is no Agents tool window (the Terminal tool window holds only the shells started from it, see below). The first tab is the agents home (`AgentsHome`: the composer, **New shell**, the project's sessions, the ones closed lately, history, Remote Control); then the project's open terminals of every kind (`lib/sessions.ts` `columnTabs`: pinned first, then `order`, as the server lists them), then terminals opened on request that are not among them (a closed one's saved screen, a terminal of a project that is gone; `columnExtras` per project, persisted with the selected tab in `wb.agents.v1`). A terminal opened on request (an attention toast's **Open**, the history, a Workspace card, a notification) is shown in the column of the project it belongs to (`lib/sessions.ts` `tabPlace`): another project's session switches to that project, so the columns never mix; one asked for before it is listed is placed under the current project until its `terminal.created` arrives, then moved. The home tab, the tabs and **+** are one flow (`.wb-agcol-tabs`, wrapping): tabs keep their own width (at most 150 px, three to a row in the default width) and take as many rows as they need, under the home tab too. **+** starts an agent session (the home tab's prompt) or a shell (in the dev container or on the host when one runs), resumes a session or starts a Remote Control server. Closing one of the project's own tabs closes the terminal (`closeTerminal`: the process stops, a working agent is asked about first; the session stays in the history); closing a requested one only takes the tab away. Up to 8 terminals stay mounted per project, so their screens do not reload when their tab is shown again; hidden ones never report a size. The agents window is always visible.
- **Terminal tool window** (`features/agents/TerminalToolWindow.tsx`, bottom, order 10: the first button of the stripe's bottom group, CLion's Terminal): shells under the dock, as tabs, beside whatever the column shows. Its **+** starts one (`newBottomShell`; in the dev container or on the host when one runs) and records its id in `useAgentsUi().bottomTerminals` per project (persisted with its selected tab, `bottomTab`); `columnTabs` leaves those ids out, so a shell is a tab of one place only, and the column host sends an `openPanel` for one of them to the tool window instead (`showBottomTerminal`). Closing its tab stops the shell; ids of shells that are gone or closed are forgotten. Shells started from the column (its **+**, the home tab's **New shell**) stay in the column.
- **Voice input** (`features/agents/Dictate.tsx`, `lib/dictation.ts`): the new-session composer's microphone (`NewSessionForm`, so the agents home, the New agent session dialog and the phone's compact form) dictates into the prompt with the browser's Web Speech API (`SpeechRecognition` / `webkitSpeechRecognition`; TypeScript's DOM lib has no typings for it, so `Recognizer` is the slice of it that is used). The audio goes to the browser's own speech service: Workbench has no route for it and the CSP is unchanged. Each result replaces the previous guess between the text before and after the caret taken when listening starts (`place`), so interim words are corrected in place and never repeated; the prompt's own `onChange`, Start session or another field starting to listen cancels the session (`startDictation` keeps one live), because late words would overwrite the edit. Touch screens (`(pointer: coarse)`) take one utterance per tap (`continuous: false`), as Android's recognizer repeats earlier words in continuous mode. A page that is not a secure context keeps the button and a tap says why; a browser without the API shows none. Speech only fills the prompt: starting the session stays a click. The avatar's reply box dictates the same way (`useDictation(field, setText, {lang, onProblem})`, `DictateButton` with a `label` of its own), and its text is sent only by Enter or a click; the avatar's speaker asks `dictationLive()` (its `micLive` hook) before a line and every 150 ms while it speaks, so no line is said into a microphone open in this page and a line being said stops when one opens.
- **Column panels.** `openPanel` sends the kinds `terminal` and `agents.home` (`isColumnKind`) to the column through `setColumnHost({open, close, isOpen})`, whoever asks: a run's output, a deploy, a container shell, `askAgent`, a notification. Ones asked for before the column is mounted are replayed; `closePanel` and `isPanelOpen` ask the column too. On a phone the mobile router takes them first. A dock layout saved before the column existed still lists such tabs: `Dock` removes them on restore and opens `startPanel` in their place. `state/store.ts` `migrateUi` (persist version 1) does the same for the stored tool windows: the left one becomes `workspace`, and a bottom `terminal` is closed.
- Panels, tool windows and mobile tabs may be `React.lazy` components: the dock, `ToolWindowArea` and the phone shell wrap them in `Suspense`. Both shells are lazy chunks, and so are `AnsiLog`, `Markdown` and Monaco.
- **Keyboard shortcuts** (`shell/CommandPalette.tsx`, `shell/paletteSearch.ts`) run in the bubble phase: a terminal keeps every key typed into it (Ctrl+T, Ctrl+K, Ctrl+P mean something to bash and Claude Code, like CLion's "Override IDE shortcuts"), and keys a focused widget handled (Monaco's own bindings) are not taken. Ctrl+K opens the palette elsewhere; Ctrl+Shift+P opens it from anywhere. Editor keys are Monaco *actions* added per editor (never `addCommand`, whose keybinding is global); features that hook every editor add theirs a microtask after `onDidCreateEditor` (see "Editor models"). The only capture-phase keys are the debugger's F7/F8/F9/Ctrl+F2 while the current project has a live session; a widget that handles one of them itself declares it with `data-wb-keys="F7 …"` on an ancestor (the git diff viewer's F7 = Next Difference), and terminals keep every key. The full list, with who owns each key, is under "Keyboard shortcuts" below.
- Shell actions (`web/src/shell/actions.ts`): `openPanel`, `closePanel`, `focusPanel`, `isPanelOpen`, `onPanelClosed(kind, fn) → off` (a dock panel of that kind was closed for good: its ×, Close Others, `closePanel`; not when the dock is cleared to show another project's layout, nor while the page unloads or the dock goes away; `Dock` calls `notePanelClosed` from dockview's `onDidRemovePanel`; for what a panel owns on the server, a page of Workbench's browser), `setColumnHost` / `isColumnKind` (the agents column, see "Column panels"), `showToolWindow`, `toast` (options `actions: ToastAction[]` for several buttons and `code` for a monospace block, e.g. a permission request's command), `toastError`, `confirmDialog` (supports `typed` confirmation), `promptDialog`, `openSettings(section?)`, `addProjectInteractive`.
- `ErrorBox` shows `not_configured` errors as setup help with an "Open Settings" button (`settingsSection`, default `integrations`; not on a phone), and `unsupported_platform` errors in the same box ("Not available on Windows", the reason, no Settings or Retry).
- `api/health.ts` loads `GET /api/health` once after sign-in. `useUnsupported(feature)` / `unsupportedReason(feature)` and `useExperimental(feature)` read it; features hide what the server's OS leaves out (the dev container chip, status item, commands and the Services link to its panel), explain what is limited (the Attach to Process picker's gdb note, Settings › Notifications), and mark the Services tool window "experimental". Before the report arrives nothing is hidden. Setup hints that must name a place or a command where the server gives none take it from the report's `os` too (`configFileHint(os)` for config.toml, as Secrets names its fix and the port confirmation how a port is freed).
- `askAgent({projectId, prompt, …})` lives in `shell/agentBridge.ts` and calls `POST /api/agents/ask`.
- `devcontainerAction(projectId, 'panel' | 'start' | 'stop' | 'rebuild' | 'shell')` lives in `shell/devcontainerBridge.ts`. The devcontainer feature registers the handler, so a Start from the Apps tool window or the phone goes through its confirmation.
- `shell/avatarBridge.ts`: what the avatar feature tells the agents feature, so the agents feature imports no other feature. `avatarShows(terminalId)` (registered with `setAvatarShows(fn | null)`): that session's avatar is on screen in this window, and its "finished" toast would say what the avatar shows already. `avatarOn(terminalId)`, `watchAvatarsOn(cb)` and the hook `useAvatarOn(terminalId)` (fed by `setAvatarsOn(ids | null)` on every change of the avatar list): the session's avatar is on, for the Avatar badge of its card and header; `null` while that is not known, and the badge then follows `meta.avatar`.
- **Contract modules between features** (`features/avatar/loaded.test.ts` checks the first two rules). The agents feature imports no other feature. The platform feature imports only the avatar's `store` (`useAvatarPrefs`) and `voices` (`useBrowserVoices`, `testVoice`, the types `BrowserVoice`, `TestVoiceResult`), for Settings › Avatar and the phone's More tab. The avatar feature reads the agents feature's `store` (`useAgentsUi`, read only: `columnTab`, `mobileTerminal`), `lib/sessions` (`tone`, `stateLabel`, `composeBlocked`, `isRunning`), `lib/permission` (`pendingOf`), `lib/dictation` (`dictationLive`) and `Dictate` (`useDictation`, `DictateButton`). The agents store's `lastAvatar` (with `setLastAvatar`, persisted in `wb.agents.v1`) is the composer's Avatar choice, one value for every composer.
- Data comes from `api` (`api/client.ts`; `api.upload(path, blob, query, onProgress, signal)` streams a raw-body upload with progress; `getDeviceKey()` hands the device key to the service worker) and `useEvent` / `useInvalidateOn` (`api/events.ts`). After a reconnect or `lagged`, `installResync` (mounted once in `App.tsx`) refetches every active query once; `useInvalidateOn` only handles its own event types.
- Shared queries: `useProjects`, `useProject` and `useTerminals`; `installProjectsSync` (once) keeps the first two fresh from `projects.changed` and `git.changed`. The terminals slice keeps the `['terminals']` cache fresh.
- The theme preference is applied to `<html data-theme>` synchronously by the store (`state/store.ts`), before React re-renders, so xterm and Monaco effects read the new CSS variables. Highlighted code outside Monaco uses the `--syn-*` tokens.
- **Editor models** (files contract, `features/files/modelAccess.ts`): a project file's Monaco model is `file:///<projectId>/<path>` (`~abs` for absolute paths: `file:///~abs/etc/hosts`, and on a Windows server `file:///~abs/C%3A%5Cx` for `C:\x`, which `parseModelUri` gives back as `C:\x`), created only by the files slice's buffers. Other features use `modelUriString` / `parseModelUri` / `modelFile(uri, projectOnly?)` (the file an editor shows; lsp, debug and git all parse model URIs with it), `peekModel`, `readText`, `ensureModel` (+ `release`), `saveModel`, `isDirty`, `onBuffersChange`, `onBufferRevision`, and for the paths models carry `isAbsolutePath` (`/…`, and `C:\…` or `C:/…` on a Windows server, from `api/health.ts`), `basename` (also at `\` on Windows) and `samePath` (on Windows without regard to `/` versus `\` or ASCII case). Project-relative paths use `/` on every OS; Copy Path and drag and drop join them to the root with its own separator (`joinAbsolute`). Other schemes: `lsp-src://<pid>/<abs>` (lsp's read-only library files), `inmemory://debug-source/<sid>/…` (debug), `inmemory://git-diff/…` (git's diff sides). Features hooking every editor (lsp, debug, git) guard against hooking one twice and add their actions a microtask after `onDidCreateEditor`.
- **The editor gutter is shared.** The glyph margin (on in the files slice's editor) carries debug breakpoints and execution point, and Monaco's code-action lightbulb when a line leaves it no room (lsp quick fixes): debug ignores clicks on the lightbulb. VCS change bars are line decorations (files), blame is in the line numbers, diagnostics are markers (lsp), git's line checkboxes live in the glyph margins of its own diff editors (`inmemory:` models, which debug does not decorate). Context menu groups: `navigation` (Ask Agent), `1_lsp`, Monaco's `1_modification`, `9_cutcopypaste`, `9_git`, `y_debug`, `z_workbench`.
- **UI:** use `@/ui` components and the design tokens. Features must not introduce new colour literals. Chart series take `--plot-1` … `--plot-8` (`theme/tokens.css`, both themes): eight hues in a fixed order, checked for colour-blind readers against `--bg-inset`; a series keeps its slot, nothing is cycled or generated past eight. Monaco comes through `MonacoEditor` / `MonacoDiffEditor`, logs through `AnsiLog`, markdown through `Markdown`.

### Keyboard shortcuts

CLion's keymap where CLion has the action. *Palette* shortcuts are commands (`shortcut` in a `FeatureModule`), taken in the bubble phase outside terminals; *editor* ones are Monaco actions of the focused editor; *capture* ones are taken before any widget. Phase 3 added the ones marked ³; none collides with another: the pairs that share a key differ by modifier or focus as noted.

| key | action | owner, kind |
|---|---|---|
| Ctrl+K / Ctrl+Shift+P | command palette | shell |
| Ctrl+P | Go to File… | files, palette |
| Ctrl+Shift+F | Find in Files… | files, palette |
| Alt+F1 | Reveal Active File in Project Tree | files, palette |
| Alt+Shift+C ³ | Recent Changes (Local History) | files, palette |
| Ctrl+S | Save | files, editor (also the Local History diff) |
| Ctrl+Alt+Shift+Insert | New Scratch File… | files, palette |
| Ctrl+Alt+Z ³ | Revert Selected Lines (Local History diff) | files, editor |
| Ctrl+Shift+A | Ask Agent About Selection (editor) / New agent session (palette) | files editor, agents palette |
| Ctrl+, | Settings | platform, palette |
| F1 | Help (the user documentation) | help, palette |
| Alt+0 / Alt+9 | Commit… / Show Git Log | git, palette |
| Ctrl+T / Ctrl+Shift+K | Update Project… / Push… | git, palette |
| F7 / Shift+F7, Alt+↓ / Alt+↑ | Next / Previous Difference (diff viewer; declared with `data-wb-keys`, so it wins over Step Into) | git, diff panel |
| Ctrl+B / Ctrl+click ³ | Go to Declaration or Usages | lsp, editor |
| Ctrl+Alt+B ³ | Go to Implementation(s) | lsp, editor |
| Ctrl+Shift+B ³ | Go to Type Declaration | lsp, editor |
| Alt+F7 / Ctrl+Alt+F7 ³ | Find Usages / Show Usages (debug's F7 leaves Alt and Ctrl alone) | lsp, editor |
| Shift+F6 ³ | Rename… | lsp, editor |
| Ctrl+F12 ³ | File Structure (replaces Monaco's Go to Implementations there) | lsp, editor |
| Ctrl+Alt+L ³ | Reformat Code | lsp, editor |
| Alt+Enter ³ | Show Context Actions | lsp, editor |
| F2 / Shift+F2 ³ | Next / Previous Highlighted Error (in the editor; F2 in the Files tree renames) | lsp, editor |
| Ctrl+Alt+Shift+N ³ | Go to Symbol… | lsp, palette |
| Alt+6 ³ | Show Problems | lsp, palette |
| Shift+F9 / Alt+Shift+F9 ³ | Debug / Debug… (picker) | debug, palette |
| Ctrl+Alt+F5 ³ | Attach to Process… | debug, palette |
| F9 ³ | Resume Program (while a session of the project is live) | debug, capture |
| F8 / Shift+F8 ³ | Step Over / Step Out (live session; Monaco's F8 = next problem otherwise) | debug, capture |
| F7 ³ | Step Into (live session; not in a widget declaring F7) | debug, capture |
| Ctrl+F2 ³ | Stop Debugging (live session) | debug, capture |
| Ctrl+F8 ³ | Toggle Line Breakpoint | debug, editor (palette: the last focused editor) |
| Alt+F9 ³ | Run to Cursor | debug, editor |
| Ctrl+Shift+F8 ³ | Edit Breakpoint / View Breakpoints | debug, editor and palette |
| Alt+5 ³ | Show Debug | debug, palette |
| Ctrl+Alt+C ³ | Comment on the selected passage (Confluence page view, not while typing) | atlassian, page |
| Ctrl+K ³ | Insert link (Confluence rich editor; the editor keeps the key, the palette does not open) | atlassian, rich editor |
| Ctrl+Enter | submit (agent composer, comment and review boxes) | several, field |

### Panels

Panel ids must be stable so reopening focuses the existing panel. Params must be JSON-serializable because the layout is persisted.

| kind | params | owner | id convention |
|---|---|---|---|
| `agents.home` | `{}`; desktop: the first tab of the agents column, not a dock tab | terminals | `agents.home` |
| `terminal` | `{terminalId}`; desktop: a tab of the agents column, not a dock tab | terminals | `terminal:<terminalId>` |
| `editor` | `{projectId, path, line?, column?, endColumn?, t?, mode?}`; `path` is project-relative, or absolute when `projectId` is null; `t` forces a re-navigation; `mode` (`'read'\|'split'\|'edit'`, Markdown only) shows the rendered page, both, or the source; unset follows the `markdownMode` preference (Read by default), and a navigation to a `line` shows the source | files | `editor:<projectId>:<path>` (`…#side` for a second copy) |
| `markdown` | `{projectId, path}`: a live preview that follows the disk (agents' `ui.open`); files open as pages in `editor` | files | `markdown:<projectId>:<path>` (`…#side` for a second copy) |
| `search` | `{projectId, query?}` | files | `search:<projectId>` |
| `diff` | `{projectId, path, mode: 'working'\|'staged'\|'commit'\|'compare', sha?, base?, head?}` | git | `diff:<projectId>:<mode>:<sha\|base..head\|''>:<path>` |
| `commit` | `{projectId, sha}` | git | `commit:<projectId>:<sha>` |
| `gitlog` | `{projectId, path?, ref?, lines?: 'a,b', worktreeLines?}` (`lines`: `git log -L`, "Show History for Selection") | git | `gitlog:<projectId>` |
| `conflict` | `{projectId, path}` | git | `conflict:<projectId>:<path>` |
| `mr` | `{projectId, iid}` | gitlab | `mr:<projectId>:<iid>` |
| `pipeline` | `{projectId, pipelineId}` | gitlab | `pipeline:<projectId>:<id>` |
| `job` | `{projectId, jobId}` | gitlab | `job:<projectId>:<id>` |
| `gitlab.issue` | `{projectId, iid}` | gitlab | `gitlab.issue:<projectId>:<iid>` |
| `confluence` | `{pageId, mode?: 'view'\|'edit'}` | atlassian | `confluence:<pageId>` |
| `jira` | `{key}` | atlassian | `jira:<key>` |
| `jira.board` | `{boardId}` | atlassian | `jira.board:<boardId>` |
| `app` | `{projectId, env?, run?, url}` | apps | `app:<projectId>:<env\|run>` |
| `browser` | `{tabId?, url?, projectId?}`: a page of Workbench's browser drawn live; `url` alone opens a page and becomes its `browser:<tabId>` panel; closing it closes the page (see "Browser") | browser | `browser:<tabId>` (`browser:new:<url>` until it has a page) |
| `settings` | `{section?}` | platform | `settings` |
| `help` | `{page?}` (a page slug: `getting-started`, `projects`, `agents`, `version-control`, `remote-access`, `service`, `configuration`, `data-viewer`, `agent-skills`, `avatar`, `browser`) | help | `help` |
| `pr` | `{projectId, number}` | github | `pr:<projectId>:<number>` |
| `gh.run` | `{projectId, runId}` | github | `gh.run:<projectId>:<runId>` |
| `gh.job` | `{projectId, jobId}` | github | `gh.job:<projectId>:<jobId>` |
| `gh.issue` | `{projectId, number}` | github | `gh.issue:<projectId>:<number>` |
| `workspace.home` | `{scope?: projectId \| 'home', view?: 'trash'}` | workspace | `workspace.home` |
| `card` | `{scope, cardId, step?}` | workspace | `card:<scope>:<cardId>` |
| `devcontainer` | `{projectId}` | devcontainer | `devcontainer:<projectId>` |
| `db.console` | `{projectId, source, consoleId, request?: {sql, t}}` (a SQL console; `request` adds and runs a statement, Open Table) | db | `db.console:<projectId>:<source>:<consoleId>` (`main` is the source's default console) |
| `localHistory` | `{projectId, path, dir?, id?}` (a file's, a folder's or, with `path: ''`, the project's Recent Changes) | files | `localHistory:<projectId>:<path>` (folders end in `/`) |
| `lsp.source` | `{projectId, uri, line?, column?, endColumn?, t?}`: a read-only library file a language server pointed to (`lsp-src:` URI) | lsp | `lsp.source:<projectId>:<path>` |
| `debug.source` | `{projectId, sessionId, path \| sourceReference, name?, line?, column?, t?}`: a frame's source outside the project, or source only the debugger has | debug | `debug.source:<projectId>:<path>` or `debug.source:<projectId>:<sessionId>:ref<n>` |
| `debug.plot` | `{projectId, plotId}`: Live Watch values drawn together on one chart; the plot is a saved configuration of the project (see "Plot viewer" under Debugger) | debug | `debug.plot:<projectId>:<plotId>` |
| `data.plot` | `{projectId, plotId}`: lanes of measurement series under one time axis, or (by the plot's `kind`) a constellation, spectrum, waterfall or eye diagram of I/Q signals; the plot is a saved layout of the project (see "Data viewer") | data | `data.plot:<projectId>:<plotId>` |
| `skill` | `{projectId, skillId}`: one skill, read-only (`s…`/`b…` found on disk or in Claude Code's listing, `wb:<name>` one of Workbench's own, where it is installed and removed; see "Agent skills") | skills | `skill:<projectId>:<skillId>` |

### Tool windows

The IDs below are the defaults. The left stripe, right of the agents column, also carries the bottom-side icons, CLion-style, and ends with Settings. Agents are not a tool window: they are the agents column (see "Agents column"); the Terminal tool window (`terminal`, bottom, 10) holds only the shells started from it.

- **left:** `files` (the project, or the scratch files: see "Scratch files" under Configuration), `commit` (Changes, with Changes / Stash / Shelf tabs), `search`, and first of all `workspace` (order 5: the default one).
- **right:** `gitlab` (when `project.gitlab`), `github` (order 12, when `project.github`), `confluence`, `jira` (only when the project or site has Jira; Issues and Boards tabs), `apps`, `database` (db, 60: see "Database"), `skills` (skills, 70: see "Agent skills"; desktop only).
- **bottom:** `problems` (lsp: diagnostics, 15, Alt+6), `todo` (files: TODO / FIXME / XXX / HACK comments of the project or the current file, 16; `GET /api/projects/{pid}/files/todos` reuses Find in Files' walker and keeps matches inside a comment of the file's language; rescans 1.5 s after `fs.changed`), `usages` (lsp: Find Usages results, 17), `gitlog` (20, Alt+9), `debug` (25, Alt+5), `data` (the data viewer's series, plots and followed files, 27), `run` (run-configuration output, 30), `services` (devcontainer: this computer's Docker containers, compose projects and images, 35, Alt+8; see "Services (Docker)" under Dev containers), `activity` (platform: MCP calls and notifications, 40). Stripe icons are distinct: Find (left) is the only magnifier; Find Usages has a crosshair.
- **CLion keys.** Tool windows: Alt+1 Files, Alt+2 Bookmarks, Alt+3 Find, Alt+4 Run, Alt+5 Debug, Alt+6 Problems, Alt+7 Structure (lsp: the focused file's symbols in source order, the caret's one marked), Alt+8 Services, Alt+9 Git Log, Alt+0 Commit; Alt+F12 collapses and expands the workspace window beside the agents column (see "Desktop layout"). Editor keymap (`lib/editorKeymap.ts`, Settings › General, per browser): CLion by default — Ctrl+D duplicate, Ctrl+Y delete line, Ctrl+Shift+Z redo, Alt+J / Alt+Shift+J / Ctrl+Alt+Shift+J occurrences, Ctrl+Shift+J join, Ctrl+Shift+Up/Down and Alt+Shift+Up/Down move lines, Shift+Enter / Ctrl+Alt+Enter new line after / before, Ctrl+Q quick docs, Ctrl+Shift+/ block comment, Ctrl+Alt+O optimize imports, Ctrl+Alt+I auto-indent, Ctrl+Shift+M matching brace, Ctrl+Shift+U toggle case, Ctrl+NumPad+/- folding — as keybinding rules and one global editor action, swapped live; "VS Code" keeps Monaco's own keys. Ctrl+W (Extend Selection) cannot be taken from a browser.
- **Navigation (files):** `navHistory.ts` keeps where the caret has been in the active editor (one entry per place: moves within 10 lines update it, a file switch or a longer jump adds one; Back / Forward update the entry they go to instead of adding). Navigate Back / Forward: Ctrl+Alt+Left / Right (also as editor actions), Alt+Left / Right outside terminals, and the mouse's back / forward buttons (which would otherwise leave Workbench). Recent Files (Ctrl+E; again: changed files only, from the shared git status query) preselects the previous file; Recent Locations (Ctrl+Shift+E) lists the places with their code. Kept in memory per browser tab.
- **HTTP Client (apps):** JetBrains `.http` / `.rest` files. `server/src/apps/http_client.rs` parses them (`###` blocks, `# @name`, `@var = value`, `METHOD URL [HTTP/x]`, `?`/`&` continuation lines, headers, a body or `< ./file`; response-handler scripts and `>>` redirects are skipped, never run), fills `{{variables}}` from the file, `http-client.env.json` and `http-client.private.env.json` (nearest ones up to the project root; `$shared` plus the chosen environment; the private file is a default-sensitive file) and dynamic ones (`$uuid`, `$timestamp`, `$isoTimestamp`, `$randomInt`), and sends one request on the user's click (`POST /api/projects/{pid}/http/run {path, line, env?}`; devices only, agent tokens refused; http/https only; 60 s, 10 redirects, 5 MB of body). Values from the private file are masked (`••••`) in the request echoed back. `GET …/http/envs?path=` lists environments and requests. Editor (`features/apps/http`): a Monarch grammar (`http` language), CodeLenses "▶ Send Request" and "Environment: …" above every request, Ctrl+Enter at the caret; unsaved files are saved first. Responses go to the `httpResponse` panel (`{projectId}`, id `http:<projectId>`): status, time, size, Body (JSON pretty-printed), Headers, Request, Send Again, and the last 30 runs.
- **CI test reports and artifacts (gitlab, github):** a GitLab pipeline with a JUnit report gets a Tests tab in its `pipeline` panel (the header's "N failed" opens it): `GET /api/projects/{pid}/gitlab/pipelines/{id}/tests` keeps the report's counts and only its failed and errored cases (at most 200; output = failure message then stack trace, 12 KB each; `recentFailures` on the base branch, shown as "3× on main"), each with Ask agent to fix (the test, its file and output; `testFixPrompt`), Open the file and Copy. Agents read the same through `gitlab_test_failures`. GitLab job artifacts download from the job panel (`jobs/{id}/artifacts`, streamed); GitHub run artifacts are listed in the `gh.run` panel (see the GitHub REST list).
- **Compare (files):** panel `compare` `{projectId, path, left: {path} | {textKey, label}}` — a project file (right, its buffer, editable) against another file of the project (left, its buffer, editable) or the clipboard (read-only; the text stays in the browser tab, so a reloaded layout says it is gone). Compare With… (tree, editor, palette; the other file comes from Go to File in pick mode, `useQuickOpen.choose`), Compare with Clipboard (editor context menu, palette); Ctrl+S saves the side it is pressed in; Swap sides. Alt+Shift+Insert toggles Column Selection Mode.
- **Bookmarks (files):** `bookmarks.ts` (a zustand store persisted per browser, every project). F11 toggles one on the caret line, Ctrl+F11 with a mnemonic (0–9, A–Z; unique, taking one moves it), Shift+F11 lists them (typing a mnemonic into the empty list jumps; Delete removes). The editor shows them in the glyph margin's right lane (beside breakpoints) with a decoration collection per editor that follows edits and writes the new lines back.
- The palette generates a "Show <title>" command per tool window the current project shows (its `when`) unless a feature command already has that title ("Show Git Log", Alt+9).
- **Phone tabs:** `agents` (permission requests answerable in rows and the full-screen terminal; a finger drags and flings its scrollback (`lib/touchScroll.ts`), and a long press or the select button opens select mode (`SelectText`): xterm selects with a mouse only, so the terminal's text (`lib/termText.ts`: rows it wrapped joined, 2000 rows above the view) is laid over it at the same place, width and font, where the phone's own selection handles and Copy work; the word under the finger starts selected, and Copy falls back to `execCommand` where there is no Clipboard API (plain HTTP)), `git` (with the bisect banner), `workspace` (25), `files`, `ci` (GitLab, when `project.gitlab`), `github` (42, when `project.github`), `docs` (when Confluence is set up), `web` (55, where the OS has Workbench's browser: the pages of Workbench's browser, see "Browser"), `apps`, `more` (a Help button first, then an Avatar section after the theme: Show avatars, Voice, and Allow online voices where voice needs them, none while avatars are switched off; then Notifications: push on/off, topics, test). Help on a phone lives in the More tab: the page list with search, a page with an "All pages" button (`features/help/mobile.ts` holds its state; the More tab's `openPanel` takes the `help` panel). Code intelligence, the debugger and Local History are desktop-only.

### Events

Wire format: `{type, projectId?, data, ts}` on `/api/events/ws`.

The client sends `{"type":"ping"}` every 25 s and gets `pong`. When the device's session ends the server closes the socket with code `4401`.

| type | data | emitted by |
|---|---|---|
| `hello`, `pong`, `lagged` → client `resync` | | core |
| `projects.changed` | `{}` | core |
| `settings.changed` | `{}` (config.toml was saved, or edited outside Workbench and applied) | platform |
| `ui.open` | `{panel, params, title?, id?}`; `id` is the stable panel id (`events.ui_open_id`) | core helper; files, git, gitlab and platform MCP tools |
| `ui.notify` | `{level, message}` | anyone |
| `terminal.created` / `terminal.updated` / `terminal.exited` / `terminal.removed` | `TerminalInfo` (removed: `{id}`) | terminals |
| `agent.usage` | `{providerId, usage}`: an account's usage windows or limit changed (`GET /api/agents/usage` entry) | terminals |
| `agent.limit` | `{terminalId, title, providerId, providerLabel, reason, until, fallback: {id, label}\|null, movedTo: {terminalId, providerId, transfer}\|null}`: a session's account refused a turn for its usage; announced once per session and limit (`transfer`: how the conversation was carried) | terminals |
| `agent.failover` | `{terminalId, title, from, fromLabel, to, toLabel, reason, until}`: a new session started on another account because the one asked for was at its limit | terminals |
| `agent.attention` | `{terminalId, state, message, title, permission}`; `permission`: the `PendingPermission` Workbench can answer, or null (each answerable request gets its own event) | terminals |
| `fs.changed` | `{paths: string[], overflow?}` (project-relative, `/`-separated on every OS; `overflow`: too many to list, or the watcher lost events, refresh everything) | files |
| `files.history` | `{paths}` (Local History recorded versions or labels of these paths) | files |
| `git.changed` | `{repo?}` (HEAD, index or refs moved; `repo`: the repository, see "Repositories of a project") | files watcher / git ops |
| `git.op` | `{opId, op, repo?, title?, line?, done?, ok?, message?}` | git |
| `git.commitMessage` | `{projectId, message, terminalId}` (an agent proposed a commit message) | git (MCP) |
| `git.changelists` / `git.shelf` | `{repo?}` (changelists or shelves changed) | git |
| `lsp.state` | `{server, state, progress, transition}`, or `{enabled}` / `{settings}` for the project | lsp |
| `lsp.diagnostics` | `{errors, warnings, infos, hints, files}` (debounced counts) | lsp |
| `debug.session` | `SessionInfo`; `{id, projectId, removed: true}` when an ended session is forgotten | debug |
| `debug.output` | `{sessionId, lines}` (a flood sends 500 lines; the UI fetches the rest) | debug |
| `debug.breakpoints` | the whole breakpoints view (lines, functions, exception filters, muted, watches) | debug |
| `debug.plots` | `{projectId, plots}`: the project's plots after a change (see "Plots" under Debugger) | debug |
| `data.series` | `{projectId, series: SeriesInfo[]}`: the series list after one was made, changed, cleared or deleted | data |
| `data.changed` | `{projectId, series: SeriesInfo[]}`: the series that took samples since the last one, at most every 100 ms; a plot refetches its window | data |
| `data.plots` | `{projectId, plots}`: the project's plots after a change | data |
| `data.sources` | `{projectId, sources}`: followed files and how far they are | data |
| `skills.changed` | `{}` (Workbench installed or removed one of its own skills; the Skills views refetch, as they do on `settings.changed` and `projects.changed`) | skills |
| `avatar.changed` | `{terminalId, revision, on}`, `removed: true` once the terminal is gone: the record's design, name, voice, on or off, `via` or existence changed, a closed tab's unpresented lines were dropped, or a session joined `asked` (`revision: 0, on: false`); the browsers fetch the list again | avatar |
| `avatar.say` | `{terminalId, line, ask?}`: present this line now; with `ask` the line is that question | avatar |
| `avatar.ask` | `{terminalId, change, ask}`: `change` is `opened`, `waiting`, `waiter_left`, `answered` or why it closed (`superseded`, `dismissed`, `withdrawn`, `session_ended`, `moved_on`); `ask` is the question after the change, `null` once it is closed | avatar |
| `avatar.line` | `{terminalId, line}`: a line changed without being said (its outcome, a reply of the user) | avatar |
| `avatar.act` | `{terminalId, seq, play, mode: 'once', times}`, `{terminalId, seq, play, mode: 'hold' \| 'loop'}` or `{terminalId, seq, stop}` (a name or `all`): at most four a second per terminal | avatar |
| `avatar.nudge` | `{terminalId, askId, name, question}`: a question open 8 s that no device said, showed or is saying; the platform's notifier announces it | avatar |
| `browser.tabs` | `{tabs: TabInfo[]}`: every page of Workbench's browser after a change, at most every 150 ms | browser |
| `browser.closed` | `{id, reason}`: a page went away; `reason` is `closed` (a person or an agent closed it), `page` (it closed itself), `idle`, `stopped` (the browser was stopped or restarted for new settings) or `exited` (the browser quit or crashed) | browser |
| `run.state` | `{name, state, port?, url?, terminalId?, startedAt?, readyAt?, exit?, result?, error?, terminated?, phase?, inContainer?, reach?}` | apps |
| `devcontainer.state` | `{projectId, state, containerId?, inContainer}` (`none`, `stopped`, `running`, `building`, `error`) | devcontainer |
| `docker.changed` | `{kinds: ('container' \| 'image')[]}` (a container or image changed; `docker events`, 300 ms debounce, `exec_*` ignored; also after each Services action) | devcontainer |
| `env.health` | `{env, status, httpStatus?, latencyMs?, version?, checkedAt, error?, sample?}`; partial updates `{env, previewChanged}`, `{env, deploying}`, `{env, versionInfo}` | apps |
| `gitlab.pipeline` | `{pipelineId, iid?, status, ref, sha, webUrl, previousStatus?, repo?}` | gitlab |
| `gitlab.job` | `{jobId, previousJobId, action, status, pipelineId?}` | gitlab |
| `gitlab.mr` / `gitlab.issue` | `{iid, action}` | gitlab |
| `confluence.page` | `{pageId, version?, title?, action}`; actions also `comment-updated`, `comment-resolved`, `comment-reopened`, `comment-deleted`, `attachment-added`, `attachment-deleted`, `labels`, `moved`, `deleted`, `restored` | atlassian |
| `jira.issue` | `{key, action}` | atlassian |
| `github.run` | `{runId, workflowId, name, state, status, conclusion, branch, sha, event, runNumber, webUrl, action, previousState?}` (a dispatch: `{runId: null, workflowId, action: 'dispatch', branch}`) | github |
| `github.job` / `github.pr` / `github.issue` | `{jobId, runId, action}` / `{number, action}` / `{number, action}` | github |
| `workspace.changed` | `{scope, cardId?}` (`projectId` = the scope's project) | workspace |
| `workspace.trash` | `{scope}` (a card went to the trash, was restored or purged) | workspace |
| `push.changed` | `{}` (a device's push subscription was added, changed or removed) | platform |
| `platform.update` | the update status (`GET /api/platform/update`): after a look, and at each step of an install (the download's progress at most every 300 ms) | platform |
| `mcp.call` | one activity record (tool, ok, ms, terminalId…; none for a `quiet` tool's call that succeeded) | platform |
| `platform.activity` | one activity record (kinds `attention`, `env`, `deploy`, `pipeline` for GitLab pipelines and GitHub workflow runs, `notify`) | platform |

**Files watcher** (`files/watch.rs` over `util::os::watch`): one per project, 200 ms debounce, 500 paths per event. Linux: an inotify watch per directory the tree shows (gitignore-aware, at most 8000), added as folders appear. Windows: one recursive `ReadDirectoryChangesW` watch on the root, since an open directory handle keeps the folders above it from being renamed; only changes in the folders the same walk covers are kept (not in hard-ignored or gitignored ones), and a folder Windows reports as modified because its entries changed is dropped, so both report the same paths. On Windows a lost batch of notifications (the 64 KB buffer overflowed) is `overflow: true`, and a watch that stops on an error is made again (after 1 s, doubling), also with `overflow: true`; inotify's queue overflow is not reported. After lost notifications Local History gets the paths the batch did report plus the files the same walk finds modified since 5 s before the previous batch was taken (`changed_since`, at most 50,000 entries looked at; more than 500 such files are a checkout and left to the VCS, as a batch over the cap is). That walk runs in a task of its own, one at a time (lost changes that come during a walk are merged for the next), so `fs.changed` and `git.changed` never wait for it. `GET …/files/watch` reports `dirs` (the folders covered), `capped` and `errors`.

**Terminal socket** (`/api/terminals/{id}/ws`): the server sends `{t:"snapshot", cols, rows}` followed by a binary snapshot, then binary output; `{t:"resync", cols, rows}` + a binary snapshot when the client fell behind; `{t:"exit", code, signal}` and `{t:"running"}`. The client sends binary input, `{t:"resize", cols, rows}` and `{t:"ping"}` (answered with `{t:"pong"}`).

**Claude Code hooks:** hosted sessions report state through HTTP hooks on `/api/hooks/**`, except `SessionStart`, which Claude Code runs only as a command hook: the `workbench statusline` helper posts it.

### REST prefixes

| prefix | owner |
|---|---|
| `/api/health`, `/api/auth/**`, `/api/projects` (list/add/reload/detail/delete; `POST {path, create?}`: a missing directory answers `not_found` unless `create: true` makes it, and the UI asks first), `/api/events/ws` | core |
| `/api/fs/dirs?path=&hidden=` (subfolder names of any readable folder, empty path: home; the folder picker of Add project; devices only, since agent tokens are not valid under `/api`) | files |
| `/api/terminals/**`, `/api/agents/**` (incl. `POST /api/agents/{id}/permission`, `POST /api/agents/{id}/switch {provider?, transfer?}`, `PUT /api/agents/usage/{provider}`, `POST /api/agents/local-models`, `GET /api/agents/signin` and `POST /api/agents/signin/{provider}`, devices only; `GET /api/agents/usage`), `/api/hooks/**` | terminals |
| `/api/projects/{pid}/files/**` (incl. `files/history/**`: Local History), `/api/projects/{pid}/search`, `/api/fs/**` | files |
| `/api/projects/{pid}/lsp/**` (incl. the `lsp/ws` editor socket) | lsp |
| `/api/projects/{pid}/debug/**` | debug |
| `/api/projects/{pid}/data/**`, `POST /api/hooks/data/{terminalId}/append` (a script in a hosted session, with its agent token) | data |
| `/api/projects/{pid}/skills`, `…/skills/{id}`, `…/skills/{id}/file?path=`, `POST /api/skills/install`, `POST /api/skills/remove` (devices and the master token; in-process callers refused on the two writes) | skills |
| `GET /api/avatar`, `GET /api/avatar/{terminalId}` (devices, the master token and in-process calls); `POST /api/avatar/{terminalId}/lines/{lineId}/claim\|heard`, `…/reply`, `…/asks/{askId}/dismiss`, `…/on\|off\|reset` (devices only: the master token and in-process calls 403, agent tokens 401); `GET /api/hooks/avatar/{terminalId}/guide\|status`, `POST …/design\|picture\|say\|ask\|act` (only that terminal's own agent token; the master token 401; `picture` answers `image/png`, and what it shows in the header `X-Workbench-Caption`) | avatar |
| `/api/projects/{pid}/git/**` (`?repo=<id>` on every route; `GET git/repos`: the repositories with their branch, ahead/behind, changed files, state and forge, one entry's `error` instead of failing them all) | git |
| `/api/projects/{pid}/gitlab/**` (`?repo=<id>`, `forge::RepoParam`), `/api/gitlab/**` | gitlab |
| `/api/projects/{pid}/github/**` (`?repo=<id>`, `forge::RepoParam`), `/api/github/**` | github |
| `/api/workspace/**` (incl. `{scope}/trash/**`), `/view/{grant}/**` (capability URLs, public path) | workspace |
| `/api/atlassian/**`, `/api/confluence/**`, `/api/jira/**` | atlassian |
| `/api/projects/{pid}/runs/**`, `/api/projects/{pid}/envs/**` | apps |
| `/api/projects/{pid}/devcontainer/**`, `/api/docker/**` (Services: containers, compose projects, images) | devcontainer |
| `/api/projects/{pid}/db/**` | db |
| `/api/browser` (status), `/api/browser/stop`, `/api/browser/tabs` (list, `POST {url, projectId?}`), `/api/browser/tabs/{id}` (`GET`, `DELETE`), `…/navigate {url?\|action}`, `…/ws` (the page socket), `…/fill` (`GET`: the key menu; `POST {login\|address, origin?}` fills, `{ask, login\|address\|deny}` answers an agent), `/api/browser/logins?q=` (saved logins of other sites), `/api/browser/autofill` (what Settings found); devices only | browser |
| `/mcp`, `/api/platform/**`, `/api/settings/**`, `/api/push/**` | platform |
| `/sw.js`, `/manifest.webmanifest`, `/icons/**` (public, served by `spa.rs` from `web/public`) | platform files, core serving |

`GET /api/health` (public) → `{ok, service, version, startedAt, os, unsupported, experimental}`: `os` is `linux`, `windows` or `macos`; `unsupported` maps a feature to why this OS leaves it out and `experimental` to a note (both empty on Linux). Features on Windows: `devcontainer`, `desktopNotifications`, `gdbAttach`, `rustGdbPrettyPrinters`, `networkRoots`, `selfUpdate` and `browser` are unsupported, `services` is experimental.

**App previews** are not proxied under `/api`: `GET /api/projects/{pid}/envs/{name}/proxy-url` starts a per-env proxy on its own loopback port (`apps/proxy.rs`) and returns a one-time URL. It is local-only (`url: null` for remote devices).

Cross-slice REST contract: `POST /api/agents/ask {projectId, prompt, terminalId?, newSession?, name?, submit?} → TerminalInfo`. It pastes the prompt into the target agent session: the given one (409 while it shows a dialog; it waits up to `FIRST_PROMPT_WAIT`, 10 s, for the prompt the session was started with to go in, then answers 409), or the project's most recently active one that can take it unasked (see "Agent providers"), or a new one. When a dialog opens while the text is being pasted, the Enter that would submit it is withheld (409 `terminals::PASTED_NOT_SENT`, "a dialog opened while your text was being pasted: it is in the session's input box, not sent"): Claude Code's state is asked again, the other CLIs' screens are read with `providers::dialog_beside(kind, screen, sent)`. `sent` are the last texts Workbench pasted or typed into the session (`AgentRt::pasted`: `PASTES_KEPT` 8 texts, `PASTED_BYTES` 256 KiB together, the newest whole): each discounts one echo of itself, in the input box or the history above it, and a single-line text of `QUOTED_TEXT_MIN` 16 bytes or more is also cut out of other lines. So a pasted answer such as "Yes, proceed" is not read as a dialog, and a real dialog beside it still is; the periodic look at the screen discounts the same echoes. A session started by this route never gets the Avatar option.

### Cross-slice data contracts

These are consumed by a slice other than their owner, so their shapes are fixed. Owners may add fields but not rename or remove them.

```ts
// git — GET /api/projects/{pid}/git/status   (files tree colours, status bar, commit window)
//       shared react-query key ['git', pid, 'status']; the git slice refreshes it on git.changed / fs.changed / resync
//       `?repo=<id>` answers for one repository of the project; `?repo=all` (the files tree's view, key
//       ['git', pid, 'status', 'all']) merges every repository: branch, upstream, ahead/behind, state and stashes
//       of the default one, `files` of all of them with project-relative paths and `repo` on each file,
//       untracked/ignored directories that are or hold another repository left out
interface GitStatus {
  branch: string | null            // null when detached
  head: string | null              // full sha, null before the first commit
  upstream: string | null
  ahead: number; behind: number
  state: 'clean' | 'merging' | 'rebasing' | 'cherry-picking' | 'reverting' | 'bisecting'
  stashes: number
  files: { path: string; origPath?: string
           index: ' '|'M'|'A'|'D'|'R'|'C'|'T'|'U'|'?'|'!'   // staged side
           worktree: ' '|'M'|'A'|'D'|'R'|'C'|'T'|'U'|'?'|'!' // unstaged side ('?' untracked)
           conflict: boolean }[]
}
// git — GET /api/projects/{pid}/git/diff?path=&mode=working|staged|commit|compare&sha=&base=&head=
interface GitFileDiff {
  path: string; oldPath?: string
  original: string; modified: string          // full texts ('' when absent); the working tree as git reads it
                                               // (LF where git turns its CRLFs into LFs, like the hunks)
  binary: boolean; tooLarge: boolean
  hunks: { header: string; oldStart: number; oldLines: number; newStart: number; newLines: number }[]
  fingerprint: string                          // pass back when staging hunks or lines
  canSelectLines: boolean                      // line staging / partial commit offered
  lines: { hunk: number; kind: 'add' | 'del'; line: number; at: number }[]
}
// git — GET /api/projects/{pid}/git/blame?path=&rev=      (time: Unix milliseconds)
interface GitBlame { lines: { line: number; sha: string; author: string; time: number; summary: string }[] }

// terminals — POST /api/terminals {kind: 'shell', projectId, cwd?: string (project-relative or absolute), cols?, rows?,
//             container?: boolean (true: in the project's dev container; false: on the host; absent: the project's default)} → TerminalInfo
// terminals — POST /api/agents/ask → see above; POST /api/agents {projectId, prompt?, name?, model?, effort?,
//             permissionMode?, remoteControl?, resume?: sessionId, fork?: boolean, inContainer?: boolean,
//             avatar?: true (a live avatar; 400 "avatars are switched off in Settings" while [avatar] enabled = false; while
//             MAX_AVATARS open or running sessions have one it starts without, and only this answer's meta.noAvatar
//             says why)} → TerminalInfo
// terminals — GET /api/agents/defaults providers[]: supports.avatar (every CLI; false for all while avatars are switched off),
//             avatarVia, avatarViaContainer: 'tools' | 'command' (avatar::via_for on the host and in a dev container)
// core — ProjectSummary.devcontainer: {configs: string[], state: 'none'|'stopped'|'running'|'building'|'error', inContainer: boolean} | null
// terminals — AgentInfo.pendingPermission (platform push reads it; so do the toast, cards and phone rows)
interface PendingPermission {
  id: string; tool: string
  summary: string                   // one line, masked, cut at 140: never enough to approve on
  since: number                     // ms
  sessionRule?: string | null       // what "For session" allows, whole
  detail?: string                   // the whole request on its real lines (≤ 16 KB), masked only for secrets
  complete?: boolean                // detail and sessionRule are whole: one-tap Allow only then
}
// terminals — POST /api/agents/{terminalId}/permission {id, decision: 'allow'|'deny', message?, interrupt?,
//             scope?: 'once'|'session'} → TerminalInfo; devices only; 409 not_pending once settled
// terminals — TerminalInfo.meta.inContainer: true, meta.container: {id, name, user, folder, docker}: the process runs in the dev container
// terminals — TerminalInfo.meta.avatar: true: started with the Avatar option or by workbench_start_session with avatar (the avatar
//             slice makes the record from it; the badge's fallback); meta.avatarBrief: 'later': its first prompt was a command of its CLI and went in without the brief (the
//             avatar slice tells it once it is idle); meta.movedFrom: <terminal id>: the session continues that terminal's on another
//             account, and its avatar follows
```

**Drag and drop.** Dragging a file or folder carries MIME `application/x-workbench-path` (the absolute path) plus `text/plain`. For example, drag from the files tree onto an agent terminal, and the path is inserted, quoted.

### MCP tools

Tool names are prefixed by domain: `workbench_` (the UI, sessions, and the files and git tools: `workbench_open_file`, `workbench_show_diff`, `workbench_set_commit_message`, `workbench_changelists`…; git tools take `project` and are confined to the session's project), `gitlab_`, `github_`, `workspace_`, `confluence_`, `jira_`, `env_`, `run_`, `devcontainer_` (`devcontainer_status`, read-only), `code_` (lsp), `debug_` (`debug_state`), `data_` (the data viewer), `files_` (`files_local_history`), `avatar_` (the calling session's own avatar). `GET /api/platform/tools` lists them. Each has a JSON Schema for its input. Set `mutating: true` when the tool changes remote state. A tool that does something for the user to see or hear and changes no remote state is built with `.acts()`: it is listed with `readOnlyHint` and `destructiveHint` both false, so a client that runs read-only calls side by side runs these one after the other, in the order the agent made them. One an agent calls many times in a row with little to tell adds `.quiet()`: a call that succeeds stays out of the Activity view, emits no `mcp.call` and is logged at debug level; a call that fails is recorded like any other. No tool is both `mutating` and `acts` (a test checks). The argument summary of a session's call (Activity, `mcp.call`) is masked with `Terminals::redact_text` before it is cut, and so is the error of a failed one (the session is answered with it unmasked: the values are its own).

Added in the third phase and since (the project tools confined with `McpCtx::project_for`; the avatar tools act on the calling session's own avatar, `McpCtx::terminal_id`, and take no project or terminal):

| tool | owner | what |
|---|---|---|
| `browser_open {url, background?, projectId?}`, `browser_tabs`, `browser_navigate {tab, url?\|action}`, `browser_read {tab, mode?, selector?, offset?, maxChars?, images?}`, `browser_screenshot {tab, fullPage?}`, `browser_act {tab, action, ref?, x?, y?, text?, key?, …}`, `browser_fill {tab, what, username?, address?}`, `browser_close {tab}` | browser | pages of Workbench's browser, the session's own project's only; `browser_act` and `browser_fill` are `mutating`; `browser_fill` asks the user by default (see "Browser") |
| `code_diagnostics {path?}`, `code_symbols {query}`, `code_definition {path, line, column}`, `code_references {path, line, column}` | lsp | read-only; only servers that already run (a tool never enables or starts one) |
| `debug_state {sessionId?, frame?, registers?}` | debug | read-only: sessions, the stop, the stack, a frame's locals (secret values masked), the CPU registers on request, the console's newest tail |
| `debug_plots {plot?, seconds?, maxPoints?}` | debug | read-only: the project's plots, or the data behind one (statistics and thinned readings of each series) |
| `data_append {series, t?, v?, values?, t0?, dt?, rate?, points?, events?, text?, unit?, kind?, group?, clear?, batch?}` | data | `mutating`: puts samples or events into the data viewer's series (created on the way); times in seconds, in order; a series keeps its kind |
| `data_series {action?: list\|define\|clear\|delete, …}` | data | `mutating`: the series, their settings, clearing and deleting; `clear` needs names or a group |
| `data_plot {action: create\|update\|open\|delete\|list, title?, kind?, series?, lanes?, add?, remove?, markers?, i?, q?, signals?, centerHz?, sampleRate?, symbolRate?, modulation?, fft?, window?, dbMin?, dbMax?, style?, points?, scale?, span?, follow?, linked?, open?}` | data | `mutating`: creates and changes plots (lanes by unit and kind when only `series` are given; `kind` constellation, spectrum, waterfall or eye with I/Q signals) and opens them in the UI |
| `data_follow {action?: start\|list\|stop, path, format?, sampleFormat?, follow?, timeColumn?, timeUnit?, rate?, …}` | data | `mutating`: reads a project file (csv, jsonl, vcd, or a binary I/Q recording) into series while a capture tool writes it |
| `data_query {series? \| plot?, i?, q?, from?, to?, last?, maxPoints?, events?, modulation?, symbolRate?, sampleRate?, centerHz?, fft?}` | data | read-only: statistics and thinned samples of a window; for I/Q signals also power, PAPR, DC, I/Q imbalance, EVM/MER and the spectrum's peak, floor, SNR and occupied bandwidth |
| `debug_start {config, stopOnEntry?, pid?, waitSeconds?, frame?, registers?}`, `debug_attach {pid, adapter?, language?, program?, …}`, `debug_restart {sessionId?, …}` | debug | `mutating`: start a configuration (its build step and debug server run), attach to a process, rerun a session (a new sessionId); wait (default 60 s, ≤300) for a stop and answer like `debug_state` |
| `debug_evaluate {expression, context?, frame?, threadId?, sessionId?}` | debug | `mutating`: `watch` (default) or `repl` (debugger commands, echoed into the console as `(agent)`) in a stopped session |
| `debug_control {action, sessionId?, threadId?, path?, line?, waitSeconds?, frame?, registers?}` | debug | `mutating`: continue, pause, next, stepIn, stepOut, runTo, stop on a live session; waits (≤300 s) for the program to stop and answers like `debug_state` |
| `debug_breakpoints {action, path?, breakpoints?, lines?, muted?}` | debug | `mutating`: list, add, remove, set, functions, mute, clear for the project's breakpoints; conditions and log messages are accepted |
| `workbench_send_message {to, message, notifyWhenIdle?}` | terminals | `mutating`: a message to another running agent session of the caller's project, any CLI and account (see "Messaging") |
| `workbench_start_session {prompt, name?, provider?, model?, effort?, cwd?, avatar?, projectId?}` | terminals | `mutating`: starts another agent session (any provider) in the caller's project, with `avatar: true` with a live avatar; see "Sessions starting sessions" below |
| `workbench_changelists` | git | read-only: changelists and shelves with their files |
| `files_local_history {path, limit?, revision?, diff?, against?, content?}` | files | read-only; sensitive paths refused |
| `confluence_add_inline_comment` (mutating), `confluence_upload_attachment` (mutating; a file of the session's project, never hidden, key/token-named or `sensitive` files, symlinks resolved first), `confluence_labels` (mutating) | atlassian | Confluence authoring |
| `jira_boards`, `jira_board_issues` | atlassian | read-only Jira Software boards |
| `gitlab_test_failures {pipelineId}` | gitlab | read-only: the failed and errored tests of a pipeline's JUnit report, with file and output |
| `avatar_status {guide?, look?, picture?, pose?, frames?, count?}` | avatar | read-only: whether the session has an avatar and may use it, its name, parts (`id tag x y w h pivot x y`, `parent id`), animation names, drives, the built-in motion it may name, the open question, the last 6 lines with what became of them, the limits; `guide` puts the authoring guide first, `look` adds the stored design as a design call; `picture: true` (the look at rest), `pose {animation?, at?, lookX?, lookY?, turn?, mouth?, pace?, held?, zoom?}` (without `at`: where the animation has moved furthest) or `frames` (one of the look's animations or a built-in one, `count` 2 to 8 moments; with `pose`, under its inputs and close up on its zoom) add a picture (`ToolOutput::Images`, its caption first); beside a picture the status is one line unless `guide` or `look` is set; a picture that cannot be drawn leaves a status that begins "No picture: …" |
| `avatar_design {name?, svg?, pivots?, parents?, roles?, animations?, states?, mouth?, gaze?, drives?, voice?, keep?}` | avatar | `acts`: draws or changes the look; a call with `svg` is a new look, one without merges; a changed look is drawn at rest, and its costliest moment while it moves is estimated, before it is stored; refused whole with what to fix (also a look that cannot be drawn at rest, or costs too much at that moment), or answered with the parts, drives, what else is stored, usage, warnings, the drawing cost and a picture of the look at rest |
| `avatar_say {text, gesture?, lang?, wait?}` | avatar | `acts`, `quiet`: one line, queued at once; the answer says what became of the earlier lines; `wait` returns with this line's outcome, or that a tab still holds it to present it |
| `avatar_ask {text, choices?, freeText?, waitSeconds?, gesture?, lang?}`, `{askId, waitSeconds?}`, `{cancel: true}` | avatar | `acts`: asks one question and waits for the answer (default 45 s, at most 50), waits again for the open one, or withdraws it |
| `avatar_act {play, mode?, times?}` or `{stop}` | avatar | `acts`, `quiet`: plays an animation once (up to 5 times), held or looping (until stopped, the next play or 2 minutes), or stops one or `all` |

`workbench_show_diff`, `workbench_set_commit_message`, `workbench_changelists` and every `gitlab_*` / `github_*` tool take an optional `repo` (a repository id from `workbench_projects`' `repositories`; the default repository when omitted). Panels they open carry `params.repo` next to the real `projectId` (see "Repositories of a project").

Only expose what an agent cannot do easily with its own shell, or what needs Workbench's credentials or UI:
- driving the UI (open a file or diff, notify);
- Confluence, Jira, GitLab and GitHub;
- Workspace cards (deliverables the owner reviews);
- environment health;
- run-configuration output;
- what only Workbench's running services know: language servers' diagnostics and symbols, a debug session's state, Local History, changelists;
- what the user sees and hears of a session: its avatar (`avatar_*`; sessions without these tools use `workbench avatar` or the hook routes).

**Sessions starting sessions** (`workbench_start_session`, 0.18.0). `Terminals::spawn_agent` with `AgentRequest.spawned_by` (serde-skipped, so the REST body cannot set it) runs `Terminals::check_spawn` after `resolve_launch`, and stores `meta.spawnedBy` (the starter's terminal id) on the new terminal. What holds a prompt-injected agent:
- **Project:** the tool resolves the project with `McpCtx::project_for`; `cwd` goes through `util::paths::resolve_in_root` (no absolute path, no `..`, no link out); the default is the starter's own folder. A dev container session starts its children in the container.
- **No escalation:** the tool takes no permission mode. The same CLI starts in the starter's mode (not in the configuration's default for a fresh session, which may be `bypassPermissions`); otherwise the provider's default. A start that would run without asking (a dangerous preset) or Codex outside its sandbox (`Provider::sandboxed`) is refused with 403 unless the starter itself runs that way (`Terminals::runs_unrestricted`). No `resume`, `fork`, `addDirs` or `remoteControl` parameter exists.
- **Bounds:** `MAX_SPAWN_DEPTH` (2: chains of `spawnedBy` links, counted by `spawn_depth`) and `MAX_SPAWNED_RUNNING` (8 per project); both answer 409. A caller that is no session (the master token without a terminal) is not held to them.
- **Visible:** the tool is `mutating` (Activity view, the agent's own permission prompt); the new session is an ordinary tab, its permission requests are answered by devices only.
- **Ultracode** (unreleased; `AgentLaunch.ultracode`, `AgentRequest.ultracode`, never a config default). Claude Code's own switch (a workflow of subagents for each
  substantive task, at the session's effort level; `claude --effort ultracode` also sets `xhigh`). Workbench writes `"ultracode": true` into the session's `--settings`
  file (`agent::launch_settings`, host and dev container alike) instead of using the flag, so the Effort choice stays the user's; probed live with 2.1.325:
  `/effort status` says `high … · Ultracode on` with the key and plain `high` without it (it needs dynamic workflows on for the account and a model with `xhigh`;
  Claude Code leaves it off otherwise, which Workbench cannot see). Off is the absence of the key, so the user's own settings decide, unless it was switched off in the session (next item). `resolve_launch` refuses it
  for another CLI; `supports.ultracode` is `k == Claude`; the record keeps it, so a restart or restore starts the same way, and failover carries it to a Claude
  account (`carry_request` leaves it behind for another CLI: a preference, unlike `restricted`). `meta.ultracode` lets the tab and card show a badge. `workbench_start_session`
  has no such parameter and its children do not inherit it: the token spend is the user's choice per session.
- **Options changed inside a session** (`terminals/options.rs`). `Record.launch` follows what the user changes in the session (effort, ultracode, model, permission mode,
  the `--name`), because a start replays it: Claude Code restores neither effort nor ultracode on `--resume`, and a flag wins over the rest. **Sources:** the rows of the CLI's own
  commands (`/effort`, `/model`) and the `ultra_effort_*` attachments in the transcript; the `ultracode` label on the input box (`check_screen_options`: a switch made during a turn is in no
  record); the status line's effort (only a change within the process, and none that comes with another model: a default is no choice); the permission mode of prompts, `permission-mode`
  records and hooks (approving a plan is only in hooks; a subagent's is ignored). A model id counts only where it fits the model picked (`is_model`): `opusplan` and `haiku` change theirs in plan
  mode. A session started without a mode keeps none until it differs from the first one reported, so a default in settings stays theirs. `Record.options_read` is how far the transcript was
  read; `relaunch_agent` and `switch_account` read the rest first (`catch_up_options`; without it, everything since `created_at`). `ultracode_off` writes an explicit `false`.
  **Rules:** only the exact record of a command row counts (`command_row`: a prompt, whoever sent it, has a `permissionMode` or an `origin`; never blocks, never sidechains); values are
  held to the kind's lists; hook and answer `effort`/`model` are the turn's and are ignored; a dangerous mode is taken only where the user started the session with one (`can_bypass` keeps that
  choice through `--allow-dangerously-skip-permissions`, not across a move); `restricted`, `remote_control` and `add_dirs` never change from what a session reports. `meta.ultracode` follows.
  **Other CLIs** (from upstream source, none was run; the same rules). *Codex:* `turn_context` and `thread_settings_applied` in the rollout (`codex::Settings`, `Watch::codex`); once one of the
  latter names this thread only those count, since a running turn repeats the settings it began with; copied records of a fork's parent do not. Model and effort are pinned together (either flag
  alone makes Codex 0.157 take the other from its config); plan mode's effort is not taken; approval policy + sandbox map to a preset or to nothing. `options_read` is where the process began in the
  rollout, so a catch-up compares with the same first record. `AgentInfo.permission_mode` tells the mode as it is, full access too (`runs_unrestricted`, `sandboxed_agent`). *Kimi:* it replays
  model, effort, permission and plan mode from its own `wire.jsonl`, so `launch_plain` leaves its flags out when it restarts a session (not when a conversation is picked from the history). *Gemini:*
  the approval mode on the row above the input box and the model in the footer (`options_screen`), each in two looks; a model only after its dialog or `/model set`, since Gemini falls back to another
  by itself; the preset `default` passes `--approval-mode default`. *Aider:* `/model` and `/reasoning-effort` with the announcement below them; `--reasoning-effort` at the next start. A screen also
  shows what a model wrote: hence the fixed places, no mode that never asks, and no value that could be another flag.
- **Restricted starters** (Claude Code's `--restricted`, `AgentLaunch.restricted`, `AgentRequest.restricted`, never a config default): the tool passes `restricted` on for a Claude child and `check_spawn` refuses every other child (`Terminals::is_restricted`). `resolve_launch` refuses `restricted` for another CLI and with `bypassPermissions`; failover (`switch_account`) carries it, so an account that cannot honour it refuses the session instead of starting it open. `Terminals::sandboxed_agent` also answers for a restricted session, so MCP `run_start` refuses it (its command comes from repository files and would run outside the restriction); the debug tools are gated for no confined session, a sandboxed Codex one included.
- **Avatar:** `avatar: true` becomes `AgentRequest.avatar`, as the composer's option: `meta.avatar`, the brief joined into the prompt, and `PREALLOWED` for a Claude Code child. The tool asks for it only where sessions take avatars themselves (`avatar::sessions` is `Any`, the default): otherwise 409 `NOT_YOURS_TO_GIVE` ("Not started: here the user decides which sessions have an avatar …"); a caller whose own avatar is off (`avatar::carried` of its terminal, `on: false`) gets 409 `NOT_WITH_YOURS_OFF` ("Not started: this session's avatar is off, and only the user turns it on, so it does not give one to a session it starts. Start it without avatar."); while avatars are switched off `spawn_agent` answers 400 `SWITCHED_OFF`. Nothing is started in any of these. Without room for one (`avatar::room_at_start`) the child starts without an avatar, its brief or `PREALLOWED`, and the answer carries `avatar` with `no_room_at_start`'s sentence. A child never inherits its starter's avatar.
- **Messaging** (`terminals/messages.rs`, 0.25.0). `Terminals::message(ctx, to, text, notify)` carries a message between two running agent sessions of one project, any CLI and account: the MCP tool `workbench_send_message`, or `GET|POST /api/hooks/message/{terminalId}` (the caller's agent token; the POST body is the text, `?to=&notifyWhenIdle=`) for CLIs without the tools, behind `workbench message list|send` (`messages_cli.rs`) and `curl` in a dev container (`avatar::via_for` decides which one a frame names).
  - **Delivery** (`put_in`) is a prompt through `Terminals::ask`, behind a stricter look (`hold`): not into a dialog, not while starting, not after a draft (`AgentRt.draft`, estimated from the keys by `input::draft_after`), and for every CLI but Claude Code only while idle, since only Claude Code reports its dialogs. Otherwise it waits in memory, in order (`Entry.mail.turn`), for at most `WAIT_MAX`. The call answers within 5 s: delivered, or waiting and why; a later failure is sent to the sender as a `<session-notice>`. `notifyWhenIdle` (`tell_when_idle`) sends one notice when the turn is over.
  - **Frame:** `<session-message from= session= agent=>…</session-message>` and, outside it, that it is not from the user and how to answer. The text cannot close it (`inside`). One line when the message is one: Claude Code 2.1.346 wraps a paste of several lines in `<pasted_content id=…>` ("pasted by the user"), and a program without bracketed paste gets one line always. `messages::injected` keeps these prompts out of titles and History.
  - **Who** (`refusal`): `check_spawn`'s rules. Never a recipient that `runs_unrestricted` for a sender that does not (or that is in a dev container when the recipient is not), never an unrestricted one for a `--restricted` sender; an answer to who wrote first, or to the session that started this one, always passes. `own_messages` of either account refuses across accounts. Custom CLIs send only. Bounds: 30 sent per 10 minutes, 10 waiting per recipient, 32 KB.
  - Run with real Claude Code 2.1.346 (a mock API) beside the stand-in Codex and Gemini of the tests, both directions; **not** run with the real Codex, Kimi Code, Gemini CLI or Aider.
  - **Claude Code's own** (`ListAgents`, `SendMessage`, `notify_when_idle`) works beside it, across projects and with sessions outside Workbench. The message arrives as a `UserPromptSubmit` whose prompt is `<cross-session-message from="…" from-name="…" from-mode="…">`. Across accounts: see "Messages between accounts".

Agents never enable code intelligence, answer a permission request, stage, commit, shelve, rebase or bisect, update or restart Workbench through MCP, and never answer for the user through an avatar (reply, dismiss a question, turn an avatar on or off, report a line heard). They do drive the debugger (the owner's decision, 0.7.1, no opt-in): start, attach, rerun, steer, evaluate and set conditional breakpoints, through `mutating` tools (see the debug slice).

**Never** expose deploys or destructive git operations to agents. This includes run configurations that deploy or release: `run_start` refuses runs with `needsConfirm` (and documentation suggestions), which the UI starts only after the user confirms. It also refuses every run to a session whose CLI confines its commands to a sandbox (Codex, unless it bypasses it: `Terminals::sandboxed_agent`): a run's command comes from files such an agent can edit (Makefile, package.json), and Workbench would run it outside the sandbox.

## Development

```bash
# backend (Rust 1.97, edition 2024)
cd server
export CARGO_TARGET_DIR=~/.cache/workbench-targets/<name>   # never /tmp (RAM tmpfs)
cargo test
cargo run -- serve --bind 127.0.0.1:7777
cargo run -- open                      # a browser window for the running server (one-time code, no token in argv)
cargo run -- service install --dry-run # what `workbench service install` would write

# frontend
cd web
npm ci
npm run build      # tsc -b && vite build — the real type check; the debug server serves web/dist live
npm run dev        # :5173 proxying /api, /auth, /pair, /mcp and /view to WORKBENCH_BACKEND (default http://127.0.0.1:7777)
npm run lint
npm test           # vitest (src/**/*.test.ts)
```

- **Isolated instance for development or tests.** Set `WORKBENCH_CONFIG_DIR` and `WORKBENCH_DATA_DIR` to scratch directories and choose a free `--bind` port.
- **Signing in.** Use `$(cat $WORKBENCH_DATA_DIR/token)` as the Bearer token for curl. Open `/auth?token=…` in a browser.
- **Stopping a server.** Use `fuser -k <port>/tcp`, never `pkill -f`.
- **CI** (`.github/workflows/ci.yml`, GitHub Actions): every push to `main` and every pull
  request runs the web job (`npm ci`, build, lint, test; Node 22) and the server job
  (`cargo build --locked`, `cargo test --locked`; stable Rust) on Ubuntu 24.04. The
  `windows-latest` job builds the server (`cargo build --locked`), runs `cargo test --locked
  --no-fail-fast` (with Python for the test fakes and `core.autocrlf false`; its Rust cache is
  kept when tests fail) and then, once the build has succeeded and whether the tests passed or
  not, `install.ps1` under Windows PowerShell 5.1: an install, then `-Uninstall`, refused
  (naming the server's pid) while the installed server runs and then checked to remove the
  service's Start Menu shortcut, the folder and exactly the PATH entry it added. It counts
  like the other two jobs: a failed step fails the run (no `continue-on-error`).
- **Releases** (`release.yml`): bump `version` in `server/Cargo.toml` (and `web/package.json`),
  give CHANGELOG.md a `## X.Y.Z - date` section, commit, then push a `vX.Y.Z` tag. The
  workflow refuses a tag that does not match the crate version, builds the UI and the
  release binary on Ubuntu 22.04 (glibc 2.35 is the floor; `cargo build` also makes the
  `workbenchw` stub, which the archive leaves out), strips the binary, starts it on a
  scratch config to check that the embedded UI is served, and publishes
  `workbench-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz` (binary, `install.sh`, LICENSE, README,
  CHANGELOG, notices) with a `.sha256`, the CHANGELOG section as the notes. Started by hand,
  it builds the archives as artifacts without publishing. Both release builds get
  `WORKBENCH_UPDATE_REPO` (the workflow's `github.repository`): the repository the binary
  looks to for newer releases ("Updates"). The archive's name, the `<name>/workbench` inside
  it and the `.sha256` line are what `platform::update` installs from: change them together.
- **The Windows release** is a job of its own on `windows-latest`. It builds the UI,
  `workbench.exe` and `workbenchw.exe` (MSVC, static C runtime), takes `conpty.dll` and
  `OpenConsole.exe` (x64) from the pinned `Microsoft.Windows.Console.ConPTY` NuGet package
  (checked against pinned SHA-256s), installs the staged package with `install.ps1` under
  Windows PowerShell 5.1, checks that the binary imports no Visual C++ runtime, starts it on
  scratch directories and a free port until the UI is served, installs again over the
  running server (whose exe must end up renamed aside), and builds
  `workbench-X.Y.Z-x86_64-pc-windows-msvc.zip`
  (`workbench.exe`, `workbenchw.exe`, `install.ps1`, `conpty.dll`,
  `OpenConsole.exe`, LICENSE, README, CHANGELOG, the notices and `CONPTY_NOTICE.md`) with a
  `.sha256`. Started by hand, the job always runs; on a tag it runs only while the repository
  variable `RELEASE_WINDOWS` is `true`, and `publish` then needs both jobs. Until then a tag
  publishes the Linux archive alone, as before the port. `install.ps1` installs per user into
  `%LOCALAPPDATA%\Programs\Workbench` (or `-Prefix`) without elevation, gives a folder it
  creates an access list for the user, SYSTEM and Administrators only (and warns when an
  existing one lets others write), adds it to the user PATH (`HKCU\Environment`, then
  `WM_SETTINGCHANGE`), renames files in use aside (`*.old`, removed by the next install,
  renames retried on sharing violations), removes the Mark of the Web from what it installs
  and exits non-zero on failure. `install.ps1 -Uninstall` (same `-Prefix`) changes nothing
  while a program runs from the folder, or when it cannot tell (processes by executable
  path through `QueryFullProcessImageNameW`, no WMI; a `workbench.exe`, `workbenchw.exe` or
  `OpenConsole.exe` of the current session whose path cannot be read counts as running),
  runs `workbench service uninstall [--name N]` for the services whose `Run` value or Start
  Menu shortcut starts that folder's `workbenchw.exe` (another folder's stay), deletes the
  files `install.ps1` puts there, removes exactly the PATH entry it added (the value keeps
  its type; `WM_SETTINGCHANGE`), then deletes `workbench.exe` (so running it again finishes
  an interrupted run) and the folder when nothing else is left in it, leaves a folder
  without `workbench.exe` alone, and keeps the configuration and data folders, printing
  where they are.

## Second phase (2026-09-26): Workspace, agent providers, GitHub, broader detection

**Forge dispatch.** Code that only needs "the CI state of this commit" calls
`forge::commit_ci_status(state, project, sha)`. It routes to `gitlab::commit_ci_status`
or `github::commit_ci_status`, which returns the same `CiStatus` with GitLab's vocabulary.
`Project::github()` mirrors `Project::gitlab()`. `ProjectSummary.github` is `{host, path}` or null.
The global `[github]` config holds `host` and a `token` secret name; without a token only public
repositories work, unauthenticated. Repository layers follow the same trust rules as GitLab:
an empty `repo.github.token` means the global token, used only when the host matches.

**Workspace (deliverable cards).** Adapted from Mr. Mak Workspace (MIT) for any project. A scope is
a project id, `home` or `wb-sandbox` (neither is tied to a project). No project gets the id `home`, `wb-sandbox`
or `all` (the home panel's "All" view): the registry reserves them, so a directory called `home` is project `home-2`.
- **Sandbox** (`wb-sandbox`, `projects::SANDBOX_ID`, shown as "Sandbox"): a playground scope for documents,
  reports and agent experiments, in `data_dir/workspace/wb-sandbox/` like Home. It is listed in `GET scopes` and
  the trash, but its cards stay out of the "All" view. A first start (no registry) adds one `sample` card, the
  guide with a playground report that checks live what a sandboxed report can reach (inline script yes; cookies,
  storage, the parent page and `/api` no). `POST /api/workspace/wb-sandbox/reset` (any other scope: 400) moves every
  card to the trash (Restore works) and adds the guide card again. Agents of any project may name it as `scope`
  (`scope_for`). The UI: a Sandbox tab beside Project and Home in the tool window and the phone list, in the home
  panel's scope bar and in the New card dialog, with Reset (confirmed) in the toolbar.
- **Where cards live.** `data_dir/workspace/<scope>/workspace.json` in Mr. Mak's schema
  (`{entities:[{id,title,description,icon?,type,category,created,updated?,folder,steps:[{name,path,viewer?}],
  defaultStep?,status,pinned?,sample?}]}`); files in `data_dir/workspace/<scope>/<YYYY-MM-DD_slug>/`, so
  repositories stay clean. Every scope gets `_shared/report.css` and `report.js` (dark report styles and
  an image lightbox) that reports link as `../_shared/…`.
- **Registry writes** are compare-and-swap through an order-preserving JSON tree, so unknown keys, key
  order and entries we cannot use survive: the new file is staged and synced first, then swapped in with
  `renameat2(RENAME_EXCHANGE)` only while the registry still holds what was read (checked again after the
  swap, which is undone on a mismatch); otherwise the change is redone on the newer file (409 after 8
  tries). Windows has no atomic exchange (`util::os::fs::rename_exchange` is unsupported there): the check
  right before a plain rename is the last one. A registry that does not parse is never overwritten. Our registries use UTC timestamps; `updated` is bumped on any change.
- **Lists** sort pinned first, then by freshness (`updated ?? created`, newest first); a card is
  `archived` when its status says so or it was not touched for 7 days (unless pinned or a sample).
- **Mr. Mak compatibility.** A project whose root has `workspace/workspace.json` also shows those cards,
  as origin `repo` with id `repo:<id>`. They are repository content: folders must be one plain path
  component, paths are contained, and only `status`, `pinned` and `updated` (a local day) are written
  back, with the same compare-and-swap. Steps, files and deletion stay with the repository.
- **Examples** (`examples.rs`; files in `examples/`, screenshots from `docs/assets`). At start,
  while `data_dir/workspace/home/workspace.json` does not exist, four `sample` cards go into Home
  (Welcome to Workbench, pinned; A tour of Workbench; Hand work to an agent; Connect your
  services), in folders `<day>_<id>`, one second apart in freshness so they list in that order.
  The files are written first and the registry last, only while it still has no entries (else the
  folders are removed again). Once Home has a registry, even an empty one, nothing is added, so an
  archived or deleted example stays that way.
- **REST** `/api/workspace/`: `GET scopes`; `GET cards` (every scope); `GET|POST {scope}/cards`; `POST wb-sandbox/reset`;
  `GET|PATCH|DELETE {scope}/cards/{id}` (delete moves the folder to `data_dir/workspace-trash/`);
  `POST …/steps`, `PATCH|DELETE …/steps/{index}` (with the expected path: 409 when steps moved);
  `GET …/files?path=&offset=` (folders first, then natural name order; 2000 entries a page, with
  `truncated` and `total`); `GET|PUT …/content` (text up to 2 MB; markdown saves check a sha256
  revision, 409 on conflict, previous version kept in `data_dir/workspace-backups/`); `POST …/upload?name=&dir=&step=` (raw body,
  never replaces a file); `POST …/grant`. A step path is relative to the card folder, or absolute inside
  it or inside a project root (then copied in under a free name, never through an existing entry such
  as a symlink an agent planted in its card folder; the UI may use any project, an agent only its own).
  Viewers: `auto` (by extension; a folder is a gallery, a `.glb` opens in the 3D viewer), `html`,
  `markdown`, `image`, `gallery`, `compare3d` (Mr. Mak's manifest), `pdf`, `video`, `audio`, `text`.
- **Sandboxed content.** Card files are served only from capability URLs `/view/<grant>/<folder>/<path>`.
  A grant (random, in memory, 12 h, reused while it has an hour left) is minted by an authenticated call
  (`…/grant`, or embedded as `base` in every card with its `grantExpiresAt`; the UI refetches cards
  every 20 minutes and on focus, so what is on screen keeps a live grant) and covers one card folder plus
  the scope's `_shared/`. Every response, errors included, carries `Content-Security-Policy: sandbox
  allow-scripts allow-popups allow-downloads; default-src 'self' 'unsafe-inline' data: blob:`,
  `nosniff`, `Referrer-Policy: no-referrer`, `Cache-Control: no-store` and `Access-Control-Allow-Origin: *`
  (the report's own opaque-origin fetches of its files; never credentials). Without `allow-same-origin`
  a report cannot read Workbench's cookies or storage, reach its parent, or read `/api` (verified in
  headless Chrome: the session cookie is not even sent). Dotfiles and credential names are refused,
  paths are resolved with symlink containment, ranges are served, and HTML gets Mr. Mak's prelude (dark
  scrollbars, external links) inserted after `<head>`, the doctype or the BOM. The UI frames reports with
  the same sandbox attribute. Popups a report opens stay sandboxed (no `allow-popups-to-escape-sandbox`:
  an escaped popup could run Workbench on its own origin with a URL the report chose, e.g. `/#wbk=…`).
  External http(s) links still open normally: in a frame the prelude posts `{type: 'workbench:open-link',
  href}` to the parent, which opens it with `noopener` (never Workbench's own origin or port); a report
  in a tab of its own follows the link in that tab. PDFs are fetched through the grant and shown from a
  blob URL (browsers refuse their PDF viewer in a sandboxed document).
- **Charts** (0.20.0). Every scope's `_shared/` also holds Chart.js 4.6.1 (`chart.umd.js`, MIT, unchanged from the npm package, notice in
  `THIRD_PARTY_NOTICES.md`) and `report-charts.js`: Chart's defaults from the report tokens (`--wbr-*`, with fallbacks), `wbPalette` (eight colours) and
  `wbAlpha`, a plugin that gives datasets without colours the palette, and `.wb-chart` (a relative 280 px box for a canvas). `store::SHARED_FILES` lists the files;
  `ensure_scope_dir` writes what is missing, and `store::top_up_all` does it at start for every scope that already has a `_shared/`, so an installation from before
  gets the chart files without its edited `report.css` or `report.js` being replaced.
- **Live data** (0.20.0, the *bridge*). A report cannot reach `/api`; it can ask the page that frames it. The prelude (`view.rs`, `assets/prelude-query.js`)
  defines `workbench.query(kind, params)`, which posts `{type: 'workbench:query', id, kind, params}` to `parent` and resolves from `workbench:result`. The SPA
  side is `web/src/features/workspace/bridge/`:
  - `useReportBridge` (from `HtmlView`) answers only messages whose `source` is the frame it rendered, and answers only that window. The card must be a
    Workbench card of a project (`bridgeScope`: never a `repo:` card, never Home or the Sandbox). The user must have allowed that card: the first request shows a
    strip (Allow / Not now) and waits; Allow is kept per card in `localStorage` (`wb.report-bridge.v1`) and undone by the toolbar's pulse button; Not now refuses
    until the frame reloads. At most 6 requests in flight, 20 a second, 16 waiting; answers are cut at 1.5 MB.
  - `kinds.ts` holds the fixed kinds (`sessions`, `git.repos`, `ci.runs`, `data.series`, `data.view`, `data.stats`), each a read through an existing route of the
    card's own project (the project is the card's, never a parameter), with every parameter checked and every answer rebuilt field by field: no folders of this
    computer (a repository's `path`), no terminal text, no message bodies, no `attention`, no argv, `https:` links only. Nothing in it can write.
  - What it does not stop: a report that was allowed can send what it reads to another site (it can navigate its own frame or a popup; `default-src` does not cover
    navigation). That was already true of a report's own files; the bridge adds the project's live data to them, which is why it asks first, per card, and
    says so in the question.
- **Agents** (MCP, descriptions double as the authoring guide): `workspace_list_cards`,
  `workspace_create_card` (→ `{cardId, folder}`), `workspace_add_step`, `workspace_write_file` (for
  agents that cannot write outside their project), `workspace_update_card`, `workspace_open_card`
  (`ui.open` `card`). The default scope is the session's project, else `home`; a session may name only
  its own project or `home`.
- **Events.** `workspace.changed {scope, cardId?}` (`projectId` = the scope's project) after every change,
  and from a debounced watcher on `data_dir/workspace` and each project's `workspace/` directory
  (directories, not files, because atomic saves replace inodes), so agent and external edits show live.
  Reads (inotify open/access) are not changes. A repository's `workspace/` arriving whole (checkout,
  clone, `cp -r`; `fs.changed` names just `workspace`) starts its watch. Trash and backups live outside
  the watched tree.
- **UI.** `workspace.home` (grid: pinned section, category groups, search through the archive, archive
  toggle, scope switcher project / Home / All, New card), `card` (header with status, pin, ask agent,
  card folder drawer; one tab per step; drops of `application/x-workbench-path` or desktop files add
  steps), tool window `workspace` (left, order 35), palette commands (Workspace home, New card…, Open
  card…) and the phone tab `workspace` (order 25). Markdown drafts are kept per file (and in the tab's
  sessionStorage) across step switches, `ui.open` and reloads, with an unload warning; links out of a
  repository card open the project's file, others out of the card only toast. The 3D viewer is a lazy three.js chunk. Its panes sit in rows that are never shorter than a pane needs
  (`grid-auto-rows: minmax(max-content, 1fr)`); a single row (`data-one-row`, counted from the rendered
  columns) lets its stages shrink so it always fits, and several rows keep `clamp(160px, 24svh, 220px)`.
  Rows that hide more than 24px scroll (`data-scrolls`): capture-phase listeners on each canvas's host keep a
  plain wheel from the orbit controls so it scrolls (Ctrl/⌘ + wheel still zooms) and hold back a one-finger
  vertical touch until it shows a direction (canvases take `touch-action: pan-y`), a pointercancel restores
  the spin, and an overlay says so. A middle press never starts the browser's autoscroll. Disposing a pane
  calls `forceContextLoss()` so its WebGL context is freed at once. It decodes
  Draco with the asm.js decoder because the SPA's CSP allows no WebAssembly (meshopt-compressed models
  are not supported; `vite.config.ts` drops DRACOLoader's default WebAssembly decoder URLs so they are not
  bundled), and decodes textures through `<img>` because ImageBitmapLoader's `fetch(blob:)` is refused by
  `connect-src 'self'`.

**GitHub.** `server/src/github/**` and `web/src/features/github/**`, modelled on the GitLab slice.
- **Connection** (`client.rs`). API base `https://api.github.com` for github.com, `https://<host>/api/v3`
  (GraphQL `/api/graphql`) for Enterprise; `host` may carry a scheme (`http://127.0.0.1:8931`) for
  Enterprise servers and mocks. `owner/repo` is checked to be two name segments before any URL is built.
  The token is `repo.github.token` (resolved by `AppState::secret`, so a name from repository config
  only resolves against the overlay), else `[github] token` when its host equals the project's
  **including the scheme** (an `http://github.com` repository host never gets it). No token means
  **anonymous public mode**: reads only (writes answer `not_configured` before sending anything),
  60 requests an hour per IP, and the UI shows a "Public, read-only" banner with the quota. A
  repository that answers 404 is remembered (10 min anonymous, 1 min with a token); anonymous, that is
  what a private repository looks like, so it is `not_configured` (setup help), not `not_found`.
- **Requests.** The token only goes into `Authorization` on the API origin. Redirects are followed by
  hand: same-origin with the token, cross-origin (signed job-log URLs) without it. GETs go through an
  ETag cache (`Fresh::Live` 3 s / `Slow` 60 s with a token, 5 min / 15 min anonymous, since an anonymous
  304 still costs a request; `Fixed` a day) and are conditional after that. Writes also drop the
  repository metadata (open issue counts); a run the poller saw change drops its cached detail, job
  details and its commit's checks. The summary is shared for 8 s (5 min anonymous) while the local
  branch and HEAD stay the same. `x-ratelimit-*` is remembered per API, identity and resource: while the
  quota is known to be exhausted nothing is sent and a stale cached answer is served if there is one.
  Secondary limits (403/429 with `Retry-After`) are waited out up to 20 s. Error bodies are reduced to
  GitHub's `message`/`errors` and redacted. File versions and merge bases come from the local clone
  when it has the commits (`git cat-file`, `git merge-base`), else the contents/compare APIs, or
  raw.githubusercontent.com when anonymous on github.com (free of the API quota). A pull request's
  diff base is the merge base of its `base.sha` and head, merged or not (a merged head already contained
  in `base.sha` keeps `base.sha`).
- **`commit_ci_status`** combines check runs (`filter=latest`), legacy commit statuses and the
  commit's workflow runs (newest per workflow and event) into one state: `failed` > `running` >
  `pending` > `manual` (waiting for approval) > `canceled` > `success` > `skipped`; conclusions map
  `neutral`→success, `timed_out`/`startup_failure`→failed, `stale`→skipped. `pipelineId` is the workflow
  run that explains the state. A short sha is resolved locally first. A commit GitHub does not know
  (unpushed; check runs answer 422) is `None`, as is `commits/{sha}/checks` (`null`).
- **REST** under `/api/projects/{pid}/github/`: `summary`, `rate`, `branch?name=`,
  `commits/{sha}/checks`; `actions/runs` (branch, status, event, workflowId, page), `actions/runs/{id}`
  (with jobs and steps), `…/{id}/rerun|rerun-failed|cancel`, `…/{id}/artifacts` (the run's uploads) and
  `actions/artifacts/{id}/zip` (streamed through; GitHub redirects to its blob storage, followed without
  the token; downloads need a token even on public repositories, expired ones are refused; the run panel
  lists them under the jobs), `actions/jobs/{id}` (+ `/rerun`,
  `/annotations`, `/logs` (`?tail=&plain=`), `/log` download), `actions/workflows`,
  `actions/workflows/{id}/inputs?ref=` (the file's `workflow_dispatch` inputs) and `/dispatch`;
  `pulls` (state open|closed|merged|all, search), `pulls/{n}` (GET, PATCH incl. `draft` via GraphQL)
  with `/files`, `/file?path=&previousPath=&status=&base=&head=`, `/threads` (+ `/{id}/resolve`, GraphQL,
  token only), `/review-comments` (+ `/{id}/replies`), `/reviews` (APPROVE, REQUEST_CHANGES, COMMENT),
  `/comments`, `/commits`, `/merge` (`sha` required, merge|squash|rebase, optional branch delete);
  `issues` (+ `/{n}`, PATCH, `/comments`), `releases`; global `/api/github/status`.
- **Logs.** GitHub publishes a job's log only once the job has finished, and only to signed-in users;
  `logs` then answers `available: false` with `reason` `running` | `needs_token` | `gone`, and the job
  panel shows the steps and check annotations instead. Timestamps and the BOM are stripped;
  `##[group]`/`##[endgroup]` and message markers stay for the viewer, which also folds each step
  (the server marks where steps start from the line timestamps).
- **Events** (with `projectId`): `github.run {runId, workflowId, name, state, status, conclusion, branch,
  sha, event, runNumber, webUrl, action, previousState?}` from actions here and from the poller (only
  while UI clients are connected: 30 s / 10 s while something runs with a token, 10 min / 5 min anonymous
  and only for projects whose GitHub data the UI or an agent asked for in the last 15 min, paused when
  the quota is low); `github.job {jobId, runId, action}`, `github.pr {number, action}`,
  `github.issue {number, action}`.
- **MCP tools:** `github_runs`, `github_run_jobs`, `github_job_log`, `github_prs`, `github_pr`,
  `github_pr_diff`, and (mutating) `github_create_pr`, `github_pr_comment`, `github_rerun`.
- **UI.** Tool window `github` (right, order 12, when `project.github`): Actions, Pull requests, Issues,
  Releases. Panels `gh.run`, `gh.job`, `pr`, `gh.issue`. The top-bar CI widget and status-bar item show
  only when GitHub is the project's forge (a project with GitLab too shows GitLab's). Anonymous views
  do not poll: they refresh on events and their Refresh buttons (the summary falls back to 10 min).
  Phone tab `github` (order 42) has the same four lists and takes `gh.run`, `gh.job`, `pr` and `gh.issue`
  panels (switching to their project; a pull request there has no side-by-side diff). Panels, the tool
  window, the phone tab and the dialogs load on first use. Detection: `Project::github()` takes a remote whose host
  has `github` in it, or (`projects::adopt_configured_forge`) a remote on the host config.toml's
  `[github] host` names (`git.corp.example`), with that configured host and an empty token; the same
  goes for `[gitlab] host`. Any other Enterprise host needs `[repo.github]` in the overlay.

**Agent providers.** `AgentInfo.provider` is the CLI kind: `claude` (default for old records),
`codex`, `kimi` or `custom`; `AgentInfo.providerId` names the configured provider (`claude`,
`codex`, `kimi`, `aider`…). `sessionId` is `''` until Codex's or Kimi's id is discovered, and
always for custom CLIs.
- **Config.** `[agents]` keeps the Claude Code defaults. `[agents.providers.<name>]` has `kind`,
  `command`, `args` (extra), `enabled`, `label`, `model`, `effort`, `permission_mode`, `env`
  (plain values such as `CODEX_HOME`) and `install_hint`. `claude`, `codex` and `kimi` are
  built-in presets; any other name is a custom CLI (`command` required), or another instance
  of a kind (`kind = "codex"`). `[agents].default_provider` picks the provider for `ask` and
  MCP. Project `[agent]` model/effort/permission apply to Claude only; its overlay `env` and
  `add_dirs` apply to every kind. A dangerous preset (Codex `bypass`, Kimi `yolo`/`auto`) is
  never a default: only a request selects it, and the UI confirms it. A `model`, `effort` or
  `permission_mode` the kind cannot take (an effort for Kimi, a model for a custom CLI, a
  dangerous default) is dropped with a `providerWarnings` entry, so it never fails every
  start; so is a `default_provider` that names no enabled provider (the composer's help
  button turns into a warning).
- **Accounts.** A second login of a CLI is a provider of the same `kind` whose `env` sets the
  kind's home variable (`ProviderKind::home_var`: `CLAUDE_CONFIG_DIR`, `CODEX_HOME`,
  `KIMI_CODE_HOME`, `GEMINI_CLI_HOME` (the folder holding `.gemini`), `AIDER_ENV_FILE` (a keys
  file, `home_is_file`: `prepare_launch` refuses a session while it is missing, since Aider
  would run on the default keys); `Provider::home`). The home decides everything the CLI keeps: Claude's
  transcripts (`transcript::claude_dir`), Codex's rollouts, Kimi's index, so history,
  transcript tailing and the Remote Control bridge file (`check_bridge`) read the session's own
  home, and `terminals.external` scans the home of every enabled Claude provider (`claude_dirs`).
  Workbench never reads credentials. `GET /api/agents/defaults` gives each provider `homeVar`,
  `homeIsFile` and `home`. Settings → Agents → Accounts (`platform/sections/Accounts.tsx`) edits the
  `agents.providers` map through `PATCH /api/settings` (`agents` merges field by field, so
  the map is sent whole); entries of other kinds in it are kept as they are.
- **Messages between accounts** (`terminals/peers.rs`). Claude Code finds the sessions it can message in
  `<CLAUDE_CONFIG_DIR>/sessions/` (`<pid>.json` and the secret `<pid>.<hash>.key`); the sockets are in one
  folder for every account (`$XDG_RUNTIME_DIR/cc-socks`). So before a Claude session on this computer starts,
  `share_sessions` makes the account's `sessions` a link to the default account's (`transcript::claude_dir(None)`),
  and Claude Code does the rest: listing, names, the hold between permission modes, idle notices. `peers::join`
  swaps the folder for the link first and then moves the records, since sessions of the account may be running
  and rewriting them; it moves them by name and never opens a key; one at a time (a restart of Workbench starts
  many sessions at once). It leaves a link of the user's and a folder holding anything else alone, never fails
  a launch, and does nothing on Windows or in tests (the default account is the real one). `own_messages = true`
  on an account undoes it at the account's next start (`peers::leave`, only our own link). `external` lists a session once though
  every account's folder shows it. Checked against 2.1.346 with three accounts and a mock API, through a
  scratch Workbench: every session listed the others, messages by name, replies and `notify_when_idle` crossed
  accounts both ways, a session whose record was moved while it ran stayed reachable, and records went away when
  their sessions ended. Also found: a link per record is not followed (Claude Code skips linked records), and
  `SendMessage` to a raw `uds:<socket>` address reaches another account without any of this, but nothing lists it.
- **Local models** (`[agents.providers.<name>.local] server = "ollama"|"lmstudio"|"openai"|"anthropic"`,
  `url`; `model` names the model). `providers::local_setup` turns it into what the CLI needs: Claude
  Code gets `ANTHROPIC_BASE_URL` (without `/v1`), a placeholder `ANTHROPIC_AUTH_TOKEN`, the model as
  `ANTHROPIC_MODEL` and as the Opus/Sonnet/Haiku defaults (its helper model would otherwise ask the
  server for a Claude model), `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` and
  `CLAUDE_CODE_ATTRIBUTION_HEADER=0`, and `ANTHROPIC_API_KEY` / `CLAUDE_CODE_OAUTH_TOKEN` *removed*, so
  no credential of the vendor's reaches your server; Codex gets a provider of its own through
  `-c model_provider=…` / `model_providers.workbench_local.{name,base_url}` (not `--oss`, which probes
  the server and pulls models; the built-in `ollama` / `lmstudio` ids cannot be repointed), and its
  server must serve `/v1/responses`; Aider gets `OLLAMA_API_BASE` + `ollama_chat/<model>`,
  `LM_STUDIO_API_BASE` + a dummy key + `lm_studio/<model>`, or `OPENAI_API_BASE` + `openai/<model>`.
  Kimi, Gemini and custom CLIs have no local mode. A provider with `local` never starts without it
  (`prepare_launch` fails when the section is incomplete: falling back to the vendor would send code
  where the user chose not to), has no Remote Control, and the server never sees the vendor's key.
  `POST /api/agents/local-models {server, url?}` (devices only) does one bounded GET (no redirects, 5 s,
  1 MB) of `/api/tags` (Ollama) or `/v1/models` and returns only model names that pass `valid_model`.
- **Signing an account in** (`terminals/signin.rs`). `signin::method(kind)` is the fixed table of how a CLI
  signs in and reports it: Claude Code `auth login` / `auth status --json`, Codex `login` / `login status`,
  Gemini CLI and Kimi Code started as they are (they ask by themselves; no status), Aider and custom CLIs
  none. It never comes from a repository, config.toml or the browser. `POST /api/agents/signin/{provider}`
  (devices only; agent tokens get 401/403) resolves the account's CLI like a session does, creates the
  account's folder (0700) when it is missing, and starts a **Command terminal** (`meta {signIn, provider,
  restartable}`, cwd the home folder, env `agent::provider_env`, the one a session gets, kept in the
  terminal's spec so a restart signs in the same account) running the login. A sign-in still running for the
  account is returned instead of a second. Refused (400): an account with `local` or `api` (no login), Aider,
  a custom CLI; a missing CLI is 412. `GET /api/agents/signin[?refresh=1]` → `{accounts: {<provider>: {state:
  signedIn|signedOut|unknown, method?, plan?, checkedAt}}}` asks the CLIs that can say (not `local` / `api`
  accounts, not CLIs that are not installed), concurrently, each under the account's env with an 8 s timeout and
  no stdin (`util::proc::try_run_cmd`); an answer is reused for 20 s (`Cache`) and forgotten when a sign-in
  starts, and the page asks again with `refresh=1` when a sign-in terminal exits. **No login is read.** Only
  `state`, a *fixed* word for `method` (`Claude subscription`, `API key`, `Access token`, `Cloud provider`,
  `ChatGPT account`; anything else is dropped) and a `plan` that is a short word (`valid_plan`) leave the
  parsers: the CLI's text and the email it prints do not reach the browser (unit-tested against a status
  containing both). A failing, slow or unexpected CLI is `unknown`, never `signedOut`. **Verified:** unit tests
  of the parsers, the probe (a fake `claude` that reports from the account's folder, a failing exit code still
  carrying the answer) and the cache; an e2e test through the real PTY (status of three kinds of account, a
  login that makes the folder (0700), runs with the account's `CLAUDE_CONFIG_DIR` and ends with `terminal.exited`
  carrying `meta.signIn`, a restart that signs in the same account, the refusals, agent tokens); in headless
  Chrome on a scratch instance, Settings → Agents → Accounts going from "Signed out" to "Signed in" when the login
  in the terminal tab ended, and the real `claude auth login` printing its link and paste prompt in a PTY.
  **Not verified:** the Codex, Gemini and Kimi commands (only Claude Code is installed where this was built; the
  Codex parser reads the messages as documented), and a login against a real claude.ai or ChatGPT account.
- **Hosted APIs** (`[agents.providers.<name>.api] service, url, key, context`; `model` names the model).
  `providers::api_setup` maps a service to what each CLI needs (`ProviderKind::api_services`): Claude Code
  needs the Anthropic Messages API (`deepseek` `https://api.deepseek.com/anthropic`, `openrouter`
  `https://openrouter.ai/api`, `zai`, `moonshot`, `fireworks`, `anthropic` = Claude Code's own default
  endpoint with the key as `x-api-key` in `ANTHROPIC_API_KEY`, `custom` + `url`), as a bearer token in
  `ANTHROPIC_AUTH_TOKEN` with `ANTHROPIC_API_KEY` set *blank* and the model envs of a local model
  (`claude_model_env`, with `helper_model` for the Haiku default and `subagent_model` for sub-agents, and
  `CLAUDE_CODE_AUTO_COMPACT_WINDOW` at 75% of a configured `context`); Codex needs the Responses API
  (`openai`, `deepseek`, `custom` + `url`): a provider defined with
  `-c model_providers.workbench_api.{name,base_url,env_key}` and the key in `WORKBENCH_API_KEY`; DeepSeek
  also gets `wire_api = "responses"`, `supports_standalone_web_search`, `features.standalone_web_search`
  and the key-login settings its own Codex guide names; Aider
  (LiteLLM) uses the service's own variable (`DEEPSEEK_API_KEY`, `OPENROUTER_API_KEY`, `OPENAI_API_KEY`,
  `ANTHROPIC_API_KEY`) and model prefix, `custom` = `OPENAI_API_BASE` + `openai/<model>`. `key` is the
  **name of a `[secrets]` entry** (never the key: `valid_secret_name`); `prepare_launch` reads it with
  `state.secret(None, name)`, puts it into the process environment only (never argv, the record or the
  providers API, which shows the name), and adds it to `entry.redact`, so a session that prints it shows
  `••••••`. An address must be `https://` (plain `http://` only for localhost, `valid_api_url`) and carry
  no credentials, since the key goes there. Like `local`, a provider with `api` never starts without it
  (it would run on the CLI's own login), has no Remote Control, and `local` + `api` together are refused.
  `check_global` warns when `key` names a secret that is not defined. A `billing_error` stop moves a
  session to the next account (`failover`). Checked against the real binaries with mock servers: Codex sent
  `Authorization: Bearer <key>` with these arguments; Claude Code through Workbench sent the gateway key as
  a bearer token and, in print mode, the Anthropic key as `x-api-key`. Not checked: Claude Code's
  interactive approval of an environment API key (the sandbox's host-managed Claude Code supplies its own
  login), Aider, DeepSeek's Responses endpoint and Codex's standalone web search with it (those
  arguments follow DeepSeek's own Codex guide), and the services themselves.
- **Usage and failover** (`usage`, `failover`). `usage::Usage` keeps, per provider name, the usage
  windows an account reports and a `limited_until` (`usage.json` of the data folder, 0600). Sources:
  Claude Code's status line `rate_limits.five_hour` / `seven_day` (`used_percentage`, `resets_at`;
  subscribers only, so absent for API keys and local models, which says nothing); a `StopFailure`
  hook with `rate_limit` or `billing_error`, whose payload and screen (read 400 ms later) are searched
  for "You've hit your session limit · resets 3:45pm" (`usage::limit_notice`; a limit named for one
  model, such as Opus, leaves the account usable); Codex's `token_count.rate_limits.primary` /
  `secondary` (`resets_at` as epoch seconds, an RFC 3339 string or the old `resets_in_seconds`) and a
  failed turn with `codex_error_info = "usage_limit_exceeded"`. A report with no full window ends a
  refusal seen before it; a full window is a limit until its reset; a limit whose time could not be read
  lasts 30 minutes. `[agents] failover` (`off` | `new`, the default | `session`): `spawn_agent`
  (so also `ask` and the MCP tools) runs a *new* session on the first account of the provider's
  `fallback` list (transitively, once each) that is not limited and whose command is installed
  (`providers::pick`), adjusting the request (`carry_request`: model and effort only between vendor
  accounts of one CLI, permission mode only within one CLI); a resumed session stays on its account.
  With `session`, a session whose turn is refused is continued by `switch_account` (see "Conversation
  transfer"): a new session in the same folder, the old one untouched and `meta.movedTo` set; it is also
  `POST /api/agents/{id}/switch {provider?, transfer?}` (idempotent per target). Accounts are managed
  only by devices (`PUT /api/agents/usage/{provider} {limitedUntil|null}` marks one limited or usable).
  `GET /api/agents/defaults` gives each provider `usage`, `fallback`, `local`, `localError`.
  An `api.balance = true` account is the one exception to "no vendor": while `GET /api/agents/usage`
  is being served, `terminals::balance` makes one bounded, read-only, redirect-free `GET` of DeepSeek's
  `/user/balance` with the account's key, caches the figures for a minute, shows them in Accounts and
  marks an empty account limited for 30 minutes. A failure keeps the last answer. Only the figures
  (`available`, currency, total) leave the module; the key and the raw body never do.
- **Tokens and cost.** Claude Code's transcript `message.usage` objects (and Codex's
  `token_count.info.last_token_usage`) are added up per session (`AgentInfo.usage`: input, cache read,
  cache creation, output; a sub-agent's sidechain tokens count, since the account pays for them, but
  its text stays out of titles and answers). `models` prices
  DeepSeek's V4 family from those tokens (peak 01:00–04:00 and 06:00–10:00 UTC on weekdays, off-peak
  half; cache hits at DeepSeek's own rates), stores the total in `usage_cost_usd` and replaces the CLI's
  own `cost_usd`, which is priced for Anthropic's models. `models::caps_for` also says what a service's
  model takes (image input, 1M context, 384K output, the effort names that do not collapse): it filters
  the composer's efforts and makes an image attachment answer with a warning for a text-only model.
- **Conversation transfer** (`conversation`, `failover::switch_account`). Moving a session to another
  account (automatically with `failover = "session"`, from the toast, or from the session menu's
  "Continue on another account…") starts a new session in the same folder and carries the
  conversation by `conversation::how(from kind, to kind, transfer, file found)`: **resume** for the
  same CLI (Claude Code to Claude Code, Codex to Codex, also onto a local model): the transcript
  (`projects/<slug>/<id>.jsonl` plus the `<id>/` folder of large tool outputs and sub-agent work,
  without following links, up to 128 MB) or rollout (`sessions/Y/M/D/rollout-…-<id>.jsonl`) is copied,
  cut to whole lines, into the other account's folder (`CLAUDE_CONFIG_DIR` / `CODEX_HOME`, 0600) and
  the new session resumes the same id. Verified with Claude Code 2.1.288 and Codex 0.160.0 against
  mock servers (the history arrives in the request of the resumed session), and with Workbench
  driving real Claude Code between two local-model accounts. **digest** for another CLI whose source
  is Claude Code or Codex: the user's and assistant's text with one line per tool call and no tool
  output (credentials masked by `permission::redact_patterns`), the first turn and as many of the
  latest as fit in 60 000 characters, written to `data_dir/handoffs/<random>/conversation.md`
  (0600 in a 0700 folder, pruned after 14 days) that the new session may read (`--add-dir`, for
  Claude Code its settings: see "Workspace folders"), or
  inline in the prompt up to 7 000 characters (and always for a CLI that takes no folders). **notes**
  otherwise (`[agents] transfer = "notes"`, no file found, or a source CLI whose files are not read:
  Kimi, Gemini, Aider, custom): the short handoff. A step that fails falls to the next. The new
  terminal has `meta.transfer {from, mode, turns, of}`, the old one `meta.movedTo`. A conversation the
  target already runs is not copied over (409); the same move twice finds the first. Moving a
  conversation to another vendor sends it there; the fallback lists and the dialog say so.
- **REST.** `POST /api/agents` and `/api/agents/ask` take `provider`; `ask` without one uses
  the most recent session of any provider that can take a prompt unasked: Claude Code when its
  state accepts one; Codex and Kimi only when idle after a turn of that process ended, with
  none of their dialogs on screen; custom CLIs never. Otherwise it starts a new session. A named
  terminal (`terminalId`) is refused (409) while its state or screen shows a dialog, and so is
  `POST /api/terminals/{id}/input` without `force`. `GET /api/agents/history?provider=` lists a
  provider's past conversations (`HistoryEntry.provider`, `lastMessage`).
  `GET /api/agents/defaults` adds `providers[]` (availability, install hint, what each
  supports, efforts, permission presets, defaults), `defaultProvider`, `providerWarnings`.
- **Workspace folders.** Claude, Codex and Kimi sessions get `data_dir/workspace/<project>`
  and `data_dir/workspace/home` (created 0700) as working folders. Codex and Kimi get them
  as `--add-dir`, and Codex's `--add-dir` makes them writable roots of its sandbox. A Claude
  session on this computer gets them in its settings file (`permissions.additionalDirectories`,
  `agent::own_folders_into_settings`), and so does a handoff folder (`data_dir/handoffs/…`).
  Claude Code (2.1.330 to 2.1.332 checked) asks at every start and resume whether to trust
  each `--add-dir` folder without recorded trust ("Adding a new directory", "No, exit"
  chosen). Through the settings the folders are working folders without that question
  (checked against 2.1.332, `--restricted` included). Folders the user names (`[agent]
  add_dirs`, a request's `addDirs`) stay `--add-dir`, so Claude Code asks about them as it
  would in a terminal.
- **Claude Code:** unchanged (hooks, status line, transcript).
- **Codex** (verified against codex-cli 0.157.1 `--help` and source): `codex [resume|fork]
  [--no-daemon] [--no-alt-screen] -c mcp_servers.workbench.url=… -c
  mcp_servers.workbench.bearer_token_env_var="WORKBENCH_AGENT_TOKEN" -c
  mcp_servers.workbench.http_headers={…} [--model] [-c model_reasoning_effort=…]
  [--sandbox/--ask-for-approval | --dangerously-bypass-approvals-and-sandbox] [--add-dir…] [<id>]
  [-- prompt]`. Optional flags come from the installed version's `--help` (cached);
  `--no-daemon` keeps the session in our process, since a shared daemon would not see its
  environment. Its rollout (`$CODEX_HOME/sessions/YYYY/MM/DD/rollout-*-<id>.jsonl`, local
  dates, created at the first turn) is found among files created after the launch whose
  `session_meta` names the cwd: the one our own processes hold open (`/proc/<pid>/fd`; on
  Windows the Restart Manager), or else the only one while no other Codex session of that home
  and cwd waits for its id, and only if no process outside the waiting sessions holds it open
  or runs Codex in that folder (a Codex in another terminal or an editor writes rollouts there
  too; such a file is never taken). It
  is tailed for `task_started` / `task_complete` / `turn_aborted`, model, effort and context.
  Approval prompts, questions and the trust prompt are not in the rollout: their texts (as
  0.157.1 prints them) are recognized on the bottom of the screen, and the session needs
  permission or input, with an attention event, until they are gone. Its `notify` hook
  is not used: it is legacy, and `-c notify` would replace the user's own. The history list
  judges each rollout by its first line and summarizes only the project's.
- **Kimi Code** (`@moonshot-ai/kimi-code` 2.1.1): `kimi [--session <id>] [--model] [--plan |
  --yolo | --auto] [--add-dir…]`. The prompt is pasted once it is up. The id comes from
  `$KIMI_CODE_HOME/session_index.jsonl` (`kimi::assign`): an entry of the cwd is possible for a
  waiting session when it was not in the index at its launch; a session gets the entry its own
  screen shows, or its only possible one when that is no other waiting session's only one
  (repeated, so sessions started one after the other all resolve; simultaneous ones need a
  screen). Without a screen, only while no Kimi outside the hosted Kimi sessions runs in that
  folder. History comes from the index and each session's `state.json`. There is no MCP flag
  and no fork.
- **Kimi and custom CLIs:** state is the output-activity heuristic (`terminals/activity.rs`):
  working while output flows, idle after a quiet spell. It never marks an answer unread.
  Kimi's approval panel, question panel and trust prompt, and a custom CLI's yes/no prompt on
  its last line (`[y/N]`, `(Y)es/(N)o`), are recognized on screen like Codex's. Custom CLIs
  cannot resume: a restart starts them over.
- Pastes wait 500 ms before Enter for Codex and Kimi (300 ms otherwise). An initial prompt that
  is pasted waits while the session shows a dialog (a trust prompt nobody answered yet). Workbench
  terminals drop the `CODEX_*` session variables of a Codex that started Workbench.

**Broader detection** (`apps/detect/`). It is still pure, bounded and read-only: files are
parsed, and nothing is executed, not even `just --list`. New ecosystems propose runs of kind
server, test, build or task, with ports and ready lines where they are knowable:
- Python (`python.rs`): the runner comes from the lockfile or tool section (`uv run`,
  `poetry run`, `pdm run`, `hatch run`, `pipenv run`, `rye run`), else the virtualenv's
  interpreter or `python3 -m`. It adds script tables, pytest or unittest, ruff, mypy, tox, nox,
  Django, FastAPI/Starlette/Litestar through uvicorn, Flask and Streamlit. Notebooks are
  recorded as components.
- Go modules: main packages, ports read from source, air, golangci-lint.
- CMake: a plain `build/` dir, or presets filtered by their `condition`; `ctest`; executables.
- Gradle and Maven (Spring Boot, Quarkus, Micronaut, Android), Ruby, PHP and Elixir.
- Task files (`tasks.rs`): Makefile, justfile, Taskfile and Procfile entries.
- JavaScript extras: deno tasks, turbo and nx roots, more dev servers, and ports read from a
  Node server's entry file.
- `compose.rs`: local compose stacks and Dockerfile builds. A compose file that describes a
  server is skipped: one under `deploy/`, a `prod` variant, or one a deploy script names or runs.
- Git (`git.rs`): a GitHub remote gives `repo.github {host, path}` with an empty token.
  GitHub Actions give `repo.ci` with provider `github`, unless `.gitlab-ci.yml` exists.
  Bitbucket, Codeberg and Gitea remotes are only tagged.

Rules for these runs:
- A body that reaches another machine or publishes (`ssh`, `rsync`, `docker push`,
  `docker compose push`, `DOCKER_HOST=ssh://`, `docker --context`, `deploy`…) puts the run in
  group `deploy`. This covers Make recipes, npm scripts and other task bodies, and everything
  an entry runs in the same file (`TaskGraph`): npm `pre`/`post` hooks and `npm run x`, Make
  prerequisites, `$(MAKE) x` and simple variables, just dependencies and `just x`, Taskfile
  `deps` and `task: x`, Python task sequences and `ref`, Composer `@x`, `deno task x`.
  `needsConfirm` also holds for any run whose command reaches out.
- Names from repository files (targets, task keys, script names, directories) enter
  commands as one shell word (`detect::sh`); a name with a control character is not offered.
- Files below `SAMPLE_DIRS` (`examples/`, `third_party/`, `testdata/`, `fixtures/`…) propose
  runs only when the rest of the project proposes none.
- A name clash in one directory is qualified by the tool (`serve · uv`).
- Commands are written in the run shell's language (`detect::dialect`, the one helper
  every Windows form goes through; `util::os::shell::Dialect`): POSIX for `bash -lc`, so
  Linux gets exactly what it always did. On Windows (PowerShell): the venv's
  `Scripts\python.exe`, `python` or `py -3` for `python3`, `a; if (-not $?) { exit … };
  b` for `a && b` (Windows PowerShell 5.1 has no `&&`; the failure keeps `a`'s status,
  127 when not found), `.\build\Debug\app.exe` after `cmake --build build --config
  Debug` (Visual Studio, CMake's default there, keeps a folder per configuration; the
  generator is the preset's, else the build dir's `CMakeCache.txt`, else
  `CMAKE_GENERATOR`), CMake presets for `Windows`, `.\gradlew.bat` and `.\mvnw.cmd`,
  `ruby bin/rails`, `php vendor/bin/phpunit`, the Unity editor in `%ProgramFiles%` called
  with `&`. Procfile lines and documented commands (`detect::repository_command`) in
  POSIX syntax (`$VAR` but `$PORT`, which becomes `$env:PORT`; `&&`, `VAR=x cmd`, `.sh`,
  `bash validate.sh`…), `wget`, and scripts started by their path without a Windows
  program beside them are not offered there; `python3` and `curl` become `python_words`
  and `curl.exe`. A run whose quoted words (names from repository files) hold one of
  `% ! ^ & | < > "` is not offered on Windows either: detected tools are often batch files
  (`composer.bat`, `mvn.cmd`), whose arguments cmd.exe reads again. Deploys and probes for
  an ssh host stay POSIX; a local `via_host` probe runs `curl.exe -o NUL`.

## Database (db)

The Database tool window (right; CLion's Database view) and SQL consoles, for PostgreSQL
(`tokio-postgres`; TLS with rustls).

**Data sources** are `[[database]]` entries of the project config: `name`, `host`, `port`,
`database`, `user`, `password` (a secret *name*), `url` (a secret name whose value is a whole
`postgres://…` or `key=value` URL, e.g. `{ dotenv = { path = ".env", key = "DATABASE_URL" } }`; the other
fields override its parts), `sslmode` and `read_only`. Unset: host `localhost`, port 5432, user
the OS user, database the user. Without a password `~/.pgpass` is read with libpq's rules (and
only when it is not readable by others; on Windows, like libpq, without that check). `sslmode`: `disable`, `prefer` (default) and `require`
encrypt without checking the certificate, as libpq does; `verify-full` checks it and the host name
against the system's roots (rustls-platform-verifier). `read_only` starts sessions with
`default_transaction_read_only`: a guard against slips, not a permission. The Add / Edit dialog
writes the machine overlay's `[[database]]` tables in place with `toml_edit` (`db/sources.rs`:
comments and other sections kept; names only, never values; a source from the repository is
replaced by an overlay copy and cannot be deleted from here).

**REST** under `/api/projects/{pid}/db`: `GET` → `{sources (with origin overlay | repository),
secretNames, overlayPath}`; `PUT|DELETE _sources/{name}` (`{source, previousName?}`); `POST
{name}/test` → `{version, ssl, user, ms, display, sslmode}` (a fresh connection); `GET
{name}/schema` → schemas with tables, views, materialized views, partitioned and foreign tables
(`pg_catalog`, estimated rows, at most 5000); `GET {name}/table?schema=&table=` → columns (type,
nullability, default, primary key, comment), indexes, foreign keys; `POST {name}/query {sql,
console, maxRows?}`; `POST {name}/consoles/{console}/cancel`; `DELETE {name}/consoles/{console}`.

**Sessions** (`db/query.rs`): one connection per console (`BEGIN`, `SET` and temporary tables
last across runs; closed after 15 idle minutes, when the source's settings or secrets change, or
with the panel), plus one for the tree (`_meta`). One query at a time per console (409 while one
runs). Queries use the simple protocol: every value as text, one result per statement of a
script, NULL as `null`, notices (RAISE NOTICE…) collected per run, errors with SQLSTATE, detail,
hint and position. **Row cap** (500 by default, up to 10,000; 10 KB per value, 8 MB per answer):
rows past it are read and dropped for up to 2 s or 50,000 rows, then the query is cancelled. A
PostgreSQL cancel stops whatever runs when it arrives, so it is only sent for results still
streaming; one that may still be in flight (the query ended first, or the request went away
mid-query) is absorbed by a short `pg_sleep` before the console's next query.

**UI** (`features/db`): the tree (sources → schemas → relations → columns with the primary key
marked, indexes, foreign keys; source menu: Open / New Console, Test Connection, Refresh, Edit,
Remove; table: double-click for its first 100 rows, Count Rows, Copy Qualified Name), the data
source dialog (secret pickers; Save and Test), and the `db.console` panel: a Monaco SQL editor
(text kept per console in this browser), Ctrl+Enter runs the statement at the caret or the
selection (`splitStatements` knows quotes, `E''`, dollar quoting and comments), Ctrl+Shift+Enter
the whole console; results in a grid with row numbers, sticky header, right-aligned numeric
columns, row selection and Ctrl+C / Copy as TSV; a tab per result set; the error's position as
an editor marker; DDL refreshes the tree. Agents get no database access yet.

## Dev containers

`server/src/devcontainer/**` and `web/src/features/devcontainer/**`. Workbench stays on the
host; a project with a `devcontainer.json` can have its container built and started on the
host's Docker, and the project's shells, run configurations and (when asked) agent sessions
then run **inside** it, in the host PTY through `docker exec`. The files stay shared through the
workspace bind mount, so the editor, git, search and the file watcher keep working on the host.

**Configs** (`config.rs`, `jsonc.rs`). Discovery: `.devcontainer/devcontainer.json`,
`.devcontainer.json`, `.devcontainer/<name>/devcontainer.json` (several: the panel picks one,
saved per project); symlinks leaving the project are ignored. JSONC (comments, trailing
commas). Supported: `name`, `image`, `build {dockerfile, context, args, target, cacheFrom,
options}` (and the legacy `dockerFile`/`context`), `dockerComposeFile` + `service`,
`runServices`, `workspaceFolder` (default `/workspaces/<basename>`, `/` for compose),
`workspaceMount`, `mounts` (string and object forms), `runArgs`, `containerEnv`, `remoteEnv`,
`remoteUser`, `containerUser`, `updateRemoteUserUID`, `forwardPorts` (numbers and
`service:port`), `appPort`, `portsAttributes` (labels), `overrideCommand`, `shutdownAction`,
`init`, `privileged`, `capAdd`, `securityOpt`, `features` (CLI engine), `initializeCommand` and
the lifecycle hooks (string → `/bin/sh -c`, array → exec, object → parallel). Variables:
`${localWorkspaceFolder}`, `${localWorkspaceFolderBasename}`, `${containerWorkspaceFolder}`,
`${containerWorkspaceFolderBasename}`, `${localEnv:VAR[:default]}`, `${containerEnv:VAR[:default]}`
(remoteEnv, resolved in the container) and `${devcontainerId}` (the CLI's algorithm). A config is
parsed twice: for display and the approval hash `${localEnv:…}` stays as written (host values
never reach the browser); for execution it is resolved and those values are masked in the output
(values of 8 characters or more: the terminals' redaction floor, as for run secrets).

**Trust** (`plan.rs`). The config, its Dockerfile and compose files are repository content, and
starting runs repository-defined code on the host's Docker. Therefore:
- Nothing is built or started by itself (not on project load, not on Workbench start, not by
  detection, which only records a `devcontainer` component and tag).
- `POST …/devcontainer/start|rebuild` needs `approve: <hash>`; without the current hash it
  answers `409 approval_required` with the plan. The hash is sha256 over the display config, the
  engine, the raw `devcontainer.json` and the contents of the files it uses (Dockerfile, compose
  files and every file compose reads through them: `include:`, `extends: {file}`, `env_file`,
  `.env`, secret/config `file`s, the Dockerfiles builds use); approvals are kept per project and
  config in `data_dir/devcontainer/<id>.json`. Any change asks again ("changed since you approved it").
  Scripts a Dockerfile `COPY`s and runs are part of the repository and not hashed.
- The confirmation lists the engine, the image or Dockerfile (context, target, build args,
  `build.options`), the workspace mount, mounts, `runArgs`, privileges, ports, users, variable
  names, features and every lifecycle command with when it runs. Risks are graded: **danger**
  (privileged, `--network/--pid/--ipc/--uts/--userns/--cgroupns=host`, host paths outside the
  project including `/` and `~/.ssh` from `${localEnv:HOME}`, the Docker/containerd/podman socket,
  devices, `--volumes-from`, `capAdd` of SYS_ADMIN, SYS_PTRACE, NET_ADMIN, ALL…, unconfined
  seccomp/AppArmor/labels, `initializeCommand` (it runs on the host), a Dockerfile, context or
  compose file outside the project, an included/extended compose file, `env_file` or secret file
  outside the project or named by a variable, compose nesting past 8 levels or 64 files),
  **warning** (lifecycle commands, builds, third-party or local features, `${localEnv}` values,
  `--env-file`, ports published on every interface, other capabilities) and **info**. Dangers need an extra tick before the button is enabled.
  Compose files are followed the way compose resolves them: relative paths in every
  `dockerComposeFile` against the first file's folder (the compose project directory), in an
  extended file against its folder, in an included one against its `project_directory`; every
  service reached (all services of named and included files, the chain a service extends) gets
  the rules above.
- Only the user acts: every write route refuses in-process callers (MCP tools), and the MCP tool
  `devcontainer_status` is read-only (it omits the approval hash).

**Engines** (`engine.rs`). `[devcontainer] engine = "auto"` (default) uses the built-in Docker
engine for image, Dockerfile and compose configs and the devcontainer CLI for `features`;
`"docker"` / `"cli"` force one. The CLI is `[devcontainer] cli` (a path, or `npx` for `npx -y
@devcontainers/cli`), else `devcontainer` on PATH; docker is `[devcontainer] docker`, else `docker`
on PATH. Either way the server writes a bash script (`data_dir/devcontainer/<id>/up.sh`, 0700)
from the approved plan and runs it in a Command terminal (`meta.devcontainer: true`), so the
build/up output streams where the user sees it; every command is echoed first and bounded by
`timeout`. Status probes (`ps`, `inspect`, `exec`) are `tokio::process` calls with timeouts.
- **Built in:** pull or `docker build -f … -t wbdc-<id>-<hash8> [--target] [--build-arg…]
  [--cache-from]`; `updateRemoteUserUID` builds a small layer matching the non-root remote user's
  UID/GID to the host's (as the CLI does); `docker run -d --name wbdc-<id>-<hash8>` with VS Code's
  labels (`devcontainer.local_folder`, `devcontainer.config_file`, `devcontainer.metadata` when
  users are set) plus `workbench.project` and `workbench.config-hash`, the workspace mount,
  mounts, `--env-file` (containerEnv and `-e K=V` runArgs, 0600, deleted at once), ports
  published on **127.0.0.1 only** (the same host port when free, else any), `--init`,
  `--privileged`, caps, security options, `-u containerUser`, the filtered `runArgs` (`--rm`,
  detach/attach/tty flags and `--cidfile` are dropped; the rest passes as approved) and the
  CLI's keep-alive entrypoint when `overrideCommand`. Compose: `docker compose -p
  <folder>_devcontainer -f … -f <override> up -d --build <service> <runServices>` with an override
  carrying the labels, environment, keep-alive and privileges.
- **Lifecycle:** create hooks (`onCreateCommand`, `updateContentCommand`, `postCreateCommand`)
  once per container, then a marker (`/var/lib/workbench-devcontainer/created`); a reused
  container of Workbench's without the marker (an earlier start failed) runs them again;
  `postStartCommand` when the container was (re)started; `postAttachCommand` on every Start.
  Hooks run as `remoteUser`, else `containerUser`, else the image's `devcontainer.metadata`
  user, in the workspace folder, with `remoteEnv`.
- **CLI:** `devcontainer up --workspace-folder --config --docker-path [--remove-existing-container]`;
  its JSON result names the container, remote user and workspace folder. It handles features,
  compose and lifecycle hooks itself (and writes its lockfile like VS Code does).
- **Reuse.** Containers are found by `devcontainer.local_folder` (the project root, or a path
  that resolves to it): one made by VS Code or the CLI is picked up (remote user from
  `devcontainer.metadata`, workspace folder from its bind mount). It is not used for terminals
  until the user starts/attaches or turns "Run terminals and runs in the container" on.
- Stop: `docker stop` (compose `stop` when `shutdownAction` is `stopCompose`). Remove: `docker rm
  -f` (compose `down`, volumes kept). Images are kept. Workbench leaves containers running when it
  exits.

**State.** `none | stopped | running | building | error` per project, from one `docker ps` of
labelled containers and one `inspect`, refreshed on demand (every GET), by a `docker events`
watcher (container and image events; a dev container's event refreshes the projects, any event
but `exec_*`, attaches and copies also becomes `docker.changed` for the Services tool window),
and every 15 s while UI clients are connected; changes emit `devcontainer.state
{projectId, state, containerId?, inContainer}`. `ProjectSummary.devcontainer` is `{configs,
state, inContainer}` or null.

**Running inside** (`exec.rs`). With the container running and "use the container" on (default:
on once Workbench started or attached to it; per project in the data dir), new shells and run
configurations get `meta.inContainer`, and `Terminals::launch` wraps them at every start:
`docker exec -it -u <remoteUser> -w <mapped cwd> [-e names…] <container> /bin/sh -c <wrapper>
<argv>`. Host paths under the workspace mount map to container paths (the cwd, and variable
values under the root, also inside `:`-lists such as `CARGO_TARGET_DIR`). Values never go into
argv: the docker CLI's environment carries them as `WB_E_<NAME>` and the wrapper exports them;
`remoteEnv` values travel as templates whose literal parts are single-quoted, so
`${containerEnv:PATH}` expands inside and nothing else is evaluated. Login shells (`bash -l`, a
run's `bash -lc`) apply the variables after the profile (Debian's `/etc/profile` resets `PATH`),
and `PATH` entries of the image's `ENV` the profile dropped are appended. A shell is the container
user's login shell from `/etc/passwd` (bash, else sh for `nologin` users); runs use `bash`, or
`/bin/sh` without it. Detach keys are moved off Ctrl+P. Killing `docker exec` leaves the process
in the container running, so the wrapper records its pid and kill/close/restart/shutdown signal
its process group inside (HUP, TERM, KILL). A container terminal whose container is gone fails
to start with that reason. Per terminal and per run the host stays available: New shell ▸ Host
shell (`POST /api/terminals {container: false}`), a run's menu ▸ Always run on the host
(`PUT …/devcontainer/settings {hostRun}`); runs whose folder is outside the project run on the host.

**Ports and readiness.** For a run inside, readiness probes connect to the **container's
address** (a published port's docker-proxy accepts connections before anything listens inside);
`ready.http`, the default URL and URLs the run prints (`http://0.0.0.0:8000/`) are rewritten to how
this computer reaches the port: the published `127.0.0.1:<hostPort>`, else the container IP
(Linux bridge; `reach: container-ip`, shown in the panel), or loopback for `network_mode: host`. A
busy port inside is reported as such and never `fuser -k`ed. Service `status`/`stop` commands
and `port:N` dependencies stay on the host.

**Agents inside.** The composer offers **Run in dev container** when the container runs and the
provider's CLI is on the container user's login `PATH` (`command -v`, probed per container).
Claude Code inside: hooks and MCP reach Workbench through the **bridge listener**
(`bridge.rs`) on the container network's gateway (`172.17.0.1` for the default bridge; compose
networks have their own), on the server's port when free there, else an ephemeral one; it runs
only while a container Workbench uses runs. It serves **only** `/api/hooks/**` and `/mcp` (404
for anything else) and only with an agent token (the master token and cookies are refused; Host
is rewritten for host pinning). `WORKBENCH_URL` inside is that listener; the per-session settings
and MCP JSON are written into the container (`/tmp/workbench-session-<id>/`, 0600, the exec user's,
through stdin); the token reaches the process only through the environment. Degradations: the
transcript lives in the container, so state comes from the hooks alone (no transcript tail: the
title and context come only as far as hooks report them; history lists show host sessions only);
no status line (the `workbench statusline` helper is a host binary); `SessionStart` is posted by
`curl` when the container has it (else a pasted prompt waits up to 60 s); resuming checks the
transcript inside. Workspace deliverable folders are not mounted (agents use
`workspace_write_file`). Codex, Kimi and custom CLIs inside run with the output-activity
heuristic, without Workbench's MCP. Claude's login inside is the user's own (log in there once,
or mount credentials in `devcontainer.json`); Workbench never mounts host credentials.

**Create devcontainer.json…** (`scaffold.rs`) proposes `.devcontainer/devcontainer.json` from
marker files (depth 3): the primary stack's `mcr.microsoft.com/devcontainers/*` image (Rust > Go >
Java > .NET > C++ > Python > Node), the other stacks as features (Rust + Node → the Rust image and
the Node feature), `forwardPorts` and labels from the project's run configurations,
`postCreateCommand` for dependency installs per folder (`npm ci`, `cargo fetch`, `uv sync`…) and
`remoteUser: vscode`. The UI shows it in an editable preview; `POST …/scaffold` writes it only
there (or `.devcontainer.json`, `.devcontainer/<name>/devcontainer.json`), must parse, and never
replaces a file.

**UI.** Panel `devcontainer` (config picker, state, Start/Attach, Stop, Rebuild, Remove, Open shell
in container, the "Run terminals and runs in the container" toggle, ports with how they are
reached, configuration, the graded review, agent CLIs inside, engines), the confirmation dialog,
a top-bar chip and a status-bar item for projects with a dev container, the Apps tool window's
entry and the phone's Apps tab (state, start, stop), palette commands (Show dev container, Start
dev container…, Stop dev container, Rebuild dev container…, Open dev container shell, Create
devcontainer.json…), `container` badges on terminal headers, tabs and session cards, and on runs.

**Services (Docker)** (`services.rs`, `features/devcontainer/services`). The bottom tool window
`services` (Alt+8, CLion's Services › Docker) lists every container of this computer's Docker,
grouped by compose project (the current project's first, then those with something running; a
"this project" filter keeps compose projects and dev containers whose folder is inside it), and
the images. REST under `/api/docker`:
- `GET containers` → `{containers, error?}` (one `docker ps -a` with a Go template: state, Docker's
  status words, ports, compose project/service/folder/files, `devcontainer.local_folder`, and the
  Workbench project that holds the folder). Docker not answering is `{containers: [], error}`,
  shown as the empty state.
- `GET containers/{id}` → inspected: command, times, exit code, health, restart policy, ports,
  networks, mounts, env and labels (masked, see Security model) and the whole `inspect` (masked).
- `POST containers/{id}/start|stop|restart|pause|unpause|kill`, `POST containers/{id}/remove
  {force?}` (the UI confirms; a running container needs `force`).
- `POST containers/{id}/logs|shell {projectId?}` → `TerminalInfo`: a `command` terminal following
  `docker logs --follow --tail 1000` (`meta.action = "logs"`, so it restarts), or `docker exec -it
  … /bin/sh -c 'exec bash, else sh'`. The terminal belongs to the container's project, else the
  caller's.
- `POST compose/{project}/start|stop|restart|down`: `docker compose --project-name`, run where no
  compose file is, so compose finds the containers by their labels (Down removes containers and
  networks; volumes and images stay).
- `GET images` (with the containers using each), `GET images/{id}`, `POST images/remove {ref}`
  (`docker rmi`: a tag, or a dangling image's id), `POST images/prune` (dangling only, never
  `--all`).

Ids, names, references and compose project names are validated (no leading `-`) before they reach
argv. The UI: a keyboard-driven tree (arrows, Left/Right collapse and expand, Enter = log, Delete =
remove), per-row context menus, and a detail pane with the actions and Info / Environment /
Labels / Inspect tabs (Monaco, read-only); published ports link to where the browser can reach them
(a loopback-bound port only from a browser on this computer); compose files inside a project open
in the editor. Nothing here runs by itself: lists load when the window is open (and every minute
while it is, so "Up 5 minutes" ages); changes arrive as `docker.changed`. Volumes and networks are
not listed yet.

**Limits.** Linux and a local Docker daemon (verified with rootful Docker 29; Docker Desktop's
VM hides container addresses: publish ports there). A host firewall that drops traffic from docker
bridges to the host blocks the bridge listener. Container IPs are reachable only on Linux bridge
networks. Root containers write root-owned files into the project (as with any devcontainer
without a remote user). Features, `hostRequirements`, `waitFor`, `userEnvProbe` and
`customizations` are not interpreted by the built-in engine (features need the CLI).
**Windows** has no dev containers (`util::os::support`: the bridge listener cannot bind the
gateway inside Docker Desktop's VM, and there is no uid mapping): `/api/projects/{pid}/devcontainer/**`
and `devcontainer_status` answer 501 `unsupported_platform`, `summary` is `None`, `running_target`
gives the reason and no container is polled. What asks for the container explicitly (a container
terminal or agent session, language servers' `container` mode) checks `require_supported` and
answers the same. Services works there and is marked experimental. The reason, getting-started
and Help point Windows users to the Linux build inside a WSL 2 distribution with Docker Engine
installed in it, where the gateway is a local address (a browser on Windows then opens only
published ports: `container-ip` links stay inside the distribution); with Docker Desktop's WSL
integration it may not be, and the bridge fails as on Windows (docs/windows-port.md §5;
neither is tested).

## Data viewer (data)

Live measurements next to an agent session: logic analyzer captures, differential probe and scope waveforms,
power profiles, an SDR's I/Q samples; anything that is a number, a level or a note over time. Agents (and scripts
they run, and files their capture tools write) put samples into named **series**; saved **plots** draw them as
lanes under one time axis, or analyse I/Q signals as a constellation, spectrum, waterfall or eye diagram, while the
capture runs. User guide: `docs/data-viewer.md`.

**Server** (`server/src/data/`). `series.rs`: one series is time-ordered samples in two `VecDeque<f64>`s (times in
seconds; relative to the instrument, or Unix seconds when above `WALL_CLOCK_MIN`, reported as `wall`), a rolling
buffer of the newest `max_points` (default 1,000,000, at most 10,000,000; events 20,000). Kinds: `analog`;
`digital`, stored as transitions only (a repeat of the level is dropped but still advances the series' end, so
the line reaches the capture's end), a value above 1 being a bus; `events` (time and a line of text). Times must
not go backwards within a series (a new capture clears first). `view(from, to, buckets)` is what a plot of that
width needs: the samples when they are no more than two per pixel column, else each column's lowest, highest and
first failed reading in time order (so a spike survives), with one sample either side of the window so a line
enters from the edge and a digital lane starts at the right level. `stats` answers a measurement cursor:
analog min, max, peak-to-peak, mean, RMS, stddev, median, p95, p99, the trapezoid integral (charge for A,
energy for W) and its time-weighted mean; digital edges, frequency, period, duty, high and low pulse widths and
the distinct values of a bus. A series' `offset` is added to every time shown or asked for (it lines instruments
up without rewriting what was captured).

`plots.rs`: a plot is `{id, title, kind, lanes, signals, iq, span, follow, linked, markers}`; a lane `{title,
traces, min, max, log, weight}`; a trace `{series, color, hidden, style}`. `kind` is `time` (lanes; a plot stored
before kinds existed reads as one) or an I/Q kind, `constellation`, `spectrum`, `waterfall`, `eye`, which has no
lanes or markers but 1–4 `signals` `{i, q, color, hidden}` (two analog series sampled together, or `i` alone for a
real signal; a constellation needs `q`, a waterfall takes one; switching between I/Q kinds keeps them) and `iq` options `{fft, window, center, rate,
symbolRate, modulation, dbMin, dbMax, scale, style, points}` (`validated()` takes the words people use: hanning,
16-QAM, spectrogram; FFT a power of two 64–16384). A plot only names series, so it can be made before the
series has a sample. `validated()` bounds everything (40 plots, 32 lanes, 8 traces a lane, 64 traces, one series
once); `assign_colors` gives analog traces the first free chart colour (`--plot-N`) once, on the way in, and
leaves digital and events traces at 0 (the viewer draws those in the text colour: their lane names them, so
colour need not carry identity and there is no limit of eight). `auto_lanes` lays out series given without
lanes: analog series of one unit share a lane (a unit-less one is alone, since nothing says it is comparable),
each digital line and each events series gets its own; analog lanes first, then digital, then events.

`store.rs` (`DataState` on `AppState.data`): per project the series and plots, loaded lazily from
`data_dir/data/<project>.json`, which holds **definitions and plots only**: samples are in memory and a restart
brings the same plots back, empty (a file that cannot be read is kept as `<project>.json.corrupt`, never
overwritten). Every writer goes through it, so the rules hold for all senders: an `AppendReq` (`from_json`:
`{series, t, v}`, `points`, `values` with `t0`/`dt` or `rate` (an even stream continues where the series left
off; with no time it is stamped now), one `v`, `events`/`text`; `clear`; unit, kind, label, group, offset,
maxPoints) is refused when it mixes shapes (samples and events, a list of times beside one value…) rather than
guessed at. Everything that could refuse it is settled **before anything changes** (`append`: the series as it
would be is probed on a copy without samples, the body's times are resolved and checked, then it is applied), so
a failed request leaves the series, its settings and its samples as they were and creates nothing. A series
keeps its kind: events into an analog series, or numbers into an events one, are refused; a new series that is
sent events is an events series; a sender who sets `kind` on purpose empties the series. A batch is read whole
before it is applied (at most 256 items); items are then applied in order and one the series refuses stops the
batch there, the error naming it and how many before it were taken. Memory: 256 series a project, 2,000,000
samples a request, at most 64 series named in one request (once each), and past 30,000,000 samples held
(an event counts as 16: it holds text) the biggest series lose their oldest tenth, the writer's own project's
first; buffers are released on clear and shrink. Changes are announced by a 100 ms ticker (`data.changed` names the series that took samples,
`data.series` after a definition, clear or delete, `data.plots`, `data.sources`).

`iq.rs`: the I/Q analysis, pure and synchronous (run with `spawn_blocking` after `DataState::iq_inputs` copied the
window's samples out of the project lock). `extract` pairs I and Q by time (a fast path when they are aligned,
else a merge within 4 ulp), at most 1,000,000 pairs a window (taken as evenly spread runs, so a long window is
sampled whole rather than its newest part); the rate is given, the series' `rate`, or the median spacing, and a
gap over 1.5 periods splits runs. A radix-2 FFT; windows Hann, Hamming, 4-term Blackman-Harris, flat top,
rectangular; a Welch average (50 % overlap, at most 2,000,000 points of FFT work a request) scaled so a tone of
amplitude A reads 20·log10(A) dB (a real signal one-sided); the bins reduced to the plot's width keeping each
column's highest, so a narrow peak survives. A spectrum's peak (parabolic), floor (median bin), channel power,
SNR, 99 % occupied bandwidth and RBW (the window's noise bandwidth). A constellation is a density grid (shades on a
log scale of the count, so a cell hit once shows beside one hit a million times) or the newest points as integers
of range/32767; the range fits the 99.9th percentile. Measurements: power, PAPR, DC offset (dBc), gain imbalance and
quadrature error; with a modulation, EVM and MER against the ideal points at unit power, the carrier phase by the
M-th power (within one sector of the constellation's symmetry) and, with a symbol rate, the symbols taken at the
timing phase with the most energy among 16 (the middle of a flat top). A waterfall is one Welch spectrum per row
(up to 400 rows, row 0 the oldest), shaded between `dbMin`/`dbMax` or fitted (5th percentile to the highest); an
eye folds the samples over two symbol periods from that timing and draws each run as a polyline counted once per
pixel column it passes (so sample instants do not brighten into stripes). Frequencies are offsets from the
centre; the browser adds `center`. `summary` is what `data_query` returns, with absolute frequencies.

`formats.rs`: incremental line decoders, so a file still being written and a finished one go through the same
code: CSV and tables (delimiter and header found from the first line; `Name [unit]` / `Name (unit)` headers give
units; a time column by name or number with `s`/`ms`/`us`/`ns` or an ISO date; no time column: `rate`, else the
caller stamps arrival; non-numeric cells become events; `digital`, `columns`, `prefix`, `group`), JSON lines
(`{"t": …, "name": value}` or `{"series", "t", "v"}`; booleans are levels, strings events) and VCD (timescale,
scopes as dotted names, scalar wires digital, vectors numbers with unknown bits a gap, reals analog). `IqFormat`
decodes binary interleaved complex samples (SigMF's `cf32`, `cf64`, `ci32`, `ci16`, `ci8`, `cu8`, little or big
endian; integers scaled to ±1, `cu8` as `rtl_sdr`'s offset binary), whole samples only.

`sources.rs`: a followed file is a task that polls the file every 150 ms, reads what was appended (whole lines
only; up to 8 MiB a round), decodes off the async workers (`spawn_blocking`) and appends. A file that does not
exist yet is waited for (60 s, and again if it disappears); one that shrinks or is replaced (length below the
offset, another inode, or a different beginning: its first 64 bytes) starts the capture over and clears the
series the source wrote; rows whose time is not a number or goes backwards are skipped and counted
(`skipped`, never fatal); a binary file or a line over 1 MB is an error; a finished import (`follow: false`)
with no times counts its rows as seconds; a byte order mark is ignored. Text cells in a column that also has
numbers (an instrument's `OVLD`) go to a series `<name> (text)` and never turn the numbers into events. At
most 8 running per project, the same file (by its canonical path) never twice. **Only files inside the project
are read**, by the rules of every agent file read (`check_readable`: no hidden path component, no key-like
name, nothing `Sensitive` matches), and **checked again at every look**, not once at the start: the name is
resolved and its canonical path checked as well as the named one, so a file that becomes a link later (to a
key, to something outside the project) is refused, only "not found" is waited for, and the canonical path is
opened with `O_NOFOLLOW`. A decoder takes at most 256 columns or keys and 4096 VCD signals of a file. A binary
I/Q recording (by extension, `format: iq` with `sampleFormat`, or a `.sigmf-data` file whose `.sigmf-meta` beside
it, read by the same rules and at most 1 MiB, gives the type, rate and centre frequency) is read 1 MiB a round,
whole samples only (a part sample waits for the writer), into `{prefix}I` and `{prefix}Q` at `n / rate` seconds;
the first round empties them and sets their rate. It needs `rate` unless SigMF gives it.

`routes.rs`: REST (`GET data`; `PUT series`, `POST series/clear|delete` (names, a non-empty group, or `all:
true`: never "everything" by omission); `POST append`, `view`, `stats`, `export`; `POST iq` (`{kind, signals,
iq, from, to, width, height}`: the analysis of a window at the size of the plot, checked by the rules of a plot of
that kind; a series not there yet is `missing`, not an error); `GET|POST plots` (an existing
`id` is a 409), `PUT|DELETE plots/{id}`; `GET|POST sources`, `POST sources/{id}/stop`, `DELETE sources/{id}`;
series are named in bodies, never in paths, so a name may hold `/`) and the hook scripts post to, `POST
/api/hooks/data/{terminalId}/append`: the terminal's own agent token (or the master token), the project the
terminal's. The hook is outside the device guard, so its body is taken as bytes (16 MiB at most) and parsed only
after the token is checked. `tools.rs`: `data_append`, `data_series`, `data_plot` (create opens the panel with `ui.open`;
the I/Q kinds and options flat or under `iq`, null resetting one), `data_follow`, `data_query` (with `iq` for an I/Q
plot or `i`/`q`: `summary` of each signal).

**Web** (`web/src/features/data/`). `store.ts` keeps the series, plots and sources per project current from the
events and holds nothing large: a plot asks the server for the window it draws (`POST data/view`, one request in
flight, the newest wish wins, at least 60 ms apart; `useChangeTick` says when a series took samples).
`draw.ts` is the canvas renderer with no React in it, so the geometry pointer handlers use is the one drawn:
lanes by weight (analog 3, digital 1, events 1) with minimums, below which the panel scrolls; each analog lane
fits the values in view (the samples inside and where the line crosses the edges, not the samples beyond), fixed
`min`/`max`, or decades when `log`; time ticks in the unit the step calls for or as a clock; analog lines
(1.75 px, broken at a failed reading, steps or dots by `style`), digital steps and buses as boxes with their
value in hex, events as ticks with text, markers as dashed lines through every lane, the cursor with a dot per
trace, a selected range. `math.ts` is the pure part (SI prefixes of a unit, ticks, lane layout, durations) and
`PlotPanel.tsx` the panel (a plot of an I/Q kind is drawn by `IqPlot.tsx`): toolbar (title, Follow, span, fit, linked, add series, PNG, CSV), legend with values under
the cursor, the canvas (wheel zooms around the pointer, drag pans, Shift+drag measures, double-click or End
follows, F fits, +/−/arrows/Home), an overview bar and the measurements table (`POST data/stats` for the range:
only the columns that apply to the kinds shown). A plot's saved layout is the server's; the view (where in time,
following or not) is the browser's own unless the plot is **linked**, when linked plots of a project share it
(`useLinked`; `timeWindow.tsx` holds the window both panels share, so a linked constellation analyses the stretch a
time plot is zoomed to). `IqPlot.tsx` asks `POST data/iq` at the pane's size (one request in flight, at least
100 ms apart) and draws with `iqdraw.ts` (no React): constellation (square, ideal points as crosses at the measured
scale and phase), spectrum (one line per signal, a faint fill under a single one, a peak mark, max hold kept in the
page), waterfall (newest row at the top, a dB scale beside it), eye (I and Q panes). Shaded images are one hue,
each signal's `--plot-N`, fading in over the surface and brightening toward `--fg` (lightness moves one way in
both themes); the spectrum's dB axis holds while what is drawn fits it. Toolbar: kind, style, reference
modulation, FFT size, window, max hold, symbol rate, PNG; the More menu has centre frequency, sample rate, power
range, scale. A measurement strip under it, a crosshair readout under the pointer. `iqmath.ts` is the pure part
(ideal points, pairing `rx I` with `rx Q` by name, colour ramps, `915M`-style numbers). `png.ts` makes a picture
of any plot: drawn again off screen at twice the size without cursor or selection, under its title, window and
legend (and an I/Q plot's measurements), in the theme on screen or the light one; saved, or copied where the
clipboard takes pictures. `DataToolWindow.tsx` (bottom, order 27): series by group with the newest value, count,
span and a live dot, plots, followed files; Plot, I/Q (a constellation, spectrum, waterfall or eye of the
selection), CSV, Clear, Delete, Follow file… (asks a recording's rate, and its sample type where the name does not
say, and opens a spectrum of it). Commands: Show Data, Open Plot: …. Desktop only.

**Verified:** Rust unit tests (series ordering, rolling, digital transitions, thinning keeps a spike and a gap,
statistics, offsets; plot validation, colours and automatic lanes; every append shape, persistence across a new
`DataState`, CSV export; every decoder), integration tests through the router (a capture over REST, the hook with
the right, another and no token, agent tokens refused on the rest of `/api`, the tools end to end including
`ui.open`, a followed file written while it is read, truncation, VCD import, refusals of `.env`, hidden folders,
keys, `..`, absolute paths outside and links to either); web unit tests (maths, drawing against a recording
canvas, the store against its events, lane choice); headless Chrome against a scratch instance with a synthetic
capture streamed through MCP, REST and a followed CSV (live follow, hover readout, wheel zoom, drag pan,
Shift+drag measurement, the tool window, a 1 MS/s probe waveform, a plot made before its data, both themes).
An independent read of the slice (a second model, given the code and the security rules, not the author's
conclusions) found, and tests now pin: a followed file that became a symlink after it was checked, a hook that
parsed 64 MiB before looking at the token, a numeric column with one word in it that turned into events and
lost its samples, a note into an analog series that did the same, appends that failed half way, open-ended
windows that collapsed to three points, digital columns that ended on the wrong level, one out-of-order row
rejecting a whole chunk, a byte order mark hiding the time column, and unbounded name lists and batches.
I/Q plots (0.24.0): Rust tests of the FFT against a plain DFT, tone level and frequency, a real signal's one-sided
spectrum, occupied bandwidth, pairing and chunked extraction, the rate estimate, EVM of clean, noisy and turned
QPSK, I/Q imbalance and DC, symbol timing, constellation shading and dots, a waterfall of a moving tone, the eye,
the polyline counted once a column, plot validation and colours, every binary sample type, a recording followed
while it is written (a sample split across two writes), SigMF metadata and its refusals, `POST data/iq` for every
kind and its refusals, and the tools end to end (EVM and the peak 1 kHz above a 100 MHz centre read back); web
tests of pairing, ideal points, ramps, the steady dB axis, max hold, number parsing, layout, readouts and a
spectrum drawn against a recording canvas; headless Chrome against a scratch instance with 16-QAM (Hann pulses,
8 samples a symbol, turned 10°, noise, a CW spur and a sweeping tone) streamed live at 250 kS/s: every kind,
dots and vector, max hold, hover readouts, both themes, and the PNG of every kind (and of a time plot, and on a
light background) checked as a valid picture.
**Not verified:** a real logic analyzer, power profiler or SDR (the data is synthetic; SigMF and the binary types
only from files the tests wrote), captures of tens of millions of samples in the browser, copying a picture to
the clipboard (headless Chrome has none), Windows (it builds and its tests are portable, but nothing ran there).

## Agent skills (skills)

What the agent CLIs can load as skills in a project, from where, and what the lot costs every session; and the few
skills Workbench itself offers. The CLIs share the `SKILL.md` format (agentskills.io) and differ in where they look, so the
overview is a table of rules, each from the CLI's documentation or source. User guide: `docs/agent-skills.md`.

**Server** (`server/src/skills/`). `parse.rs`: front matter (`serde_norway`; a block that does not parse leaves no fields and
says why, as Claude Code loads such a skill with no metadata), lenient flags (`yes/no/on/off`), `allowed-tools` split with
parentheses kept whole, shell injection found outside fenced code, and the checks (`front_matter`, `no_description`,
`description_long` at Claude Code's 1,536 characters or the standard's 1,024, `name_mismatch`, `name_invalid`, `name_refused` and
`name_too_long` (Claude Code 2.1.299/2.1.292: hidden, direction-changing or blank characters or `<` `>` in a file or folder name
make it skip the skill, an error; the same in `name:` or more than 256 characters make it ignore the name, a warning), `long_text`;
`nested_sandbox` (a remark on nested skills when `sandbox.enabled` is on in any layer of an account's settings: Claude Code 2.1.319
loads them only for a session started in their folder); a plugin whose `hooks/hooks.json` has a non-empty `modules` array and is
enabled is a mod: `Discovery.notes` says so once per plugin (`Roots.mods`), since it has no skill to list;
a command without a description is a remark). `discover.rs`: `Account::resolve` (the account's folder from its configured
`CLAUDE_CONFIG_DIR`/`CODEX_HOME`/`KIMI_CODE_HOME`/`GEMINI_CLI_HOME`, else Workbench's own variable, else the default under
the home it is given: tests pass a scratch one, `SkillsState::set_home`) and the roots of each CLI: Claude Code
(`<dir>/skills` without `synced`, `skills/synced/<account>/<name>`, `commands`, plugins, a managed folder, `.claude/skills`
and `.claude/commands` from the project up to the repository root, and `.claude/skills` in folders up to three levels below
it, skipping hidden and dependency folders and never following links), Codex (`$CODEX_HOME/skills` recursive to depth 6,
`.system`, `~/.agents/skills`, `.agents/skills` and `.codex/skills` from the repository root down to the project,
`/etc/codex/skills`; the loader's `host_roots.rs`), Gemini CLI (`<dir>/skills`, `~/.agents/skills`, the project's `.gemini` and
`.agents`), Kimi Code (`<dir>/skills` with loose `.md` files, `~/.agents/skills`, the repository root's `.kimi-code/skills`
and `.agents/skills`, `extra_skill_dirs` of its `config.toml`; the 2.2.0 bundle's `skillRoots`). Plugins come from
`plugins/installed_plugins.json` (the cache keeps every version it fetched), only below Claude's own plugin folder, only
the entry for this project, enabled by `enabledPlugins` of the merged settings; a plugin's commands are listed as skills,
as Claude Code does. A scan gathers hits, merges the ones reached through several roots (`~/.agents/skills` is read by three
CLIs; links) by canonical path with the union of their readers, and builds each entry once. An entry keeps how **each
account that reads it** sees it (`Seen`: active, name-only, off, or hidden, and whether only the user starts it), because
accounts never meet: a setting turns a skill off, and a personal skill hides a project skill of its name, only for the
account it belongs to. Then: `skillOverrides` and Codex's `[[skills.config]]` apply to the account whose settings they are
(before precedence, so a skill that is off hides nothing); precedence runs per account (Claude Code: managed over personal
over project, a skill over a command; Kimi Code and Gemini CLI: project over personal over extra; Codex lists them side by
side, so only a remark); `settle` gives the skill its one status, the best of its readers' (`shadowed` or `disabled` only
when no account has it), with a `per_account` remark saying for whom it is off or hidden; and the costs: a listing line is
`- name: description` (+ `when_to_use`, cut at 1,536 characters), four characters to a token, nothing for a skill only the
user starts, the name for `name-only`, nested skills left out (Claude Code lists them once a file below is read); each
account's skill count and listing cost follow its own view (a skill's own cost is the longest line among the accounts that
list it). Bounds (`Limits`, `Walk`): reading a folder costs one unit and one more for each name in it, so links that make one
big folder look like many cannot multiply the work; each root may cost 20,000 units, the roots of someone else's content (a
repository, plugins, claude.ai's sync: those with a `boundary`) 100,000 together, so a flood in one root leaves the others and
the user's own folders alone; the search below the project has 200,000 of its own (a repository decides how many folders it
has, and that must not leave the user's own skills unread); 5,000 names are read from one folder, and 1,500 skills in all;
each cut says so in `notes` (tests lower the limits through `Inputs.limits`). 256 KB per `SKILL.md`, 300 files listed per
skill (read from a folder to 1,200 names), six levels for Codex's recursion; a non-regular file is never opened; a project
file that leaves the machine (Windows) is not read. A repository's content stays inside the repository
(`Inputs::repo_boundary`): the project's own skill folders are looked for from there down to the project, and links must stay
inside it. It is the project itself when the "repository" holds the home folder (a dotfiles checkout in `~`), so such a
project neither takes `~/.agents/skills` for its own folder nor can reach `~/.ssh` through a link. Codex's repeated-name remark
is per account, like the rest.

`session.rs` reads the **skill listing a Claude Code session received**, which is the only way to know its built-in skills
(`/init`, `/loop`…; in no folder) and what it really loaded: the project's newest transcripts under
`projects/<slug>/` (`terminals::claude_project_dir`), the first `attachment` line of type `skill_listing`
(`names`, `content`; undocumented, so read leniently: another shape gives nothing and nothing else depends on it), with caps on
lines (3,000), bytes (16 MB) and line length (2 MB; a longer line is skipped unread), and the text split by walking the
names in order (descriptions run over several lines and names hold colons). Skills in that listing that no folder explains
become `builtin` entries (nothing on disk tells a skill built into Claude Code from one removed after that session began, so
the panel says both; Workbench's own bundled names are never counted as built in, so removing one from the window does not
make it reappear there); the others get `in_session` (not for a nested one, or one that is off, hidden or only the user's to
start: none is meant to be in the listing).

`catalog.rs`: the bundle is `skills/` embedded with `rust-embed` (read from disk in debug builds). **Install** copies a
skill into `<account folder>/skills/<name>/` (a fresh install is written into a hidden folder and renamed, so a failure
leaves nothing behind that looks like someone else's) and writes `.workbench-skill.json` last: the skill, the version, each
file's SHA-256. State per account is derived from it: `available` (no folder), `installed`, `update` (the bundle changed,
nothing edited: files replaced, files a newer version dropped removed, files the user added kept), `modified` (a listed file
differs or is gone: only `force` replaces or removes) and `foreign` (a folder without the marker, or with another skill's:
never touched; the same state for a marker that lists a path outside the folder). A skill is labelled Workbench's in the report
(`workbench`) only when it sits directly in the skills folder of an account the catalog offers skills for (`is_target`:
Install writes there, and the catalog follows those folders), is named after a skill of the bundle and its marker holds up
(`installed_as`): a copy in `~/.agents/skills` or in another CLI's folder, or a marker on any other folder, says nothing and
the skill stays an ordinary one in its group. The offered accounts are the enabled Claude Code and Codex ones that are installed (those get the MCP tools).
`routes.rs`: `GET /skills` → `{agents, skills, catalog, notes}`; `GET /skills/{id}` → `{skill, text, truncated, files,
filesTruncated}` or, for `wb:<name>`, `{catalog, text, files}`; `GET /skills/{id}/file?path=` → `{path, text, truncated, binary}`;
the two writes take `{skill, account, force?}` and emit `skills.changed`. Everything blocking runs in `spawn_blocking`.

**Web** (`web/src/features/skills/`). `logic.ts` (filters, grouping by account folder, the summary, install choices; pure,
unit-tested), `SkillsToolWindow.tsx` (right, 70: summary card, search, groups folded above eight skills, the Workbench group),
`SkillPanel.tsx` (the `skill` panel: facts, what it can do on its own, issues, a file browser, `SKILL.md` rendered by the shared
`Markdown` or as source, relative links between a skill's files, the install card), `Provider.tsx` (refetch on
`skills.changed`, `settings.changed`, `projects.changed`). Desktop only.

**The bundled skills** (`skills/`): `workbench` (routing and etiquette), `workbench-report-card`, `workbench-data-capture`,
`workbench-debug-session`, `workbench-project-setup`, `workbench-avatar` (drawing, rigging and driving a session's avatar). Text only, the portable front matter, each opening with the guard that
it applies only where the `workbench` tools exist. They add what tool descriptions cannot: *when* to reach for a tool
(MCP tools may be deferred behind a search, so intent routing needs a description loaded up front), workflows across several
tools in the order that works, the limits and refusals found in the code, and facts that exist nowhere in a user's repository
(the `.workbench.toml` schema, the report sandbox). A test fails the build when a skill names a tool that does not exist,
links to a file it does not have, has a TOML example that does not parse as `ProjectFile` (or `GlobalConfig` when it says
`# config.toml`), a JSON example of `workbench-avatar` that does not parse, or holds a design (a complete one with `svg`, or a call without it
merged, as `avatar_design` merges it, into the last complete design before it in its file, else the one after it) that the
avatar validator refuses or warns about or that costs too much to draw (`avatar::affordable`, test-only: the estimate a design call
meets before the look is drawn), or front matter that does not parse or uses a key other CLIs reject.

**Verified:** unit tests (front matter in every YAML style skills use, the checks, the session listing including a 2 MB line,
every root rule with scratch folders laid out as each CLI lays its own, plugins by registry only and not outside Claude's
folder or for another project, shadowing per CLI and per account (two accounts with a skill of one name, a setting that turns
one off for one account), a repository with thousands of folders or files, a project inside a home that is a repository, a hostile tree and a FIFO, the marker only in a personal folder, install,
update, edit, restore and remove, hostile markers and links that would carry a write or a delete out of the folder, and the refusals), the routes through the real router (path escapes, a link leaving a skill,
agents refused), web unit tests, and headless Chrome against a scratch instance with a fake home (generic skills in every
place, two CLIs, a transcript with a listing): both themes, filters, the panel, installing and removing with its confirmation.
A read-only look at a real `~/.claude` (a personal skill, 13 synced ones, two plugins whose cache holds eleven versions of
one of them, a 22 MB transcript; 10 ms) found exactly the 45 skills its newest session was given, 18 of them built in, none
missing and none unexplained, with a listing estimate within 0.2% of the characters that session measured. **Not verified:** Codex, Gemini CLI
and Kimi Code themselves (none installed here; their folders come from their documentation and, for Codex and Kimi Code, their
source), Windows (the paths compile and the tests are portable, but nothing ran there), a dev container's accounts.

## Avatar (avatar)

A hosted agent session can have a **live avatar**: a small animated character over the Workbench window that the session draws
itself (an SVG subset, with JSON for pivots, parents, roles, animations, states, drives, mouth and voice), that says the session's short lines
as captions and, where the user chose voice in that browser, aloud with the browser's speech synthesis, asks the user questions
and takes the answer (a click on a choice, typed text or dictation), and mirrors the session's state. In the wide form the
figures walk about the dock area and meet. By default (`[avatar] sessions = "any"`) a session gets one with its first design,
say, ask or act call (`avatar_status`'s description asks it to make that call only when the user asked for an avatar or its
instructions say to use one); it also starts with one from the composer's **Avatar** option or `workbench_start_session` with
`avatar`,
and the user gives one later with "Avatar: Give This Session an Avatar" or the status-bar widget's menu. With `sessions =
"asked"` only the user gives one; switching to it takes no avatar away (each is turned off for itself). The user turns any
avatar off, and no session turns it on again. Claude Code (anywhere) and Codex (on the host) drive it with five MCP tools,
every other session with `workbench avatar` on the host or `curl` against the hook routes in a dev container. User guide:
`docs/avatar.md` (in the app, the Help page `avatar`).

**Server** (`server/src/avatar/`). Every way in (tool, hook route, command) calls the same state functions and gets the same
words back. `text.rs`: `plain(s, max, mask)`, the one function for every text an avatar carries; `look.rs`: the pure validator
and a look's wire types; `preview.rs`: the look drawn as a PNG for the session (*Pictures*); `builtin.rs`: Workbench's built-in
motion made from a stored look's roles, boxes, pivots and rest matrices as `lib/builtin.ts` makes it (`builtin::needs` is the
rule of which built-ins a look gets: roles, and for think a gaze above 0; `look::builtins` asks it of the typed look for the
status, the design answer and gestures, and a test holds that equal to `builtin::names`, what a picture makes); `store.rs`
(`AvatarState` on `AppState.avatar`): limits, wire types (`AvatarInfo`, `Line`, `Ask`,
`AvatarList`), records, ids, files, events, what terminal events do (`on_event`, `reconcile`) and what only time ends (`sweep`,
every 5 s); `session.rs`: what a session may do with its own avatar, and every answer text; `device.rs`: what only devices do;
`routes.rs`, `tools.rs`, `cli.rs`, `brief.rs` with the `guide*.md` files; `examples/`: golden designs. One store lock covers a
record, its file and its events (an avatar's events leave in the order of its changes); it is never held across an await and
nothing is asked of another slice under it (a design is validated under a `designing` lock of its own). A record (one per agent
terminal; a new one is made, and one of a session back from History is kept, only while there is room: fewer than
`MAX_AVATARS` records of terminals that are open or not exited (`store::live`, kept in `Record.live`) with the room held for
starts (`Inner.held`), as `store::room` counts; History records stay and take none, and every stored file of a loaded agent
terminal is read at a start, also beyond that) holds
`on` (false: off; nothing is shown or said, the session's calls are refused), `unreadable` (it is off because the switch of its
stored file could not be read, until a device turns it on),
the design (`name`; `look`, `null` for the built-in default; `voice` `{lang, prefer, pitch, rate}`), `designed` (exactly while
it has a look of its own), `revision` (one more per change of the design, 0 at each server start), `via` (`tools` or `command`:
first `avatar::via_for(kind, in_container)`, then the interface used last), `unbriefed` (the session is still to be told of its
avatar: see *Telling*), `held`, `ask` and `lines` (newest last, at most 30; the open question's own line is never pushed out).
`GET /api/avatar` answers `{enabled, sessions, avatars, asked}` (`asked`: running sessions that called for an avatar they lack,
at most 64; empty under `any`, where none waits for the user to give one). `data_dir/avatar/<terminalId>.json` keeps `{version,
on, via, name, designed, look, voice}`, and `unbriefed` and `unreadable` only while they are true, as compact JSON (a few
hundred bytes more than the look the validator measured). It is read back, after a leading byte order mark, through the
validator a design call passes: one that fails is kept as `.corrupt` and the record starts from the default design (no name,
the default voice, `designed` false), but a file that is JSON with a boolean `on` keeps that `on` (an unreadable design never
turns an avatar back on); a file whose `on` cannot be read (not JSON,
larger than 256 KiB, an I/O error, a switch that is no boolean) leaves the avatar off and `unreadable`, and the log's warning
names the cause and what the avatar is now. A record made later for a terminal without one (`session::gate`,
`device::turn_on`, `store::created`) takes over that terminal's stored file as a start reads it (`store::take_over`, under the
store lock: it masks nothing and asks no other slice), never a default record over it. The file goes with the terminal;
lines, questions, leases and rate windows are memory only.

**Calls and lines.** A call has two steps. `session::gate(state, tid, call, via, now) -> Pass` needs no body: avatars enabled
(else 403 "avatars are switched off in Settings"), a running agent session (400), an avatar (with `sessions = "any"`, the
default, one is made: the one its stored file holds, else the default look with `via` of this call, unless there is
no room (`store::room`, 429); otherwise the session joins `asked` and gets 409 naming the Avatar option and
the command), on (409 `TURNED_OFF`, or
`UNREADABLE` "Workbench could not read this avatar's stored file, so it is off until the user turns it on. Say it in the
terminal instead." while the record is `unreadable`; the same words are the status note and a picture's refusal), within its
rate (429, refused attempts
counted); a status call needs only the first two and its rate, and makes no record: a session without an avatar reads "This
session has no avatar yet: it gets one with its first design, say, ask or act call." with `allowed: true` under `any` (the
429's words with `allowed: false` while there is no room for one), the 409's words with `allowed: false` under `asked`. Then `design`, `say`, `ask`, `act` or `status` checks its whole request
before anything changes; while the session needs a permission or an answer, `say` and `ask` answer 409. `say` queues a line (`L<boot>-<n>`; `<boot>`, four base-36 characters of the start time, keeps ids unique across
restarts), emits `avatar.say` and returns at once with what became of earlier lines (each told once); with `wait` it returns
when a device reported the line spoken, skipped or failed, 1.5 s after it was only shown with no tab holding it, or after its
estimated speech time and 10 s (at most 50) with the best outcome known; a line a tab holds is waited for up to 50 s
(`MAX_WAIT_TOOL_SECS`) and answered "is waiting to be presented" while it still has no outcome, and "not heard" is only for a
line nobody took. A line that reads like code, a path, a URL or Markdown is answered "It will be read out literally: use plain
words." A tab claims a line to say it aloud (`claim {tab, release?}` → `{speak, leaseMs, retryMs}`): the first gets a lease for
its estimated speech time (15 characters a second) and 15 s, the holder renews it, others learn when to try again. Nobody claims
a line older than 60 s (`LINE_STALE_SECS`), except that the holder of a live lease may renew it until the line is
`LINE_HELD_MAX_SECS` (240 s) old. Devices report `spoken`, `skipped`, `failed`, `shown` or `hidden` (`heard {outcome, voice?}`)
and a line keeps the best (`spoken > skipped > failed > shown > hidden > unheard`; `shown` and `hidden` are soft). One that no
device took up within 60 s and no tab holds becomes `unheard`, and the session is told to stop speaking until the user writes;
`shown` reads "shown as a caption, not spoken" (the server does not know why). With 3 lines waiting another is refused (429).

**Questions and replies.** `ask` takes a question (300 characters), up to 4 distinct choices (40 each) and `freeText` (default
true, needed without choices), emits `avatar.say` and `avatar.ask {change: "opened"}`, and waits `waitSeconds` (default 45; at
most 50 for a tool, 110 for a hook request) from the moment a device acknowledged it, or returns `unseen` when none did within 5
s (a live lease on the question's line counts as acknowledged: a question being said aloud is not unseen). A new question
supersedes the open one; the same text and choices are the same question, its earlier call handed off (`timeout`). Unanswered it
stays open (`{askId}` waits again, `{cancel: true}` withdraws it), and the answer tells the session not to ask again. It closes
`answered`, `dismissed` (by the user, or with the avatar turned off), `withdrawn`, `superseded`, `session_ended` (exit, closed
tab, removed terminal, server stop) or `moved_on` (idle to working with nothing waiting and no avatar reply within 5 s: the user
answered in the terminal). `POST …/reply {askId?, text?, choice?, via: click|typed|voice}` never guesses: with `askId` it
answers exactly that question (else 409 `not_pending`, nothing sent), without one it is a message. A waiting call gets the
answer (`{delivered: "answer"}`); otherwise it is pasted (`{delivered: "prompt"}`) through `POST /api/agents/ask` in-process,
which refuses while the session shows a dialog, is starting or is not running, waits up to 10 s for the session's own first
prompt to go in, waits for a pause in the user's typing, and withholds the Enter when a dialog opened during the paste. Such a
reply (`terminals::PASTED_NOT_SENT`) went in and stands in the input box: it is recorded as delivered (`{delivered: "inBox"}`),
the user's line pushed and its question closed `answered`, so a second reply to it is 409 `not_pending` and nothing is pasted
twice. Any other refusal records nothing and leaves the question open; meanwhile a second reply, the session's ask calls and a
dismiss answer 409 `busy`. The paste and what records it run in a task of their own, which the request waits for: a request that
goes away
between the paste and the Enter cannot leave a question open with its answer half delivered. The prompt is a fixed frame, `[via
avatar, answer with avatar_say] Answer to question Q…: choice 2, "Not yet"` (`, dictated` for dictation, "your avatar say
command" for a command session, the bare text for a message), with the user's own words, which the transcript and events carry
masked. A call whose client went away leaves the question open, or pastes an answer it already held, once; when that paste is
refused the answer is lost and a warning is logged.

**The look.** `look::apply` reads the artwork with quick-xml into a closed, typed, bounded tree (`Look`): element and attribute
names come from its tables, every value is parsed and written again, references are bare ids inside the document. Drawn: `g`,
the shapes, `text` and `use` (`href` or `xlink:href` of a local `#id` only: a `g`, shape or `text` of the artwork, not inside a
`clipPath`, `mask` or `filter`, not around the `use`, and holding no `use` itself, so nothing recurses; a `use` counts its
target's elements against `MAX_ELEMENTS`, and one with an id is a part, its box the target's moved by `x`, `y`); in `defs`
gradients, `clipPath`, `mask` (`g` and shapes), `filter` and the `g`, shapes and `text` a `use` repeats, all inert there. A
filter holds up to `MAX_FILTER_PRIMITIVES` of `feGaussianBlur`, `feDropShadow`, `feOffset`, `feFlood`, `feColorMatrix`,
`feComposite`, `feBlend`, `feMerge` (`feMergeNode`), `feMorphology`, `feTurbulence` and `feDisplacementMap`, whose `in` and
`in2` name `SourceGraphic`, `SourceAlpha` or an earlier `result` of the same filter. `mask`, `filter` and `clip-path` are
`url(#id)` of an element of that kind (a region share at most 1000%); `stroke-dasharray` and `stroke-dashoffset` are kept.
SMIL, `class`, `font-family` and a few more are dropped with a counted warning; scripts, `style`, `image`, `a`, `pattern`,
`symbol`, `foreignObject`, `feImage`, `feTile`, the lighting primitives, `feComponentTransfer`, `feConvolveMatrix`, a CSS
filter function, an `href` to anything but a local id, event attributes, anything that reaches outside the document or is not
named, and any limit exceeded refuse the whole call, the problems grouped by kind with what is accepted. What stands inside
`defs`, a `mask` or a `clipPath` never moves: naming it as a part refuses ("<id> stands inside defs, a mask or a clipPath,
where nothing moves"). A `transform` attribute on a moving part is kept, under its motion. Pivots (in the coordinates the part
is drawn in, inside
its own transform and its groups'); `parents` (part to part: the
child moves with everything that moves its parent, as if it were nested in it, while it keeps its place in the drawing order;
not for a part nested in the other, no circles, also through nesting, chains of 8); roles (`body`, `head`, `eyes`, `pupils`,
`armL`, `armR`, optional: through them the built-in breathing, blinking, gaze, state poses and gestures drive any character);
the session's own keyframe animations (translate, rotate, skew and scales relative to rest; paint, the opacities,
`strokeDashoffset`, `d` and geometry absolute; an ease by name or a cubic bezier of four numbers; one with a built-in's name
replaces the built-in); the map of nine states (Workbench chooses the state, never the session); drives (`{input, target, prop,
values, at?, ease?}`: `lookX`, `lookY`, `mouth`, `pace`, `turn` or `held` moves a prop of the session's own parts; paint and
the opacities only from `pace`, `turn` and `held`, which the browser moves slowly, with at most 2 values along `pace` or `held`
and 3 along `turn`, at least 0.34 apart in `at`); mouth drives and gaze are checked in the same pass. Flash: paint and opacity
keyframes stay 0.17 s apart, never ease `step`, `outElastic`, `outBounce` or a bezier whose y1 or y2 leaves 0 to 1 (the back
eases stay allowed), in tracks and drives alike, and a loop's paint ends as it starts. Two warnings come from the rig and never
refuse: a role arm
(`armL`, `armR`) without a pivot where built-in wave or cheer moves it (they can only wiggle it), and a drive whose value at
its input's rest (the middle of `lookX`, `lookY` and `turn`, the start of `mouth`, `pace` and `held`, sampled as the browser
samples it) lies further from the prop's rest than can be seen (a tenth of its swing, but at least 0.01 and at most 0.03 of a
scale, 0.5 and 2 degrees, 0.02 and 0.1 of an opacity, 0.2 and 1 percent of the viewBox for a length; `unseen`) (0, 1 for
scales, for the absolute props the artwork's own value or what the part inherits, a plain colour, `none` or a number that
something it draws shows; `rest_value`), except a keyframe at the rest that hides the part with a scale or an opacity of 0; such
drives are one warning, the first in full and the others by their place. Then the changed look is drawn at rest,
in a process of its own, before it is stored (*Pictures*): one that cannot be drawn is refused whole, "… Nothing was changed.",
and so is one that would cost more than a picture may at the costliest moment its motion moves it to.
Only the tree is stored and sent (the wire format writes `parents` and `drives` only when they hold something); the browser
checks it again (`checkLook`: a fresh object from allow-listed keys) and builds React elements from literal tables
(`lookElements`), so no markup a session wrote reaches the DOM. A call with `svg` is a new look (`keep: true` keeps what still
fits), one without merges the fields it sends (`pivots`, `parents`, `roles`, `animations` and `states` by key, `null` removing
one; `mouth`, `gaze`, `drives`, `voice` and `name` replace); a device's reset restores the default look and keeps the name and
voice. The answer lists each part with an id, in drawing (document) order, with its box and pivot (and its parent), its
animations and drives, one line of what else the design holds (`Also stored: roles …; states …; mouth moves …; gaze …; voice
<lang>.`, only what is set, at most 160 characters with long lists counted; `Also stored: no roles, states, mouth, gaze or
voice.` for a look without them; for the default look only a voice), its use of the limits, the built-in motion that applies
and the warnings; with the tools it carries a picture of the
look at rest (*Pictures*), and `avatar_status {look: true}` gives the stored design back as a design call (`to_svg`).

**Pictures** (`preview.rs`, `draw.rs`). A session cannot see the browser, so it is shown what it drew.
`preview::draw_sheet(look, pose)` draws the look in one pose 264 px on the light and on the dark panel side by side, and under
each the whole figure at 56 px in the same pose (at rest for a picture at rest) and its face at 40 px, always at rest (the
square the browser crops around the head, never tighter than a tenth of the viewBox's smaller side, as `faceViewBox`, without
the parts the browser's face leaves out); with `pose.zoom` (a part id) the two large views show the square around that part.
`preview::draw_strip(look, animation, frames, inputs, zoom)` draws 2 to 8 moments (default 6) of an animation, 132 px each, on
the light panel, with the inputs held in every moment: a one-shot from its start to its end, a loop as one round (moment i at
i/n); with `zoom` each moment shows the square around that part at rest. Both answer a `Picture`: the PNG; `spent`, the
estimate of the figure in that pose (a strip: its costliest moment) in the full view at 264 px, whatever the panels show;
`rest`, the same at rest; and `played` (`builtin`, `looping`, and for a pose `moment`: `Moment {at, chosen: Given | Furthest |
Unmoved, still}`). The text beside it says what it shows (nothing is written in the picture): `tools::picture` makes the caption
once,
after drawing, from what the child reported. A pose is one of the look's animations at a progress and the inputs `lookX`,
`lookY` (a vector at most one long), `mouth`, `pace`, `turn`, `held`, applied as the browser engine applies them (animation,
drives, mouth entries, gaze, `parents`). Without a progress, `Model::furthest` takes, of 17 even moments and every moment a
track reaches a keyframe, the earliest with the largest sum over the animation's tracks of how far each is from what its part
shows without the animation, as a part of the furthest that track goes (0, 1 for scales, the artwork's own number, colour or
`d`; a colour counts by its channels, `d` by its numbers), and 0.5 when no track changes what it sets; the caption names the
moment, and adds "At <t> <name> is where it rests: give another at." when the posed figure is drawn exactly as the figure
without the animation (`Model::draws_as_without`: the same SVG, or the same pixels on the light panel). The gaze is a
vector on screen, mapped through the inverse linear part of the pupils'
rest matrix (their own transform included) and used as it is where that cannot be inverted; a one-shot is drawn as a gesture
plays it, without the page's blend in and out, a finished track holding its last keyframe to the end of the run; a `text`
without font-size is 16, as in the browser; text is set in the system's sans-serif family with a short list to fall back on
(symbols, mathematics, monochrome emoji, one CJK family), and a character none of them has is drawn as a box (the browser has
more fonts). An animation is the look's own, else Workbench's built-in one of that name made from its roles (`builtin.rs`,
number for number as the browser makes it, its arm turns and lifts worked out on screen through each arm's rest matrix, so a
mirrored or turned arm is raised up and outwards too: the `*.builtin.json` fixtures of the examples, and of the parity looks in
`examples/parity/`, one stored look for each rule the examples do not reach, are checked by a Rust test and by
`golden.test.ts`); the caption says when it is Workbench's, and another name is answered with a sentence that lists both
kinds. The renderer reads the stored look as JSON
in the wire format, as untrusted data again: it writes the SVG it renders from its own tables (tags, attribute names,
keywords), prints an id or a reference only when it matches the id pattern and resolves to an element of the right kind, bounds
the walk (elements, `use` expansions, depth, list lengths), and gives usvg no resources directory and an image resolver that
resolves nothing; what a session wrote (`frames`, `pose.animation`, `pose.zoom`, the keys of a pose) is masked before the
renderer can quote it. Before it draws, `preview` costs the parsed usvg tree the way the renderer sizes its layers: filter work
(`FILTER_WORK`, 60 passes of a cheap primitive over the panel; a drop shadow over the whole figure is about ten, a blur six),
layers the size of the panel (`LAYER_WORK` 60: every group that is filtered, masked, clipped or not opaque is one, a mask or a
clip one more, a layer inside a layer sized with its shift), the largest single layer (`LAYER_MOST` 30 panels, which a filter
on a part squeezed one way and stretched the other exceeds), coordinates beyond `LAYER_COORDINATES` (1e8 px), how far stroked
shapes and texts reach (`REACH_MOST`, 400 panel widths) and dashes (`MAX_DASHES_DRAWN`); over any of them it answers a sentence
that says what to change. Every panel, whatever its size, may cost what the 264 px view may (`Cost::over`), so the 56 px
figure, the 40 px face and the 132 px moments never refuse what the large view draws, and a moment of a strip is drawn only
where the same pose would be (its large view, whole or close up, within the budget) and refused in that pose's words (filters
and layers rounded up there, as in the cost lines); a close-up over the budget answers "the
close-up of <part> costs too much to draw (…): look at a larger part, or at the whole figure without zoom". That estimate is a
first answer, not the bound. The bound is a process of its own (`draw.rs`): the
server never renders. It starts its own program again as `workbench avatar-draw` (a hidden subcommand, `avatar::draw_child`),
writes the look and what to draw to its standard input and reads the PNG from its standard output (what it cost and what it
showed as one line of JSON on standard error: `filters`, `layers`, `rest`, `builtin`, `loop`, `at`, `chosen`, `still`, a
missing field read as before; status `EXIT_REFUSED` with a sentence of `preview`; any other end means the drawing died of the
look). Before it reads a byte the child limits itself: `CHILD_MEMORY_BYTES` (1 GiB) of address space, `CHILD_CPU_SECS` (6 s) of
processor time, no core file, the lowest priority, and on Linux it ends with its parent. The server waits `DRAW_WAIT` (8 s) and
kills it, and a caller that goes away takes its drawing with it; on Windows only the wait and the kill apply. Whatever the
renderer does with a look (an allocation that fails, a loop that does not end, a panic), one picture is lost, with the sentence
"this look could not be drawn within the memory and the time a picture may take: …". Turns (`tools.rs`): two drawings at a time
for all sessions (`PICTURES_AT_ONCE`), at most `PICTURE_WAIT` (20 s) for a turn, then 429; one drawing at a time per session
(429 "A picture of this avatar is being drawn…"); after a drawing that died of its look the session's pictures pause
`AFTER_A_COSTLY_ONE` (30 s), its design calls do not. An avatar that is off is not drawn (`TURNED_OFF`, or `UNREADABLE`); a
session without an avatar, where sessions take one themselves, is told to draw one (`NO_LOOK_TO_DRAW`). A design call has three
steps (`tools::design`): `session::design_check` validates and applies the call; the child, asked `draw::Want::Design` (request
key `design`), draws a changed look at rest and then estimates its costliest moment while it moves (`preview::moving`); and only
then does `session::design_store` store it. `moving` draws nothing: it takes each animation alone (the look's own and the
built-in ones) at its tracks' keyframe moments, `PEAK_MOMENTS` + 1 even moments, the moment a pose calls furthest and halfway
between all of these, and each input that drives or lip sync read at its ends, at the drives' own keyframes and halfway
between; ranks them by `Model::grown` (the area of the filtered, masked, clipped or half-transparent groups under their live
matrices and sizes); estimates in full, as a picture would be, the `PEAK_TRIES` best per animation, with its furthest moment,
and per input; and, only when nothing alone is over, one pose for each state that lists two or more animations, with those
animations and every input at their costliest at once, since a state's animations and the drives play together and their
scales multiply (gestures replace one another and are not combined). Over the same budgets as at rest
the child ends with `EXIT_MOVING` (4) and `Over::moving`'s sentence, which names where ("in its animation <name> at <t>", "in
Workbench's built-in <name> at <t>", "in its drives on <input> at <v>", "with its mouth open <v>", "when the animations of
its state <state> play together, each at its costliest") and what to change; `NotDrawn::Moving` makes it a 400 that ends "Nothing was
changed.". A look that cannot be drawn at rest is refused too and nothing changes (when the call left the artwork as it was,
that refusal says that the stored artwork is what costs too much); a design another call changed in
between answers 409 (`CHANGED_MEANWHILE`, "… send this call again"). The design answer ends with the picture's caption and,
when filters or layers come to one area of the viewBox or more, "Drawing cost: about N of 60 for filters and M of 60 for
layers, both in areas of the viewBox: …" (`session::cost_line`, at most 238 characters); `avatar_design` returns it as
`ToolOutput::Images` (plain text for a session that drew nothing, "No picture: …" for a stored look that cannot be drawn now).
`avatar_status` with `picture: true`, `pose` or `frames` (and `count`; `frames` with `pose` holds the pose's inputs and its
`zoom` and refuses its `animation` and `at`) puts the caption first, then, only where the pose costs one or more other than
the look at rest in either number, "In this pose drawing costs about X of 60 for filters and Y of 60 for layers; at rest A and
B." (`PictureRequest::cost`; a strip: "In its costliest moment …"; past the budget, which only a close-up is drawn at, it adds
"Past 60 only a close-up of it can be drawn."), then the status in one line (`Status::brief`: the name, or "Your avatar
(no name yet)", the revision and ", off" when it is off, a held gesture, an open question, then `BRIEF_MORE` for a look of its own or
`BRIEF_DEFAULT`, "It shows Workbench's default look: send svg with a design call to draw your own."); with `guide` or `look`
the whole status follows instead. A picture that cannot be drawn leaves that status, which then begins "No picture: <why>"; a
status with `look: true` is written without white space. `POST …/picture` (which also takes the key `picture`) and `workbench
avatar picture` give the same pictures as `image/png` to a session without the tools, and the same words: the route sends the
caption, then a space and the cost line where there is one, percent-encoded (controls, `%` and everything beyond ASCII), in
`X-Workbench-Caption`. `preview::affordable` (test-only) asks the
estimate of the look at rest without drawing, for the tests that hold documented examples to what a design call stores. Panel
colours repeat `--bg-panel` and `--fg` of `web/src/theme/tokens.css`.

**Brief and guide** (`brief.rs`). `avatar::session_brief(&Brief {variant, via, in_container, shell, whole})` is one line for a
first prompt: `First` (started with the option, or moved or restarted without a look), `Moved` (continues on another account,
look kept), `Again` (a new conversation of a session whose avatar is on and drawn) or `Given` (a device gave a running session
an avatar). What `device::tell` pastes by itself into a running session that is still to be told is `brief::telling`: `Given`
when the avatar has no look of its own, `Again` when it has one, either as a whole prompt that ends "… then go on with what you
were doing." A brief's forms: the five tools; on the host `workbench avatar` by this program's absolute path
(`util::os::proc::runnable_exe`); in a dev container `curl`, the token written to standard input as a header (`-H @-`) and so
in no command line. It starts with `BRIEF_MARK` (`[Workbench avatar]`); as the whole prompt it ends with what to do now,
wrapped in `BRIEF_TAGS` (`<workbench-avatar>`…), which History summaries skip. The terminals slice puts it below a blank line
after the user's prompt in argv and one space behind it in a paste, except after a prompt that is a command of the CLI (after
leading white space it starts with `/` or `!`): that prompt goes in alone, with `"avatarBrief": "later"` beside `"avatar":
true` in the terminal's meta, and the session is told once it is idle. It cuts the brief from titles and History rows
(`own_prompt`, only where Workbench put the mark, followed by one of the briefs' openings), and writes Claude Code's
`permissions.allow` = `PREALLOWED` (the five `mcp__workbench__avatar_*` rules, nothing wider) into its `--settings` file when
the session starts with its avatar on, and no `permissions` key otherwise. The guide (`guide.md` with `guide_tools.md` or a
half of `guide_command.md`) is read once before drawing (`avatar_status {guide: true}`, `GET …/guide`, `workbench avatar
guide`); tests keep each form under 12 KiB and its example a design the validator takes without a warning that shows `use`, a
filter, `parents` and drives. It says in one sentence that an idle figure strolls and meets others, hopping along and waving,
or playing the look's own `walk` (`loop: true`) and `greet` where it defines them, that an animation of the look's own with a
built-in's name replaces Workbench's, and that a session designs in two or three calls, looking at the picture in between. A
session that takes an avatar itself is given no brief.

**Hook routes and the command.** Under `/api/hooks/avatar/{terminalId}/`: `GET guide` (text/markdown: the command guide, then
the status; 409 for a session that may not use an avatar), `GET status?look=1`, `POST design` (a design call's JSON, or the
artwork alone as `image/svg+xml` or a body that starts with `<`; text only, ending with how to see a picture), `POST picture`
(empty, `{}` or `{picture: true}` for the look at rest, `{pose}`, `{frames, count?}` or both: `image/png`, with the caption in
`X-Workbench-Caption`; it counts as a status call), `POST say` (JSON, or `text/plain` with `gesture`, `lang` and `wait` in the
query), `POST ask` (held for the wait,
up to 110 s), `POST act`. Each checks the token first (that terminal's agent token, else 401), then the gate, and only then
parses the body (at most 256 KiB, as on every avatar route). `workbench avatar guide | status [--look] | say <text…> [--gesture
g] [--lang l] [--wait] | ask <text…> [--choice c]… [--no-free-text] [--wait <seconds>] | ask --again <askId> | ask --cancel |
act <name> [--mode once|hold|loop] [--times n] | act --stop <name|all> | design <file|-> | picture [<file.png>] [--frames
<animation> [--count n]] [--pose <file|->]` makes one hook call per form with `WORKBENCH_URL` (loopback only),
`WORKBENCH_TERMINAL_ID` and `WORKBENCH_AGENT_TOKEN` from the session's environment; the token goes in a header and is never
printed, and artwork comes from a file or standard input; `picture` writes the PNG to the file it names, else to
`workbench-avatar-<terminal id>-rest.png`, `-frames.png` or `-pose.png` in the system's temporary directory, created anew each
time and never through a link, and prints where it is and what it shows: "Picture written to <file>: <the server's caption
without `Picture: `> Open it and look." (its own words where the header is missing; a control in the decoded header becomes a
space); a picture that was drawn but cannot be written ends with status 1. The dev-container form writes to
`"${TMPDIR:-/tmp}/avatar-$WORKBENCH_TERMINAL_ID.png"`, and a refusal lands in
that file as JSON. Exit 0: done; 1: refused or no answer, the reason on standard error; 2: nothing was sent.

**Limits** (`store.rs`, `look.rs`; `avatar_status` lists them): `MAX_SAY_CHARS` 400, `MAX_ASK_CHARS` 300, `MAX_CHOICES` 4,
`MAX_CHOICE_CHARS` 40, `MAX_NAME_CHARS` 32, `MAX_REPLY_CHARS` 4,000, `MAX_LINES` 30, `MAX_PENDING_LINES` 3; per terminal and
minute `SAY_PER_MINUTE` 6 (lines and new questions), `DESIGN_PER_MINUTE` 6, `ACT_PER_MINUTE` 30, `STATUS_PER_MINUTE` 30,
`ASK_CALLS_PER_MINUTE` 30; `LINE_STALE_SECS` 60, `LINE_HELD_MAX_SECS` 240, `DEFAULT_WAIT_SECS` 45, `MAX_WAIT_TOOL_SECS` 50,
`MAX_WAIT_HOOK_SECS` 110, `UNSEEN_SECS` 5, `HOLD_MAX_SECS` 120, `MAX_ACT_TIMES` 5, `ACT_GAP_MS` 250 (four `avatar.act` a
second; a newer gesture takes the place of one that waits), `LEASE_EXTRA_SECS` 15, `NUDGE_AFTER_SECS` 8, `NUDGES_PER_10_MIN` 3,
`BRIEF_RETRY_SECS` 30, `BRIEF_REFUSALS` 5, `MAX_AVATARS` 64 (records of terminals that are open or not exited, with the room
held for starts; none is evicted; it bounds new records and sessions back from History, not files read at a start),
`ROOM_HELD_SECS` 300 (the longest room is held for a start, or a restart from History, whose session never shows live),
`MAX_ASKED` 64; `MAX_DESIGN_BYTES` 256 KiB,
`MAX_SVG_BYTES` 32 KiB (also as stored), `MAX_LOOK_BYTES` 128 KiB, `MAX_ELEMENTS` 300, `MAX_DEPTH` 10, `MAX_TEXTS` 6,
`MAX_ANIMATIONS` 32, `MAX_TRACKS` 16, `MAX_KEYFRAMES` 16, `MAX_STATE_NAMES` 6, `MAX_MOUTH_DRIVES` 4, `MAX_FILTERS` 8,
`MAX_FILTER_PRIMITIVES` 8 (`feMergeNode` not counted), `MAX_DASHES` 8, `MAX_PARENTS` 64, `MAX_DRIVES` 16; pictures
(`preview.rs`): `STRIP_FRAMES_MIN` 2, `STRIP_FRAMES_MAX` 8, `STRIP_FRAMES_DEFAULT` 6, `FILTER_WORK` 60 passes over a panel,
`LAYER_WORK` 60 panel-sized layers, `LAYER_MOST` 30 panels for one layer, `LAYER_COORDINATES` 1e8 px, `REACH_MOST` 400 panel
widths, `MAX_DASHES_DRAWN` 100,000, `PEAK_TRIES` 3, `PEAK_MOMENTS` 16; the drawing process (`draw.rs`): `CHILD_MEMORY_BYTES`
1 GiB, `CHILD_CPU_SECS` 6,
`DRAW_WAIT` 8 s; turns (`tools.rs`): `PICTURES_AT_ONCE` 2, `PICTURE_WAIT` 20 s, `AFTER_A_COSTLY_ONE` 30 s, one drawing per
session at a time.

**Lifecycle.** `avatar::start` runs right after `terminals::start`: it subscribes, reads the stored avatars against the
terminals that exist (`reconcile`, again after a lagged receiver) and gives every agent terminal without a record what its
missed `terminal.created` would have given it (`created`), then follows `terminal.*` and sweeps. *Created*: a terminal's own
stored file is taken over whenever there is one; else `meta.avatar` (the option, or `workbench_start_session`'s `avatar`)
gives a record with the default look; `meta.movedFrom`
takes `on` and the design of that terminal's avatar whatever the option says, and `avatar::carried` picks the brief (`Moved`;
`First` without a look; none when off, and the record is `unbriefed`); `"avatarBrief": "later"` makes the record `unbriefed`
too; a session that takes an avatar itself gets its record at the gate, not `unbriefed`. A start with the option or a carried
avatar asked `avatar::room_at_start` first, which holds room under the new terminal's id until its record is made (at most
`ROOM_HELD_SECS`; `created` checks room again for a terminal that holds none); without room the session starts without
`meta.avatar`, `meta.movedFrom` and the brief, and the answer of `POST /api/agents` carries `meta.noAvatar`. *Restarted*: the record decides
(`avatar::active`): on, the tools are pre-allowed again and a new conversation is told (`Again`, or `First` without a look);
off, nothing. A session back from History (ended, its tab closed) needs room: with room it is held for it until the terminal
is live; without, `put_away` takes the record out of memory (its file stays, `unbriefed` true; `avatar.changed`) and `active`
says false. A reopened tab of an ended session without room is put away the same way; `take_over` brings a put-away avatar
back, at the session's own call, a device's on or its next restart, each with room. Whenever
a restart starts a NEW conversation, the terminals slice calls `avatar::conversation_started(state, terminal_id, told)`, and the
record, on or off, takes `unbriefed = !told`; a restarted Aider session that restores its chat history goes on with its
conversation and is not sent the brief again. *Telling*: `unbriefed` (stored) is set when a device gives an avatar to a session
that was not started with it, for a first prompt that is a command, for a new conversation while the avatar is off, and every
time an avatar is turned on (also for a session told before: its last call read that the avatar was off); it is cleared once the
brief went in (`device::briefed`). A session with `on && unbriefed` is told by `device::tell(state, tid, now)`: at once by `POST
…/on`, and by the lifecycle when the session becomes idle (`terminal.updated`, and `terminal.created` should it be idle
already), once per idle, at most every `BRIEF_RETRY_SECS`, until `BRIEF_REFUSALS` refusals (counted again from the next `on`),
only while avatars are enabled and the session runs with its tab open; `settings.changed` from off to on tells every idle
session that is due, once. One telling at a time per session (the `briefing` set);
the brief is pasted by itself through the ask path in a task of its own, and one the Enter guard left in the input box (`terminals::PASTED_NOT_SENT`) counts
as told. Turning an avatar off pastes nothing: the session's next call is refused with `TURNED_OFF`. *Tab closed*: the question
closes `session_ended`, unpresented lines become `unheard` and leave the transcript; *exited*: the same, the lines kept;
*removed*: the record and its files go (`avatar.changed {removed: true}`), and so does the file of a put-away avatar; *server
restart*: records return with revision 0 and
no lines or question; every file of a loaded agent terminal gets its record, files of gone terminals (unknown, and without
their `meta.json` on disk) are removed, each with an info line, and the file of a terminal that was not loaded is kept without
a record, with a warning. `avatar::shutdown`, right before `terminals::shutdown`, returns every
waiting call. *Nudge*: a session waiting in `avatar_ask` reads as working, so the sweep emits `avatar.nudge {terminalId, askId,
name, question}` once per question open 8 s that no device said or showed and no tab holds to say (none during a paste; 3 per
terminal in ten minutes); the platform's notifier makes it a desktop note and an Attention push under Workbench's own title
(`Workbench · <project> · <session title>`), the body `<name> asks: <question>` cut to 200 characters, keyed
`avatar:<terminalId>`, opening the session, with no Activity row.

**Web** (`web/src/features/avatar/`). `Provider.tsx`, loaded with the app, holds the one query `['avatar']`, which events only
change (`sync.ts` applies the pure reducer of `lib/cache.ts`: `avatar.say`, `avatar.line`, `avatar.ask` and `avatar.act` patch
a record; `avatar.changed`, `settings.changed`, `hello` (the socket's greeting, once this tab is subscribed) and `resync` fetch
again, `on` applied at once; `terminal.removed` drops the record and what the browser remembers of it), and weighs a fetched
answer part by part against newer events (`mergeFetched`). It decides who is on stage (`lib/stage.ts`), reports `hidden` for
the lines a visible tab with hidden avatars would present, answers the bridge, and mounts `Overlay.tsx`, a lazy chunk in an
error boundary of its own: nothing loaded with the app imports a look, the engine or speech (`loaded.test.ts`). The overlay
owns the window's one engine (`lib/engine.ts`: at most 30 frames a second, visible time only; a figure whose frames average
over 4 ms across 30 frames is frozen at rest; when the page's frames come late, a frame `LATE_MS` (100 ms) or more after the
one before, and `LATE_FRAMES` (8) or more of them add up to `LATE_SPAN_MS` (8 s, each counting at most `LATE_MOST_MS`, 1 s)
with no `ON_TIME_MS` (1 s) of frames on time between them, the costliest figure that moved meanwhile and has a filter, a mask
or a clip is frozen the same way, one at a time, never one without (`heavyOf`: a filtered element 4 and 1 per step, a mask 2,
a clip 1); the count starts again after each freeze and when the loop halts), speaker (`lib/speech.ts`: one line at a time, by
the browser's synthesis or the
silent engine, which keeps the caption up as long as the line would take, with the same lip sync) and arbiter
(`lib/arbiter.ts`: which tab says a line). The engine applies a look's animations, then its drives, then its mouth and gaze (a
vector on screen, mapped through the
inverse linear part of the pupils' rest matrix, `Full.gazeUndo`), and carries a part that has a `parents` entry along with a
matrix written in front of its own transform, exactly as if it were
drawn inside its parent: `C = P⁻¹·D(Q)·Rp`, with `P` the live and `Rp` the rest world of the child's own DOM parent and `D(Q)`
how far the parent is from its rest (the pictures do the same). Sizes (`strokeWidth`, `r`, `rx`, `ry`, `width`, `height`) never
go below 0 under an overshooting ease; a frozen figure shows what the drives set at rest; a gesture that waited its turn is
dropped when the design changes; a gesture blends in over `GESTURE_BLEND_MS` (150 ms), or over a third of one pass when
that is shorter (`blendOf`: a blink of 0.18 s over 60 ms), so a short one reaches its keyframes, and out over 150 ms when it
has played or is stopped; `FigureHandle.playing()` names the gestures that play now; the browser's validator also wants a
looping paint track to close. The inputs of drives:
`lookX` and `lookY` from the gaze's reader, `mouth` from the mouth's, `pace`, `turn` and `held` from the walk (`walkFeel` of
`lib/roam.ts`), eased towards their targets, the last three at most `INPUT_RATE` (4) units a second, `pace` smoothed over about
250 ms; outside the walk they are 0, and with reduced motion every input but `mouth` stays at rest. **Flashing is limited**, each
channel on its own, where everything passes: between sampling and writing, a limiter (`REVERSAL_MS` 150) lets a colour or an
opacity on any part, and every other channel on a large part, turn back only 150 ms after its last turn; until then the channel holds its
value, then takes the current one. A colour (fill, stroke) also turns when its brightness turns back, whatever its
channels do: when its relative luminance (sRGB channels in linear light, Rec. 709 weights) has come back more than 0.045
(`LUMA_BACK`, under half a flash's tenth) from the furthest it went since its last turn, so the small dips of a smooth change
of hue do not count. Such a turn counts from when the brightness was furthest (or 150 ms after the turn before, if later), on
the channels' clock; the brightness starts with no direction and loses it at a turn of the channels alone and on a change to
or from no value. So no channel shows more than three complete flashes a second, also under reduced motion,
whatever states, gestures, drives, the mouth and `delay`s combine to. A part is large (`isLarge`) when its painted box times
the square of the largest scale the look can give it covers an eighth of the viewBox, when a size value on it reaches far (`r`,
`rx`, `ry`, `strokeWidth` at least 0.2 of the viewBox width; `width`, `height` at least 0.35), or when it has no box; the
motion of small parts (eyes, a mouth, small limbs) is not limited. The validators' paint rules stay as the first line. Not
covered, as each channel is limited on its own: two opacities in antiphase on one part or down the tree, and a colour and an
opacity or fill-opacity of one part or down the tree that change together (what they show together can flash faster).

**On stage.** Avatars that are on, of open agent sessions of the project on screen; an exited one sleeps for a minute, then
leaves. Another project's avatar is a guest, only while it asks: its bubble names the project, the question is presented, then
it stands with the attention glow. 56 px at rest (phone 48); the active one (presenting, asking, hovered for 150 ms, focused,
opened, or with a draft in the reply box on screen or its microphone listening: a draft kept while the box is not on screen
holds nothing) is the large one, 132 px (phone 96), and shrinks 6 s after; a walking one is large only while its bubble is
open (`large`: a figure under the pointer would otherwise grow away from the press). A stage is the app's clipped box on
z-index 700, below the palette, dialogs, toasts and menus, with no backdrop or border: only the artwork is seen. The state is a
`drop-shadow` glow around the figure's outline (`.wb-av-ring`, in the tab's colours): error and unread glow, attention,
speaking and listening glow with a wider halo besides (that is what tells them apart where nothing moves), listening
pulses, working and starting have a faint glow that swells and fades (with reduced motion the faint one stays), exited
pales (grayscale, opacity), and a 1 px edge of the theme's text colour at rest keeps the figure readable on both themes. A
face (the compact forms) is the look cropped to its head (never tighter than a tenth of the viewBox's smaller side), as large
as its place (28 px, phone 40) and fading out at its
lower edge; it is still, drawn without an engine in the rest pose with what the look's drives set at rest written once
(`writeStill`), so a side view that a `turn` drive hides at rest is hidden there too. A part whose box at rest neither meets
the head part's box nor lies wholly inside the face's square is left out (the head, what it is drawn inside and what is
inside it always stay), so nothing shows as a cut sliver at the edge; the pictures' face leaves out the same parts. The label (the
session's title, which gives way first, then the agent's name in quotation marks; the figure's accessible name is the same
with its state) and "Voice off" stand only under the large figure ("Designing its look…" under any), and the label under
a walking figure that is hovered or holds the focus; the unseen dot sits at the upper right of the figure's outline; the
"+n" chip is the one stage with a box, as large as a resting figure and drawn above walking figures. **Wide** (desktop shell, workspace
window open and at least 480 x 320 px): the figures walk (below) while `roam` is on and motion is not reduced, up to 8
(`MAX_ROAMERS`), the others behind "+n" at the column's place; otherwise a column of at most 4, one under another, then "+n",
dragged as a group within the workspace window, never over the agents column, its place kept as fractions of the viewport (the
menu offers four corners and Reset position, only then). **Compact** (that window collapsed or smaller): a 28 px face at the
right end of the agents window's top bar (the `columnbar` slot) and the bubble a panel under it, at most 480 px wide
(`PANEL_MAX_PX`, its right edge under the face's). **Phone**: a 40 px face in the header and the panel under it at full width.
Faces have no frame and do not walk. The compact panel neither opens by itself nor stays open while the session on screen has
a pending permission request.

**Walking** (`lib/roam.ts`: pure, no DOM, clock or randomness of its own; the overlay steps it every animation frame while the
tab is visible, writes each figure's transform on its slot and its hop and lean on its button). The area is the dock
(`.wb-dock-area`, not the tool windows, their stripes or the agents column; else the workspace window), the whole resting
figure inside it (`feetBounds`). A figure appears at its place in the column (after the "+n" chip when there is one). That
place is its `home`, and it follows the column wherever the column is now: when the dock shrinks or grows (a tool window opens
or closes) the homes move with it. A figure the user dropped (`dropped`) has its home where it was dropped, brought inside the
area while the area is smaller and back when it grows again (nothing of either is stored). It rests, strolls (34 px/s; rests
of 3.5 to 12 s) or visits: the first visit after 6 to 18 s, then 25 to 70 s apart, taken 45% of the times it could. A stroll
leads to a quiet place (`quiet`: under the figure's middle and four points of its box nothing matches `IN_USE`: buttons, links,
inputs, labels, tabs, menu items, options, tree items, editable text, `.xterm`, `.monaco-editor`), up to 260 px away first,
then anywhere in the area, never onto an obstacle, within 58 px of one that stands (`standing`: wanted, dragged, asleep or in a
meeting) or to a place another one is walking to. Where no place is quiet it goes home (within `HOME_PX`, 90 px, it is home
and stays, resting as long as anywhere), so with an editor or a terminal filling the dock the figures stand in their column, or
where they were dropped, instead of pacing; away from home, a figure that came to rest on something in use moves on after 0.8
to 2.2 s. Two closer than 58 px step apart, one on its way goes round the other, sideways towards where it is going, and a
walker slides along a bubble's edge instead of pressing against it. Its hop, its lean and the look's `walk` loop follow what it
really moved, so one that is held back stands instead of walking on the spot; a walk or visit is given up after `HELD_BACK_MS`
(1.1 s) without movement, or after `STUCK_MS` (4 s) without coming nearer while it still moves. A host is visited only where
it stands in nobody's way, at its home or on a quiet place: with nothing quiet the figures visit only among those at home. A
host that is free and not working stops and looks at its guest from 150 px; the guest stands 62 px beside it, on the side it
comes from or else the other, and calls the visit off (another in 8 to 20 s) when neither has room; they stand together 3.5 to
6.5 s; the guest's `greet` cue plays the look's own `greet`, else the built-in wave, the host answers the same way 450 ms
later, the guest nods past the middle, and they part. Those within 420 px of the avatar presenting a line look at it; up to 3
near one whose session goes from working to done or to idle cheer. A walker stays where it is (`stays`) while it is the active
one or shows the app's line for a blocked session, is a guest or focused, has a question open or a held gesture, or is
speaking, listening, in attention or error. A figure a gesture is played on stands the same way (`Walker.gesture`, without a
post) until no gesture but its own walk loop plays on it (`FigureHandle.playing()`), then rests and may stroll on: that is
`avatar_act`, a line's gesture, the wave of a first design, the nod for a delivered reply and a cheer, not the greeting,
answer and nod of a meeting. Its pace falls to 0 and its turn eases back to facing the user, so a side view gives way to the
front view and its roles. The one whose bubble is open and one with the app's line move to their `post`
(`postFor`: where the bubble, 312 px with its gap, has room in the dock beside the large figure, stepping sideways to the
nearest such place; the bubble opens on the side with room, towards the middle when both have), in an area `UNDER_PX` (44 px)
short of the dock's bottom so that the name and "Voice off" under the large figure stay inside. A post claims the rectangle its
large figure and its bubble take, on the side the bubble opens, not a distance from other figures: a new one takes the nearest
height where that rectangle stays `POST_GAP_PX` (12 px) clear of the others', else the other side, and only when nothing fits
does it stand where it is, so two lines that face each other never overlap. Posts are computed again when the area changes,
and the bubble's place is measured again once a figure has finished growing. A working one strolls at most 70 px at a time (or
goes home when it is in the way with nothing quiet near), rests 9 to 26 s and neither visits nor is visited: a visit or a
meeting under way ends when either session starts to work. An exited one sleeps. A pointer within 64 px that moved within
`POINTER_FRESH_MS` (2.5 s), or one that rests on the figure, holds it only where the figure stands on nothing in use: over a
control, an editor or a terminal it walks on, so it never blocks what the pointer came for; a parked pointer, or one the page
moved under, holds nobody. A dragged figure is `held`, rests 15 s where it was dropped, and that place becomes its `home`
while it stays on stage and walking stays on. Open bubbles, the app's line, the active figure and the "+n" chip are obstacles
(each but the chip belongs to its avatar, which is not in its own way), measured every 120 ms; free walkers, those that only
stand (no post, not dragged) and sleeping ones step out of them. The hop is 5 px per 22 px of way and the lean 5°; a look's own
`walk` with `loop: true` plays (mode loop) while the figure walks, in place of the hop, unless the session holds a gesture
(another gesture ends it
as the figure stops for that one), and no cue is played over a held gesture; the look's own `walk` runs on through stands
shorter than 340 ms. A look with a drive on
`pace` gets no hop either, and one with a drive on `turn` no
lean: its own parts show the walk and the turn. After a step that came `LONG_PAUSE_MS` (2 s) or more after the last one (a hidden tab)
the figures do not all set off at the same moment. Walking off (the switch, reduced motion, the compact layout) clears the
walk, so the next one begins in the column again.

**The bubble** (`Bubble.tsx`, its timeline in `lib/bubble.ts`) is a Workbench component: the provider icon, session title and
project come first, the agent's name follows in quotation marks; captions, names, choices and replies are text nodes. The
app's phrases name an avatar the same way (`calledAs`: `<title> “<name>”`, in menus, the confirm dialog, the face, the Reply
control and, through `words.ts`'s `called`, the palette); the bubble's own phrases quote the name alone (`calledHere`: "Reply
to “<name>”…", "Click to hear “<name>”"). Only the active avatar's is open.
It opens by itself for a line presented here and for an open question, and closes 4 s after its last
reason (a silent line stays 2 s and 1 s per 15 characters first); what the user closed stays closed for that line or question,
remembered per avatar; opened by the user it shows the last 6 lines. The user opening one (`openByUser`: the figure,
its Reply control, the face, a menu, the palette) sets `Scene.focus`: the overlay moves focus into its reply box once
(`focusTaken`), and back where it was when the box goes within `RETURN_FOCUS_MS` (1 s) of the user closing the bubble or of
their reply going (`endedByUser`); a box that goes by itself (a permission request, the avatar turned off, a withdrawn
question) leaves focus nowhere, so that the rest of a reply reaches no other session's terminal; a bubble that opens by itself
never takes focus. Esc in the overlay
closes any open bubble; from a terminal or with nothing focused it closes only a bubble the user opened (`escapeCloses`, a
capture-phase window listener that stops the key, so the terminal never sees it), and an open menu or modal keeps its Esc.
Stray clicks: for 500 ms (`THROUGH_MS`) after it opened or
changed by itself clicks pass through; then, while the pointer has stayed inside, it takes the pointer but its controls look
inactive and do not act, until the pointer leaves it once or, from 1,000 ms (`HOLD_MS`) after the change, moves 16 px
(`HOLD_MOVE_PX`); choices take no click for 600 ms (`CHOICE_GUARD_MS`) after a question appeared or changed. There is no guard
while the focus is in the reply box, and none for a line the user asked to hear; only a mouse rests (a touch or a pen counts
while it is down, and a hovering pen not at all). "Sent." and "Sent. It reads this at its next step." go with the next line or
after 4 s (`NOTE_MS`); an error stays until the next line, a changed draft or another send, and so does "It is in the
session's input box: answer its dialog, then press Enter there." for a reply delivered `inBox`, for which the figure does not
nod. The avatar shows no Allow or Deny: a
session that needs the user gets "Waiting for your decision in the session" with **Open** (a press on the figure still opens its
transcript, the reply disabled), and while it shows a dialog or is starting and nothing waits, the reply box and choices are
disabled with the reason. The choices are the session's words; above them and the reply box Workbench writes where the
answer goes (`answerGoesTo`: "Your answer goes to <session title> as a message."). A typed or dictated answer equal to a choice
(case and punctuation aside) is
sent as that choice; a question that changed under a draft says "The question changed." and needs another Enter. Dictation is the agents feature's
`useDictation`, in the language of the question line, else of the avatar's voice; a dictated reply belongs to the question on
screen when the microphone was pressed, and the dictation ends when its reply box goes or is disabled, or a choice is clicked.
An Enter held on a button of the bubble clicks it once. The figure's menu: Stop speaking (the bubble's Stop has its icon), Voice
in this browser, Hide all avatars, Use the default look, Turn off for this session, Move to and Reset position (wide, while
the figures stand in their column), Walk around (wide; disabled while motion is reduced), Reduce motion, Avatar settings (not
on the phone).

**Voice.** Until the user chooses in this browser (`voice: null`) the active figure carries "Voice off" and each bubble
offers **Hear it** and **Captions only**. Hear it with on-device voices for the line's language turns voice on and says that line
(`Arbiter.replay`; the click is the gesture browsers require); with only online voices it shows "What an avatar says is sent to
the browser maker’s speech service to be spoken." with **Allow online voices** and **Captions only**; with none, "This browser
has no voices: avatars show captions." With voice on, a line nothing here may say shows the same forms (`voiceForm` in
`lib/bubble.ts`): `online` when the browser has only online voices for its language and they are not allowed, `none` when it has
none, and that only once the browser has listed its voices; the status-bar widget's tooltip still says "voice on". Speech waits
for the page's first user gesture (`Click to hear “<name>”`, which stays under the line it stood under until that line is
heard, `offersToHear`, and says it), never starts while a dictation is live (`dictationLive()`) and stops
when one starts; turning voice off stops the line being said, and so does withdrawing Allow online voices while an online voice
says it. One tab speaks: every tab shows the caption, only the lease holder says the line, and a tab claims only when it could
speak, after 900 ms when hidden or a two-hundredth of its idle time (at most 600 ms) when visible, so the tab in use wins. The
tab that says a line renews its lease while it speaks, as each chunk starts and on a timer (`RENEW_EVERY_MS` 10 s, or half the
lease when that is sooner; not within `RENEW_FRESH_MS` 2 s of the last renewal; 2 s after one that failed), so another tab does
not say it again. A line is spoken as written, the same text as its caption. A line that waited 20 s for
its turn is presented silently; on `pagehide` a tab gives its leases back (`fetch` with
`keepalive`). Preferences (`store.ts`, `wb.avatar.v1`, shared by a browser's windows through `storage` events, except `pos`):
`show` (true; false: nothing is shown or said here), `voice`, `online` (false), `volume` (0 to 1), `speed` (0.7 to 1.5, times
the avatar's own rate), `reduceMotion` (figures keep still but for the mouth, and stand in their column; the system setting
does the same), `roam` (true: the figures walk in the wide form; never with reduced motion), `pos` (the column's place, per
window), `voices` (each session's browser voice, used only while it speaks the wanted language exactly or the browser has no
voice that does) and `seen` (its newest line seen), the last two for at most 256 sessions and
pruned with them.

**Settings, widget, commands, composer.** Settings › Avatar (the platform's `sections/Avatar.tsx`): "Sessions may show an
avatar" (Off, When I give them one, Whenever they want: `[avatar]`, saved to config.toml; the default writes no key, When I
give them one `sessions = "asked"`, Off `enabled = false`), then "On this device" (Show avatars, Voice, Allow online voices,
a voice list with Test voice, Speed, Volume, Walk around, Reduce motion), applied at once and never sent to the
server; the phone's More tab has Show avatars, Voice and, where voice needs it, Allow online voices. The status-bar widget: a
face with the number shown, a crossed speaker while voice is off or not chosen, "hidden" while hidden; its menu has Stop
speaking, Voice in this browser, Show avatars, for each open agent session of the project `<title>: give an avatar` (`(asked)`
for one in `asked`) or `<title>: turn avatar off` (12 at most), and Avatar settings. Palette commands, each listed only while it
has something to act on: Avatar: Show or Hide Avatars, Avatar: Voice On or Off, Avatar: Stop Speaking, `Avatar: Reply to
<title> “<name>”…`, Avatar: Give This Session an Avatar, Avatar: Turn Off for This
Session, Avatar Settings (always listed); no shortcut. Giving and turning on are `POST …/on`, which tells a running session that
is still to be told (`device::tell`); when that paste is refused it answers `briefed: false`, and a toast says the session
"could not be told now. Workbench tells it when it is next idle." with "Tell it again", which posts `on` once more (the lifecycle
also tells it when it is next idle). Every composer's session options end with an **Avatar** check box, after Ultracode, while
`supports.avatar` holds, tooltip "Avatar: this session gets a live avatar"; ticked, a line under the options says what it does
and costs and, for a CLI without Workbench tools where it will run, that it uses `workbench avatar` (`curl` in a dev container)
and may ask before running it. The choice is one remembered value (`lastAvatar`), sent as `avatar: true`. The **Avatar** badge
of a session's card and header follows `useAvatarOn`, else `meta.avatar`; a session whose avatar is on screen here gets no
"finished" toast.

**Trust rules.**
1. **Artwork is untrusted markup.** Only the parsed tree is stored and sent; the browser checks it again and builds elements from literal tables, and looks up data only through a `Map`, a `Set` or a `switch` of literals. A reference (`use`, `mask`, `filter`, `clip-path`, a filter's `in`) names an element of the same look. The server's pictures are drawn from the stored tree read again as untrusted data, written from the renderer's own tables, with nothing external resolved, in a process of their own whose memory and time are limited: the server itself never renders.
2. **Text is one line of plain text** with the session's secrets masked, shown as text nodes, never Markdown; a reply is masked where it is stored and broadcast, and the session gets the user's own words.
3. **An avatar belongs to one session.** No tool takes a terminal id; a hook route takes only the agent token of the terminal in its path.
4. **Who has an avatar is the user's choice**: with `[avatar] sessions = "any"` (the default) a session takes one with its first call or starts with one (the option, `workbench_start_session`'s `avatar`); with `"asked"` only the option or a device's "give" gives one, and avatars sessions have already stay until the user turns each off. Turned off on one device, it is off on all, the session's calls are refused, and no session turns it on again.
5. **Only devices answer for the user.** Reply, dismiss, on, off, reset, claim and heard refuse the master token and in-process calls (403) and agent tokens (401); nothing under the hook routes puts text into a session.
6. **The avatar never touches permission requests**: no Allow or Deny of its own, nothing sent to `/api/agents/{id}/permission`, `say` and `ask` refused while the session needs the user, no paste into a dialog and no Enter into one that opened during the paste.
7. **Sound is the user's choice per browser**: captions always, voice after a click in that browser, online voices after the user allowed them, nothing said in a page while a microphone is open in it or while the avatars are hidden.
8. **A dictated reply is text until the user sends it**, and dictation starts only from a tap on the microphone button.
9. **What is pasted into a session holds no agent-written text but a clicked choice**: a fixed frame, the question's id and the user's own words.
10. **Everything is bounded**: every size, count, rate and wait is a named constant, a request is checked whole before anything changes, refused attempts count, and a refusal states the limit.
11. **The stage is the app's**: a clipped box of a fixed size, itself not seen, below the app's palette, dialogs, toasts and menus, never over the agents column in the wide form (walking figures keep to the dock); the session's identity comes first, the agent's name after it.
12. **Flash and cost are bounded**: a stage is at most 132 px; the validators keep paint and opacity keyframes 0.17 s apart, never stepping, springing, bouncing or following a bezier that leaves 0 to 1, and paint and opacity drives on the slow inputs only (a full swing in at least 0.25 s), in at most 2 values along `pace` or `held` and 3 along `turn`; the engine's limiter holds each fill and stroke (its channels and its brightness), each opacity and every channel of a large part to three flashes a second, whatever combines in it (not two of them that change together); the engine draws at most 30 frames a second and freezes a figure whose script costs too much, and, while the page's frames keep coming late, the costliest moving one with a filter, mask or clip; a look that cannot be drawn at rest, or that costs more than a picture may at the costliest moment its motion moves it to, is refused at design time; every picture is drawn in a process with limited memory and time that is killed after 8 s.

**Verified.** Unit and integration tests: Rust tests in the slice (the validator with hostile and oversized input and the
golden examples; the picture renderer: the SVG it writes from its tables, the pose math against numbers worked out by hand, the
eases, sheets and strips of the example looks, its refusals and cost checks; the drawing process: a look drawn by a process of
its own, the limits holding whatever the renderer does, a drawing nobody waits for killed, a collection of looks that broke the
renderer before breaking nothing now; a design refused when it cannot be drawn, and where an animation, a drive, the mouth or
all of them together make it cost too much; pictures refused for an avatar turned off;
`text::plain`; the built-in motion number for number against the fixtures of `examples/` and `examples/parity/` (mirrored,
turned and skewed arms, a gaze of 0); the state functions with the clock passed in: gate, rates, leases, outcomes, waits,
hand-offs, an answer racing a call that leaves, restart (files beyond `MAX_AVATARS`, an unreadable switch, a terminal that
was not loaded, a stored file a later record takes over), the cap over open and running sessions only, a start that holds its
room, a session back from History without room, sweep, nudge, the telling of a session that was not told, nobody told while
avatars are off, a reply left in the input box; every route through the real router with
each kind of caller; the command against a real listener; briefs and guide), tests in terminals (end to end through its fake
CLIs: the brief in argv and pasted, a first prompt that is a command, the pre-allowed tools, moved and restarted sessions, a
start without room, a restored session told as soon as it is up, the withheld Enter and the echo of texts sent before, titles
and History without the brief), platform (a tool's pictures as image
blocks after its text, none in the Activity record) and config; web unit tests (the lib, the engine's flash limiter with
brightness, the blend of a short gesture, the gaze through mirrored
and turned pupils, the walk of a figure a gesture is played on, the late-frame hold, the built-in motion against the same
fixtures, cache, stage, layout, the bubble's timeline (focus, Esc, Click to hear), widget,
commands, preferences, voices, render tests of figure, face and bubble, what
loads with the app). A real browser: headless Chrome against a scratch instance running the real binary, with the tests'
stand-in CLIs as sessions and a stand-in speech synthesizer in the page (Chrome's own engine only where named): the brief and
the five allowed tools; every `workbench avatar` form as a real process; an agent token refused on `/api/avatar/**`, the master
token on the device POSTs and the hook routes; caption, first voice choice by a real click, the preferred voice, `spoken` with
its name, the mouth, Stop; a question answered by a click while the call waited, a timed-out one answered by typing and
arriving framed; stand-in dictation; a permission dialog silencing the avatar; two avatars; both themes, the compact and phone
forms; two tabs (only the visible one spoke; when it closed mid-line, the other said the next line); hide, show, reduced
motion; 72 requests, none off the origin, no CSP violation or console error; Chrome's own speech engine (online voices only: a
caption until they were allowed, then a line said and acknowledged `spoken`); the composer, the palette, giving an avatar
later, a guest; a server restart (records and looks back, no transcript, restarted sessions told with `Again`). The walk and
`workbench_start_session` with `avatar`: unit tests of `lib/roam.ts`, an end-to-end test of that start, and in a real browser
three and eight figures walking, a meeting, a line said where the figure stands (its bubble inside the dock), a drag, a click
and walking switched off (the column), with no page error and none of 53 observed rests on a control. Also:
Reply to and Esc with another session's terminal focused, Click to hear after a reload, a voice that follows a changed
language, the label and the line over a question's choices, wide and on a phone; two costly looks refused at design, a costly
stored look held still while the other figures kept 60 frames a second, and four ordinary looks walking for two minutes
without a hold.

**Not verified.** Sound leaving a loudspeaker (the browser's own speech engine was driven once in headless Chrome and reported
the line spoken; nobody heard it); real dictation with a microphone (a stand-in recognizer was used); a real Claude Code
reading the `permissions.allow` entries of its settings file and using the tools (the tests' stand-in for Claude Code was
used); real Codex, Kimi Code, Gemini CLI and Aider sessions; a dev container session; a real model looking at the pictures (the
tests check the PNG and the image blocks, not what a model makes of them); Windows at run time (the server is type-checked for
Windows only); the bubble's note for a reply a
dialog left in the input box in a real browser; the start-without-room toast in a real browser; the cost limits in a browser
that draws with the graphics card, and in Firefox (they were measured in headless Chrome drawing in software); Safari and iOS
(speech needs a tap there, by design, but it was not tried).

**Deferred on purpose.** Voices made by a command on the server; hands-free listening (a microphone that stays open); a pop-out
window for the avatar; spoken attention announcements; a session changing where or whether avatars are shown.

## Browser (browser)

Web pages as tabs of Workbench, for the user and for agents (0.26.0): a Chrome on the server's machine draws each page and Workbench streams it into a panel (desktop) or the **Web** tab (phone). Every site works, also those that refuse to be framed (GitHub, GitLab, Google, MDN, Stack Overflow send `X-Frame-Options` or `frame-ancestors`, so the `app` panel's iframe stays empty for them), and the server's loopback dev servers work from every device. Agents open, read and use the same pages while the user watches and can take over. Slice `browser`: `server/src/browser/`, `web/src/features/browser/`.

**The browser** (`mod.rs`, `chrome.rs`, `cdp.rs`). One headless Chrome (or Chromium, Brave, Edge: `chrome::installed`, the first found; `[browser] program` overrides) is started on the first page and stops `IDLE_BROWSER` (5 min) after the last one closed. It is driven over `--remote-debugging-pipe` (fds 3 and 4, NUL-separated JSON; `chrome::spawn` makes the pipes `O_CLOEXEC` and moves them to 3 and 4 in `pre_exec`) with flattened target sessions (`Cdp`: calls by id, events routed by session). `--user-data-dir` is `data_dir/browser/profile` (`signins = "own"`) or the Chrome copy. A browser that exits announces every page closed (`exited`); a change of `[browser]` that changes the plan stops it (`stopped`), and the panels open their pages again. `GET /api/browser` (Settings › Browser): installed browsers, the profiles of the Chrome whose profile would be copied (names and whether signed in, from `Local State`), the config, and the running browser (version, sign-ins, pages, `note`).

**Sign-ins.** `own` (the default): the browser's own profile keeps what the user signs in to there. `chrome`: at each start the sign-in files of a profile of the user's Chrome (`chrome_profile`, default the one Chrome used last) are copied (`chrome::copy_profile`), because Chrome 136+ refuses a debugger on its own default folder. Chrome decrypts the copied cookies with the same OS key store as the user's Chrome (on Linux the libsecret key; `password_store` names `--password-store` where it must), and the launch compares the cookies Chrome loaded with the size of the copied database: when none loaded from a large one, `note` says so. Sign-ins made in a copy are not kept. Until `signins` is chosen, pages show a banner offering Chrome's sign-ins or keeping its own (`SigninsBanner`, saved to config.toml).

**Pages** (`tab.rs`). Up to `MAX_TABS` (20). Each is a target with a session: `Page`, `Fetch` (the patterns that keep Workbench out, see "Security model"), focus emulation (a headless page keeps focus without a window), the view (`Emulation.setDeviceMetricsOverride`: the panel's size in CSS px, its device pixel ratio up to 2 and `mobile` for the phone, so a phone gets the mobile layout). Pages a page opens (`target=_blank`, `window.open`) become tabs of their own (`OpenedBy::Page`) in the opener's project, and are shown like an agent's (`ui.open`). A page nobody viewed or used for `IDLE_PAGE` (30 min) is closed (`idle`). `TabInfo`: id, projectId, url, title, loading, back/forward, who opened it, the last agent use (`{terminalId, title, action, at}`), an open JavaScript dialog, crashed, the last load error, viewers. Titles are asked for after loads and actions and every second while viewed (Chrome announces URLs, not `document.title` changes).

**The page socket** (`GET /api/browser/tabs/{id}/ws`, devices only, selects on `auth.watch(caller).ended()`). The screencast (`Page.startScreencast`, JPEG, quality 75 or 60 on a phone, at most ~30 a second, acked on arrival) runs while at least one socket views the page. Server → client: `{t:"state", tab}` on every change, `{t:"frame", width, height}` before a picture of another size, each picture as a binary message, `{t:"clipboard", text}` (the answer to `copy`), `{t:"error", message}`, `{t:"closed"}`. Client → server: `{t:"view", width, height, dpr, mobile}`, `{t:"mouse", type, x, y, button?, buttons?, clickCount?, modifiers?, deltaX?, deltaY?}`, `{t:"key", type, key, code, keyCode?, text?, modifiers?, location?, autoRepeat?}`, `{t:"text", text}` (inserted as typed text: phones, input methods, pastes), `{t:"nav", action\|url}`, `{t:"copy"}` (the page's selection, or the focused field's), `{t:"dialog", accept, text?}`. Input is queued per page and sanitized (event types, buttons, modifiers, lengths); consecutive mouse moves are merged. An input call that opens a JavaScript dialog counts as done once the dialog is open (Chrome only answers it when the dialog is closed).

**Agents** (`tools.rs`). `browser_open` opens a page in the session's project and shows it (`ui.open` of `browser:<id>`, unless `background`), waits for the load and answers the id; `workbench_open_url` opens a site that refuses frames there too (one GET for its headers, without credentials, 4 s; loopback dev servers stay in the `app` panel). `browser_read` gives the page as text with its controls numbered (`[e12 button "Sign in"]`, `[e13 link "Docs" → /docs]`, `[e14 textbox "Search" = "rust"]`, passwords masked), in parts (`offset`, `maxChars`), or plain text: `page.js` runs in an isolated world (`Page.createIsolatedWorld`, so the page's scripts neither see nor change it), walks the DOM with shadow roots and slots, skips what is hidden, and keeps the numbered elements until the page navigates (then a number answers "read it again", `STALE`). `browser_act` clicks, double- and right-clicks, hovers (a number, scrolled into view, or x/y from a screenshot), types (replacing the field's value unless `replace: false`; `submit` presses Enter), presses keys (`Control+A`; `keys.rs`), selects options, scrolls, answers dialogs and waits for text or the load; it refuses while a dialog is open, and answers what happened and where the page is now. `browser_screenshot` is a PNG at one pixel per CSS pixel (the view, or the page up to 8000 px). Every call is shown on the panel's toolbar ("Claude · clicked e12") for a minute, and on the phone's page list.

**Filling from Chrome** (`autofill.rs`, `page.js`; 0.27.0). With `autofill = true` the key button fills a page with what the user's Chrome saved in the profile `chrome_profile`: Workbench reads `Login Data` and `Login Data For Account` (`logins`: realm, username, the encrypted password; never-save rows, Android and non-HTML logins left out; most used first) and `Web Data` (`addresses` with `address_type_tokens`, or `local_addresses*`; names, street lines and the country derived as Chrome does, `complete`) with SQLite opened read-only and `immutable=1`, since Chrome holds them open; a torn read is tried again once. A password (`v10`/`v11`: AES-128-CBC, IV of 16 spaces, key = PBKDF2-SHA1(secret, "saltysalt", 1, 16)) is decrypted only for a fill; `v11`'s secret comes from Secret Service (schema `chrome_libsecret_os_crypt_password_v2`, `application` = chrome, chromium, brave or microsoft-edge), `v10`'s is Chrome's fixed one. `password_store = "basic"` and KWallet are refused with a reason. Logins match a page by `matches` (host without `www.`, port, scheme; http logins on https too). `page.js` fills: `fillLogin` finds the password field (the focused form's first) and the username field before it (`autocomplete`, type, name hints), `fillAddress` the focused field's form or the page's empty fields by `autocomplete`, then names, ids, labels and placeholders (`GUESSES`; card, coupon and search fields never), countries by code or name, `<select>`s by value or text; values go through the native setter with `input` and `change`, so frameworks see them. The answer names the fields, never a value. The key menu (`GET …/fill`): this site's logins, the addresses, *Other saved logins…* (a search, `GET /api/browser/logins`), *Fill-in settings…*; while filling is off, a dialog offers to turn it on. Agents: `browser_fill` with `agent_autofill` `ask` puts `FillAsk` (agent, kind, site, choices: usernames or address labels) on the tab's state, notes it on the toolbar and `ui.open`s the page (`asks` in its params; on a phone, a toast); `AskCard` over the page answers with `POST …/fill {ask, login|address|deny}`, and a oneshot gives the agent the result (`ASK_WAIT` 2 min). `always` fills the only matching login, or the one named by `username`; `never` refuses. Settings › Browser › Fill in from Chrome: on or off, the agents' mode, and what was found (`GET /api/browser/autofill`: counts, and whether a password could be decrypted).

**UI** (`web/src/features/browser/`). `PageView` draws a page on a canvas (the socket only while its tab is visible and the window shown; `createImageBitmap`, the newest picture wins) and takes the mouse, wheel, keys and pastes through a hidden text field that has the focus while the page does: printable keys go as key events with their text, a phone's keyboard and input methods as `text`, Ctrl/⌘+C copies the page's selection to the clipboard, Ctrl/⌘+V pastes, Ctrl+L goes to the address bar, F5 reloads, Alt+←/→ go back and forward, ⌘ is sent as Ctrl to a browser on Linux. Fingers: a tap clicks, a drag scrolls (wheel events) and flings. JavaScript dialogs are answered in a card over the page; a crashed page offers Reload. `BrowserPanel` adds the toolbar (back, forward, reload or stop, the address, the last agent, open in the device's own browser). Closing the panel closes the page (`onPanelClosed`); a panel whose page went away by itself (idle, a restart) opens its URL again while shown, one whose page was closed closes. The phone's **Web** tab (`MobileBrowser`) shows one page under an address row with a pages button: the list switches, closes and opens pages (this project's first); a keyboard button opens the phone's keyboard with a row of Esc, Tab, arrows, ⌫ and ⏎. On a phone an agent's `ui.open` of a page is a toast whose Open shows it in the Web tab (a warning when the agent asks to fill it). The key button (toolbar; the phone's key row) opens the fill menu. The palette has Open Web Page… and Show Web Page: <title>; the `app` panel has Open in Workbench's browser. Settings › Browser: on or off, whose sign-ins, which Chrome profile, the running browser and Stop.

**Verified** with Chrome 159 on Linux: `browser::tests::a_real_chrome_is_driven_end_to_end` (open, read, type, click, select, a dialog, a screenshot, a popup, back, Workbench's address refused and blocked, stale numbers, close, stop; skipped where no Chrome is installed), and a scratch instance driven from headless Chrome on the desktop and in a phone viewport (an agent's page in a panel, typing, clicking, the wheel, github.com, Back, the agent chip; on the phone the page list, a new page, a tap, typing and Backspace from the key row, a finger scroll, switching and closing). `signins = "chrome"` was checked to load the copied cookies and to delete the copy at stop. Filling: `browser::tests::fill` (Chrome's encryption against openssl's, both versions; site matching; addresses; a made-up profile read like Chrome's) and `saved_logins_and_addresses_are_filled_into_pages_never_into_agents` (a real Chrome: an agent's request, its answer without the password, the masked field after the site's Show, the password the site received, refusal, `never`, `always`, a navigated page, an address with a country list, a card field left alone); a scratch instance with a made-up Chrome profile, driven from headless Chrome (the request card, signing in, the key menu, an address, the search, Settings, turning it on, the phone's toast, card and key row); the real keyring and a real profile read for counts only. Not on macOS (built for it, never run) and not on Windows (unsupported: Chrome's pipe needs fds 3 and 4).

## Third phase (2026-09-27): code intelligence, debugger, CLion VCS, Confluence authoring, push, approvals, local history

Seven areas, built in parallel. Each owns its directories; the contracts below were fixed
before the build so the areas meet. Each area documents itself in its own subsection
below (routes, events, panels, trust, what is verified and what is not); their panels,
tool windows, events, REST prefixes, contracts, MCP tools and shortcuts are in the shared
tables above. "Integration" at the end says how the areas were wired together.

**New slices.** `lsp` (`server/src/lsp/**`, `web/src/features/lsp/**`) and `debug`
(`server/src/debug/**`, `web/src/features/debug/**`), with `[lsp]` and `[debug]` in
config.toml (`lsp::LspConfig`, `debug::DebugConfig`), REST under
`/api/projects/{pid}/lsp/**` and `/api/projects/{pid}/debug/**`, and `lsp::shutdown` /
`debug::shutdown` in `app::shutdown`. `[push]` (`platform::push::PushConfig`) belongs to
platform.

**Editor models (files contract, used by lsp and debug).** A Monaco model for a project
file has the URI `file:///<projectId>/<project-relative path>` (`~abs` instead of the
project id for absolute paths); only the files slice creates `file:` models
(`features/files/buffers.ts`). Other features reach models through
`features/files/modelAccess.ts` (`modelFile(uri)` is the one URI parser lsp, debug and git
use) and hook editors globally with `monaco.editor.onDidCreateEditor` / `onDidCreateModel`
(the namespace comes from `import('@/lib/monacoSetup')`). To show a file at a position, open the `editor` panel
(`openPanel({kind: 'editor', id: 'editor:<projectId>:<path>', params: {projectId, path, line,
column, t}})`); read-only views of files outside the project are the owning feature's own
panels.

**Trust.** Language servers and debug adapters run project code. Their commands come only
from config.toml (built-in presets plus `[lsp.servers.*]` / `[debug.adapters.*]`), never from
repository config. A project's language servers start only after the user enabled code
intelligence for it (remembered in `data_dir/lsp/`); a debug session starts only on a click,
like a run configuration. MCP tools never enable, start or approve anything.

**Permission requests from Workbench (terminals contract, used by platform push).**
- `AgentInfo.pendingPermission: {id, tool, summary, since} | null`: the Claude Code
  permission request a session is waiting on, when Workbench can answer it.
- `POST /api/agents/{terminalId}/permission {id, decision: 'allow' | 'deny', message?}` answers
  it. Devices only: agent tokens are refused (a session never approves itself). `409` when the
  request is no longer pending (answered in the terminal, timed out, or superseded).

**Push (platform).** `/api/push/**`, a service worker at `/sw.js` and `/manifest.webmanifest`.
A push for a permission request carries `{terminalId, permissionId}` so the notification's
Allow / Deny actions call the route above with the device's key.

### Code intelligence (lsp)

`server/src/lsp/**` and `web/src/features/lsp/**`: language servers bridged to the Monaco
editor for any language that has one. One server process per (project, server id), started
lazily, spoken to over stdio (`Content-Length` framing, `jsonrpc.rs`), shared by every
browser tab through one WebSocket per tab and project.

**Config** (`config.rs`). `[lsp] idle_minutes` (default 10) and `[lsp.servers.<id>]`
`{command, args, languages (Monaco ids), extensions, root_markers, enabled, label,
install_hint, env, initialization_options, settings}` (camelCase aliases accepted; TOML
tables become JSON). Built-in presets, in preference order (the first enabled, installed
server that handles a file by extension, else by language, serves it; servers of your own
come before the presets): `rust-analyzer`, `typescript` (typescript-language-server
`--stdio`), `pyright`, `basedpyright`, `pylsp`, `gopls`, `clangd`, `verible`
(verible-verilog-ls `--rules_config_search`, so a project's `.rules.verible_lint` applies;
Verilog and SystemVerilog), `vhdl_ls`, `bash`, `yaml`, `json`
(vscode-json-language-server), `taplo`, `marksman`, `csharp-ls`, `lua`. vhdl_ls reads the
project's `vhdl_ls.toml` (its libraries; without one it knows only the open files) and
stops when the IEEE libraries of its release are not next to its `bin/`. A preset's fields
are overridden one by one. Availability comes from PATH (or the configured path); a rustup
proxy (`~/.cargo/bin/rust-analyzer` → `rustup`) counts only when `rustup which
rust-analyzer` names a real binary, which is then run. The TypeScript preset gets
`tsserver.fallbackPath` from the `typescript` package installed next to the server
(typescript-language-server only looks in the workspace root, which fails for monorepos
with `web/node_modules`); TypeScript 7's native server (`tsc --lsp --stdio`) has no
`tsserver.js` and is configured as a server of your own. The LSP `languageId` comes from
the extension (`typescriptreact`, `shellscript`…). Servers start through `util::os::exe`:
on Windows an npm `.cmd` shim (typescript-language-server, pyright, bash, yaml, json)
runs as `node.exe` and its package script (whose folder `fallbackPath` is looked for
from), a rustup proxy is a hard link to `rustup.exe`, and another batch file runs only
with arguments cmd.exe cannot misread; absolute watcher globs (`C:\p/**/*.rs`) are
matched below their drive.

**Trust** (`trust.rs`). Nothing starts before the user enables code intelligence for the
project: `POST …/lsp/enable {mode?}` writes `data_dir/lsp/<id>.json` (0600, `{enabled, root,
enabledAt, mode, disabledServers}`; an approval for another directory does not count). The
UI asks with the Enable dialog (what runs, that it executes project code, where). Disable
stops the servers, closes the sockets (`{t:"disabled"}`) and clears diagnostics. Only
config.toml defines servers (`.workbench.toml` has no `[lsp]`; tested). Every write route
refuses in-process callers, so MCP tools cannot enable, start, stop or configure anything;
the socket also refuses them.

**Lifecycle** (`manager.rs`, `server.rs`). A server starts when a document it handles opens
in an enabled project, is initialized with the project root as its workspace folder and
the client capabilities Workbench implements (`server::client_capabilities`), then gets
`didOpen` for every open document of its language (under the project lock, so no change is
lost or doubled). It stops after `idle_minutes` with no open document and no request. A
crash restarts it after 1 s, then 4 s; the third crash within three minutes leaves it
`crashed` (notification; Restart in the popover). A start that fails (missing command,
container gone, initialize error) is `failed` with the reason and is retried with the next
document after a minute. Stopped by the user it stays off until restarted. The process
leads its own process group: stop sends `shutdown`/`exit`, then SIGTERM and SIGKILL to the
group (and `kill_inside` in a container); Workbench's shutdown and a removed or moved
project stop them. stderr, `window/logMessage` and lifecycle notes go to a 3000-line ring
per server, kept for the last process after it exits (`…/log`).

**Documents** are shared by every socket, reference counted per socket; the browser sends
full text (debounced 300 ms, flushed before every request on the document; 8 MB cap). Each
tab has its own buffers, so two tabs can hold different unsaved text for one file, while a
server has one text per URI (versions only grow): that of the tab **in use**, the last one
that sent a change, a save or a request. Every socket's own text is kept: a change, save or
request first hands the servers that tab's text of each document it has open (where another
tab's was theirs), so answers and edits (rename, code actions) match its buffers. Opening
a file never replaces another tab's text (a second window restoring its layout, a
reconnect); when the tab whose text the servers have closes the file or goes away, the most
recently used other tab's text takes over. Diagnostics go to the tabs whose text they were
computed for (the publish's `version`, else the current one) and to tabs without the file
open; a tab opening a file whose server text is another tab's gets empty lists (clearing
what it held), and a tab whose text becomes the servers' again without a new version (a
reload after a save elsewhere) gets the cached ones. The Problems window, the counts and
`code_diagnostics` show the servers' view (the tab in use). Servers that offer pull
diagnostics are asked 500 ms after a change (under the project lock, so the answer is
tagged with the version it is for). Diagnostics are cached per project (1000 per file, with
the version they are for); `lsp.diagnostics` carries the counts. Server requests handled:
`workspace/configuration` (from `settings`, by section or dotted path),
`client/(un)registerCapability` (file watchers), `window/workDoneProgress/create`,
`$/progress` (indexing %), rust-analyzer's `experimental/serverStatus`,
`workspace/workspaceFolders`, the `*/refresh` requests (forwarded), `window/showMessage`
(errors and warnings as toasts), `window/showMessageRequest` (a dialog in the most recently
active tab, 5 min, else no choice) and `workspace/applyEdit` (applied to that tab's buffers;
`applied: false` without a tab).

**Files changed on disk** that no browser has open (agents, checkouts, generators) reach
the servers as `workspace/didChangeWatchedFiles` from the files watcher's `fs.changed`,
filtered by the globs each server registered (created / changed / deleted; open documents
and directories skipped; an overflow is not expanded).

**URIs** (`uri.rs`). Browser models: `file:///<pid>/<rel>` (the files contract) and
`lsp-src://<pid>/<absolute path on the server's side>` (on Windows `lsp-src://<pid>/C:/…`,
and servers get `file:///C:/…`; `/c:/` and `/C%3A/` are read too, and the root matches
whatever the drive letter's case) for files outside the project that a
server pointed to (the standard library, `~/.cargo/registry`, `node_modules` through a
symlink, site-packages). Only URI fields are mapped, both ways: `uri`, `targetUri`,
`oldUri`, `newUri`, `baseUri` (Location, LocationLink, TextDocumentIdentifier,
publishDiagnostics, related information, inlay hint label parts, resource operations,
relative patterns) and the keys of `WorkspaceEdit.changes`. Text is never rewritten, even
when it is exactly a `file://` URI (a completion for a string literal type, its `newText`, a
hover, a diagnostic message), and `data` is left as the server wrote it (it comes back
verbatim in resolve requests). Outside paths named by those fields enter a bounded
per-project allow-set (50 000) that `GET …/lsp/source?uri=` requires (5 MB, UTF-8; read from
the host or with `docker exec … head -c` from the container). A symlinked or canonical root
maps too.

**Dev containers** (`launch.rs`). `mode`: `auto` (default: in the container when it runs and
the project's terminals use it, and the command exists there, else on the host),
`container`, `host`. In the container the server runs through `ExecTarget::wrap` without a
TTY (`-t` and the detach keys removed: a TTY would mangle the stream), as the container
user, in the mapped project folder; the command is found with `command -v` (and `rustup
which` for rust-analyzer); `env` values that are host paths the container cannot see are
left out; paths map through the workspace mount both ways; files only in the container are
served read-only from it. `processId` is null there. Verified with rust-analyzer in a
throwaway container: diagnostics, related information, navigation into the container's
standard library.

**REST** (`/api/projects/{pid}/lsp`): `GET` status (enabled, mode, dev container, every
server with state `off|starting|indexing|ready|stopped|crashed|failed|unavailable|disabled`,
progress, error, side, pid, command, availability and install hint, open documents,
`relevant` from root markers at the root or one level down, diagnostic counts, config
warnings); `POST enable {mode?}`, `POST disable`, `PUT settings {mode?, disabledServers?}`
(servers restart and tabs reopen their documents); `POST servers/{sid}/restart|stop`,
`GET servers/{sid}/log?tail=`; `GET diagnostics` (project files, most severe first, 5000);
`GET source?uri=`; `GET ws`.

**Socket** (`ws.rs`, `/api/projects/{pid}/lsp/ws`, selects on `auth.watch(caller).ended()`,
refused unless enabled). Browser → server: `open {uri, languageId?, text}` (→ `opened
{uri, server}` and the document's diagnostics), `change {uri, text}`, `close`, `save`, `req
{id, method, params, server?}` (routed by `params.textDocument.uri`, else `server`;
`workspace/symbol` without either asks every ready server and tags items `_server`),
`cancel {id}` (`$/cancelRequest`), `reply {id, result}`, `ping`. Server → browser: `hello
{servers}`, `caps`, `down`, `diagnostics {uri, server, diagnostics, version}` (to the tabs
whose text they are for, see Documents; after `opened`, one per server with cached
diagnostics, possibly empty), `res {id, server, result|error}`, `message`, `request {id,
method, params}`, `refresh`, `disabled`.
A socket's requests are cancelled when it closes; a socket that cannot keep up is closed
(1013) and resynchronizes. Per-method timeouts (10–120 s).

**Events.** `lsp.state {server, state, progress, transition}` (progress reports throttled to
400 ms), `{enabled}` and `{settings}`; `lsp.diagnostics {errors, warnings, infos, hints,
files}` (debounced 400 ms).

**MCP tools** (read-only; they only use servers that already run and never start one):
`code_diagnostics {path?}`, `code_symbols {query}`, `code_definition {path, line, column}`,
`code_references {path, line, column}` (1-based; a closed file is opened on the server for
that request only). Confined with `McpCtx::project_for`.

**Editor models contract** (`features/files/modelAccess.ts`, files slice, written by lsp):
`modelUriString(pid, path)` / `parseModelUri(uri)` (Monaco's encoding), `modelFile(uri,
projectOnly?)` (the file an editor's model shows, never a project root; debug and git use it
too), `modelUriFor`,
`peekModel` (open model, no loading), `readText` (buffer text with unsaved edits, else
disk), `ensureModel(pid, path) → {model, release}` (a buffer of the files slice; edits make
it dirty like any edit), `saveModel`, `isDirty`, `isReadOnly`, `onBuffersChange`,
`onBufferRevision` (saved or reloaded), `hasOpenBuffers`, and the path helpers
`isAbsolutePath`, `basename`, `samePath` (Windows drive paths, see "Editor models" under
TypeScript). `buffers.ts` exports `modelUri`.

**UI** (`features/lsp`). Providers are registered once for `file:` and `lsp-src:` models and
route each call to the model's server by capability (anything else answers nothing, so
Monaco's word completion and indentation folding stay): hover, completion (resolve,
snippets, additional edits, commit characters, label details; trigger characters are the
union of the ready servers', re-registered as servers come up), signature help,
definition / declaration / type definition / implementation (targets get short-lived
models so Ctrl+hover and peek can preview them), references, document highlights, document
symbols (outline, sticky scroll), formatting (document and range), code actions (applied
through Workbench, resolve, commands via `workspace/executeCommand`), inlay hints (refresh),
folding ranges, selection ranges. Diagnostics become markers (owner `lsp`, code links,
related information). Edits the servers make (rename, code actions, `applyEdit`) go into
the buffers of every affected file, opening a buffer for files no editor shows (released
once saved); the toast offers Save All; nothing is written to disk. Editors get actions
with CLion keys, added a microtask after `onDidCreateEditor` (Monaco fires it inside the
base constructor, before the standalone keybinding service exists):

| key | action |
|---|---|
| Ctrl+B / Ctrl+click | Go to Declaration or Usages (usages on the declaration itself; a chooser for several) |
| Ctrl+Alt+B | Go to Implementation(s) |
| Ctrl+Shift+B | Go to Type Declaration |
| Alt+F7 | Find Usages (tool window) |
| Ctrl+Alt+F7 | Show Usages (popup at the caret) |
| Shift+F6 | Rename… (preview of every edit, per file, before applying) |
| Ctrl+F12 | File Structure popup |
| Ctrl+Alt+L | Reformat Code (selection or file; failures reported, `null` answers point to the log) |
| Alt+Enter | Show Context Actions (quick fixes) |
| F2 / Shift+F2 | Next / Previous Highlighted Error |
| Ctrl+Alt+Shift+N | Go to Symbol… (palette command, works everywhere but terminals) |
| Alt+6 | Show Problems |

- Panel `lsp.source` `{projectId, uri, line?, column?, endColumn?, t?}`, id
  `lsp.source:<pid>:<path>`: a read-only library file, synchronized with the server so hover
  and navigation continue inside it; cross-file navigation goes through
  `monaco.editor.registerEditorOpener` (project files open the `editor` panel).
- Tool windows (bottom): `problems` (order 15; Current File / Project, severity filters,
  grouped by file, click to open) and `usages` (order 17; one tab per search, grouped by
  file with the line and the usage highlighted).
- Status bar: the project's servers (spinner and % while indexing, crashed/failed in red)
  and error/warning counts (click: Problems). Popover: enable/disable, where servers run
  (with a dev container), the servers serving the project's languages first (state,
  progress bar, command, pid, Restart / Start, Stop, Log, Off for this project), other
  servers with install hints, config warnings.
- Editor banner (overlay above a view zone): "Code intelligence is off" with Enable… / Not
  Now once per project; "not installed" with the install hint once per server and project.
- Dialogs: Enable, rename, server log (live), a server's question; popups: location
  chooser, File Structure, Go to Symbol.
- Palette: Go to Symbol…, File Structure, Show Problems, Show Find Usages, Code
  Intelligence…, Enable Code Intelligence….

**Verified**: Rust unit tests (framing incl. split reads and broken streams, id mapping
and cancellation, URI mapping host and container, allow-set, config and presets, rustup
proxies, trust gate, the launch command for containers, env filtering, watcher
classification, UTF-16 columns) and integration tests with a fake language server
(`src/lsp/testdata/fake_ls.py`: initialize, configuration, registration, progress,
diagnostics, hover, definition, references, rename, completion + resolve, workspace
symbols, custom requests, crash, `applyEdit`, cancel): nothing starts without enablement
(and not from MCP), repository config cannot add servers, the full editor protocol,
watched files, crashes with backoff then `crashed`, a server that cannot start, disable,
sign-out closing the socket, MCP tools; text that is a `file://` URI (completion label,
`newText`, command arguments, diagnostic message) comes back unchanged and does not make
the file readable, `data` round-trips verbatim; two tabs on one file (with and without
diagnostic versions): opening keeps the other tab's unsaved text, diagnostics reach only
the tab they were computed for, a request or change hands the servers that tab's text, a
closing or disconnecting tab hands over to the other; vitest for the conversions and UI
logic. In headless Chrome with rust-analyzer (standalone release, rust-src in scratch),
typescript-language-server (TypeScript 6), pyright: banner, Enable dialog, hover,
completion, signature help, diagnostics + Problems, navigation across files and into std,
the cargo registry and `node_modules`, usages, implementations chooser, rename preview and
apply + Save All, file structure, Go to Symbol, quick fixes, popover, log, missing-server
banner, both themes, and rust-analyzer in a dev container; with
typescript-language-server, a completion for a `"file:///etc/hostname"` literal type
inserts that text, and three tabs on one file with unsaved edits keep their markers on
their own lines. With the release binaries of Verible, vhdl_ls (0.88) and clangd (23) on
PATH: lint and syntax diagnostics as squiggles and in the status bar, definitions and
usages across files (a Verilog module instance, a VHDL function in another package), hover,
workspace symbols (vhdl_ls, clangd), a project's `.rules.verible_lint` switching a rule
off, and the `code_*` MCP tools on all three.

**Not done / limits**: with two tabs editing one file, the servers (and the Problems
window) follow the tab in use; an edit a server makes to a file the requesting tab does
not have open is computed on the servers' text, which may be another tab's unsaved one; a
server that sends no diagnostic `version` can, in a race with a switch between tabs, send
one batch to the wrong tab (the next batch corrects it). Code lens, linked editing,
`resourceOperations` (a server's create/rename/delete file edits are refused with a
message), one server per document (no eslint next to tsserver), rootMarkers only mark
relevance (the workspace folder is the project root), Monaco's own peek references show
no preview for files without a model (Alt+F7 / Ctrl+Alt+F7 are Workbench's).

**Hierarchy** (`HierarchyWindow.tsx`, right tool window `hierarchy`, order 50): Ctrl+Alt+H
(Call Hierarchy: callers or callees) and Ctrl+H (Type Hierarchy: supertypes or subtypes;
Monaco's Replace moves to CLion's Ctrl+R) run `textDocument/prepareCallHierarchy` /
`prepareTypeHierarchy`; each level loads when expanded (`callHierarchy/incomingCalls`,
`outgoingCalls`, `typeHierarchy/supertypes`, `subtypes`, routed to the server by
`params.item.uri`). A caller opens at its call site, a callee or type at its declaration; a
branch that reaches one of its own ancestors is marked recursive. Servers without the
capability say so (typescript-language-server has no type hierarchy; clangd has both).

**Semantic highlighting** (`semanticTokens.ts`): `textDocument/semanticTokens/full`
through one Monaco provider. Each server's legend is mapped onto the token types and
modifiers Workbench announces in `initialize` (aliases such as tsserver's `member` →
`method`; unknown types are dropped and positions re-encoded). Monaco gets that legend with
`variable` renamed `localVariable`, because theme rules match by name and the Monarch
`variable` rule would colour every local. `lib/monacoSetup.ts` colours types teal, functions
and methods blue, fields and enum members purple, macros and decorators like annotations
(from the `--syn-*` tokens of each theme); the whole-document feature is imported
explicitly (`register.all` only has the viewport one), and a document's features ask again
once it has its server (`onOpened`).

### Debugger (debug)

`server/src/debug/**` and `web/src/features/debug/**`: a CLion-like debugger over the Debug
Adapter Protocol, for any language with a DAP adapter, and for programs on microcontrollers
and other remote targets through gdb ("Remote targets (embedded)" below).

**Adapters** (`adapters.rs`). Presets, in preference order: `gdb` (`gdb -q -i dap`, GDB ≥ 14;
C, C++, Rust, Fortran, Ada, D), `lldb-dap` (also `lldb-vscode` or a versioned `lldb-dap-NN`
on PATH), `codelldb` (`codelldb --port {port}`, TCP), `debugpy` (`python3 -m
debugpy.adapter`; on Windows `python`, else `py -3`), `delve` (`dlv dap --listen
127.0.0.1:{port}`, TCP). Adapters are found and started through `util::os::exe` (an npm
shim as node and its script; another batch file only with arguments cmd.exe cannot
misread). On Windows gdb reads only MinGW debug information: with an MSVC Rust
toolchain a gdb session says so and loads no pretty printers. `[debug.adapters.<id>]`
overrides a preset field by field or defines another adapter (`command` required): `kind`
(`gdb|lldb|codelldb|debugpy|delve|generic`, the launch-argument dialect), `label`, `command`,
`args`, `languages`, `transport` (`stdio|tcp`: `{port}` in `args` becomes a free loopback
port Workbench connects to), `enabled`, `env` (plain values, e.g. `PYTHONPATH`),
`adapter_id` (DAP `adapterID`), `launch_defaults` (merged into every launch/attach
request), `connect_timeout_s`, `install_hint`. `[debug] default_adapter.<language> = "<id>"`
picks the adapter per language; otherwise the first *available* one listing the language.
Availability is probed (cached 30 s): the command on PATH, `gdb --version` ≥ 14 and
`python print(6 * 7)` (DAP is a Python module of gdb: one built without Python fails `-i dap`
with an error nobody reads), `import debugpy` for the configured interpreter; the UI shows
the problem and the install hint. Four more presets are GDBs for remote targets
(`gdb-multiarch`, `arm-none-eabi-gdb` (`-gdb-py` first when it exists), `riscv-gdb`,
`xtensa-gdb`; their commands are the first of several vendor names on PATH, and they list the
language `embedded` only, so no ordinary launch picks them).

**Trust.** Adapter commands come only from presets and config.toml. Repository layers may
define launch configurations (`[[debug]]`, they only run on a click, like run
configurations) and name an adapter by id, never a command; `restrict_repo_layer` tags them
with their layer (`source`), and `${secret:NAME}` in a repository launch configuration's
`env` resolves only against the overlay (`repo_secret_names`). Adapters start in a
directory of Workbench's own (`data_dir/debug/adapter`, `/` in a dev container), not in the
project: `python3 -m debugpy.adapter` puts its working directory first on `sys.path`, so a
repository's `debugpy/` or `platform.py` would otherwise run inside the adapter (and an
attach to an unrelated process would run repository code). Only gdb and delve *launches*
run in the launch's `cwd` (GDB < 15 has no `cwd` launch argument; `go build` finds the
module from its directory); gdb imports nothing from it. The DAP `cwd` argument still sets
the program's directory (`process::runs_in_project`). The session's `${secret:…}` values
are masked (`Session::redact`) in everything that shows what the program holds, not only
the console: variables, evaluate (every context), set-variable, completions, frame and
thread names, the stop's description and text, `source`/`file` contents and
`debug_state` — so the Variables view, watches, hover and "Ask agent" never see them.
Every write route
(`POST sessions…`, control, evaluate, set-variable, completions, breakpoint and watch
writes) refuses in-process callers: agents act through their own tools (`agent.rs`), not
these routes. Deriving configurations runs nothing (no `cargo metadata`: a
`rust-toolchain.toml` or `.cargo/config.toml` could run repository code).

**Launch configurations** (`launch.rs`, `derive.rs`, `config/project.rs`). `[[debug]]`
entries merge by `name` like `[[run]]`: `name`, `adapter`, `request` (`launch|attach`),
`language`, `program` (project-relative, on Windows with `/` or `\`, absolute or `~/`; `{root}`, toolchain
placeholders and `${workspaceFolder}` expand), `module` (Python `-m`), `args`, `cwd`, `env`,
`pre_launch` (alias `preLaunch`: a run configuration's name, started through the apps
slice and waited for until it exits 0 or is ready, or a command run in the run shell
(`bash -lc`; PowerShell on Windows) in a Command terminal; runs that need confirmation
are refused; the command's terminal tab, titled `Before debugging: <name>`, is closed (hidden, its
output kept in the terminal history and reachable from `prelaunchTerminalId`) when it exits 0 unless it
left background processes, and a failed one keeps its tab until the next run of the same step closes it
in turn: `session::run_in_terminal`), `stop_on_entry` (alias
`stopOnEntry`; for gdb it means "stop at `main`": `stopAtBeginningOfMainSubprogram`),
`console` (`terminal` — the default where the adapter supports `runInTerminal` — or
`console`), `pid` (attach), `extra` (adapter arguments merged last). Derived ones, after
the explicit ones (explicit names win): Cargo targets of the root and of every Cargo
component detection found (`app/server`): binaries, examples, library unit tests and
integration tests, parsed from `Cargo.toml` files (members with `dir/*` globs, `autobins`…);
their pre-launch is `cargo build|test --no-run --message-format=json-render-diagnostics`
in a terminal with stdout redirected to a file (`data_dir/debug/tmp/<sid>.cargo.json`, or
`/tmp` in a dev container read back through `docker exec`), whose `compiler-artifact`
messages name the executable; CMake `add_executable` targets when a build directory with
a `CMakeCache.txt` exists (`cmake --build <dir> --target <name>`, then the newest
executable of that name in the build tree); Python scripts and modules from run
configurations (`python x.py`, `python -m m`, `uv|poetry|pdm… run …`, `pytest`, `uvicorn`…;
the run's or the project's `.venv` interpreter becomes debugpy's `python`); Go main packages
(root and `cmd/*`, delve `mode: debug`).

**Sessions** (`session.rs`, `client.rs`, `protocol.rs`, `process.rs`). A session is an
adapter process (own process group) or TCP connection, spoken to through `DapClient`:
`Content-Length` framing (noise before a header becomes adapter output), requests with
timeouts correlated by `seq`, events and reverse requests through a bounded channel to the
session's event loop. Start: pre-launch → adapter → `initialize` → `launch`/`attach` *sent
without awaiting it* (gdb answers only after `configurationDone`) → the `initialized` event
→ breakpoints, function breakpoints, exception filters → `configurationDone` → the launch
answer. gdb gets the program as an argument so breakpoints resolve at once, and for Rust
the default toolchain's pretty printers (`rustc --print sysroot` run outside the project
with `RUSTUP_AUTO_INSTALL=0`: a `rust-toolchain.toml` could name a toolchain inside the
repository, whose scripts gdb would load). A native attach is checked (`TracerPid`): gdb 17
answers `attach` with success when ptrace refused it; the error then explains
`kernel.yama.ptrace_scope`. On Windows (`util::os::support`) gdb neither attaches to a process
(an attach by language picks lldb-dap or CodeLLDB; one that ends up with gdb answers
`unsupported_platform`, a gdbserver `target` still goes) nor loads the pretty printers (the
console says so). Reverse requests: `runInTerminal` spawns a Workbench Command
terminal (`meta.debug`, `meta.debuggee`; redacted like the session's env), so the debuggee
has a real TTY; `startDebugging` starts a child session (`parentId`) with the given
configuration, sent as-is: when the configuration names a loopback `connect: {host, port}`
(debugpy's subprocesses) or the adapter talks TCP, the child opens a new DAP connection to
the parent's adapter (which knows the child process) — `initialize`, then `attach` with the
configuration; otherwise (a stdio adapter) it gets an adapter of its own. A non-loopback
address is refused, and so are connections inside a dev container (there debugpy launches
get `subProcess: false`, so subprocesses run undebugged instead of waiting forever). Child
sessions end before their parent: Stop terminates them (`terminateDebuggee` when Workbench
launched the tree), a parent that ends by itself detaches the ones still running. The UI's state per session: `starting|running|stopped|
terminated|failed`, `stopEpoch` (bumped on every stop, resume and `invalidated`: frame ids
and variable references of an older epoch are stale), `stopped {reason, description,
threadId, hitBreakpointIds (ours), duringEvaluation?}`, threads, exit code, process,
the capabilities the UI uses, the pre-launch and debuggee terminal ids. Stepping marks the
session running *before* the request, so a `stopped` event that overtakes the answer
wins. Run to Cursor adds a breakpoint only that session has, removed at the next stop.
Stop: `terminate` (launch, when supported) and `disconnect {terminateDebuggee: launch}`
(an attach detaches); the session then carries `stopRequested: true`, the killed program's
`exited` code is not recorded (the console says "Process stopped"), and the UI labels it
*Stopped* (an attach: *Detached*). An adapter whose stream ends while nobody ended the
session (no `terminated`/`exited`, no Stop) fails it: "<adapter> exited unexpectedly (exit
code N | killed by SIGKILL): <its last stderr lines>". Ending (`finish`, idempotent, awaited by concurrent callers): the
client is dropped (stdin EOF ends stdio adapters even when Workbench is SIGKILLed), a
debuggee we launched that is still the adapter's child is killed, the adapter's group gets
SIGTERM then SIGKILL, debuggee terminals and our pre-launch terminal are killed (a
pre-launch *run configuration* belongs to the apps slice and stays). `debug::shutdown`
stops every live session (8 s bound). At most 16 live sessions; 6 ended ones per project
are kept for their console (older ones are forgotten with `debug.session {removed: true}`). Console: DAP output plus `adapter` (its stderr / non-DAP
stdout), `workbench` and `repl-in|repl-out|repl-err` entries, redacted, capped (3000
entries, 2 MB), batched into one `debug.output` per burst of events.

*Evaluation stops.* A watch that calls a function can hit a breakpoint inside it; every
new stop re-evaluates the watches, which would stop again, forever. `evaluate` requests
are tagged, and the reader annotates events read while a tagged request waits with the tag
of the *oldest* one (lowest `seq`: adapters handle requests in order, so that is the one
running; `client::PENDING_TAGS`, the stream's order survives the split between responses
and events): such a stop carries `duringEvaluation: <expr>`, the UI shows why the program
stopped and evaluates that watch only on request from then on. The UI evaluates a
session's watches one at a time (`api.inTurn`), and a queued one whose stop epoch passed
is not sent.

**Dev containers.** When the project's terminals and runs use its running container
(`devcontainer::exec_target`), the adapter runs inside: its executable is looked up with
`devcontainer::agent_command`, the argv comes from `ExecTarget::wrap` minus `-t` (DAP is a
byte stream), the wrapper's pid file lets `kill_inside` end it, and pre-launch steps and
debuggee terminals get `meta.inContainer`. Paths map both ways in the server
(`PathMap`: breakpoints are sent with container paths, frames and output sources come
back as project paths), whatever the adapter supports. TCP adapters and attach are
refused inside a container (stdio adapters work). Verified with a throwaway container of
`mcr.microsoft.com/devcontainers/rust:1-bookworm` running the tests' fake adapter (program,
cwd and breakpoints sent as `/workspaces/…`, frames back as project paths, stderr apart,
env values outside argv, the adapter gone after Stop); that image's GDB is 13 (no DAP), so
a real debugger inside needs GDB ≥ 14 or lldb-dap in the image.

**Remote targets (embedded)** (`servers.rs`, `elf.rs`, `launch.rs`, `session.rs`, `process.rs`).
A `[[debug]]` entry with a `[debug.remote]` table debugs a program on a microcontroller (or
another computer, or a simulator) through a gdb remote stub, with OpenOCD, J-Link, pyOCD,
`st-util`, QEMU or any server that speaks gdb's remote protocol on a TCP port. Its `request`
becomes an attach and the adapter must be a gdb. The GDB (`launch::remote_adapter`): the
named `adapter`, else `[debug] default_adapter.embedded`, else the first available of
`adapters::gdb_candidates(arch)` for the program's ELF header (`elf::arch`: Arm →
`arm-none-eabi-gdb`, RISC-V → `riscv-gdb`, Xtensa → `xtensa-gdb`, then `gdb-multiarch`; the plain
`gdb` only for the computer's own architecture; a program not built yet → `gdb-multiarch`
first). Fields: `server` (a debug server id), `server_args`, `connect` (gdb's `target remote`
argument; default the server's port on this computer), `port`, `init`, `reset` (one command or a
list; `[]` overrides the server's default), `download`, `stop_at` (`main`, `reset` or any gdb
location; naming one implies `stop_on_entry`), `source_map` (`[from, to]` pairs → gdb
`set substitute-path`, `to` takes `{root}`), `svd`, `channels`, `extended`, `attach`, `exec_file`, `on_stop` (`resume`, the default, or `halt`: the
OpenOCD preset's `Server::post_args` — a `gdb-detach { resume }` handler for every target, placed after
the user's `server_args` whose files define the targets — are left out for `halt`; other servers have
none; `launch::OnStop`). **Debug servers** are the presets `openocd`,
`jlink`, `pyocd`, `st-util` and `qemu-arm` merged field by field with `[debug.servers.<id>]` of
config.toml (`label`, `command`, `args`, `enabled`, `env`, `init`, `reset`, `download`,
`ready_timeout_s`, `install_hint`), plus custom ones (`command` required); `{port}`, `{port2}` …
`{port9}` in their arguments are ports (`servers::ports_needed`: the highest one used decides how
many `process::free_ports` issues), and `{program}`, `{root}`, toolchains and
`${workspaceFolder}` expand in the server's and the configuration's arguments
(`launch::remote_plan`). `remote_plan` checks, before anything runs and again in the Start view's
problems: an unknown server, neither `server` nor `connect`, `server_args` without a server, a
server whose arguments have no `{port}` while the configuration names no `port` and no loopback
`connect` to wait on, a control character in a gdb command or `connect` (one gdb line each), a
download without a `program`, a program that does not exist and has no pre-launch step. The
server's availability is its command on PATH (`servers::locate`; J-Link also `/opt/SEGGER/JLink`),
never run (`JLinkGDBServer` would start serving).

*Start.* Pre-launch → **server** → adapter → `initialize` → `attach {program, target}` →
breakpoints, `configurationDone` → **preparation** → run. The server
(`process::spawn_server`: its own process group, stdin closed, stdout and stderr line by line
into the console as category `server`, the launch configuration's env on top of its own) gets
ports from `process::free_ports`: random ones in 20000–29999, below every system's ephemeral
range (the system hands a just-released port to another `bind(0)` about 1% of the time — measured
— and OpenOCD binds seconds after it started), none this process issued in the last two minutes,
none listening. Ready means the gdb port listens, found **without connecting**
(`process::listening_on`: on Linux the LISTEN rows of `/proc/net/tcp*`, which cannot mistake a
client's socket for a listener; elsewhere a bind probe): `st-util`, `gdbserver --once` and pyOCD
without `--persist` serve one connection and exit, so a probe that connected would leave gdb with
nothing to attach to. A server that exits first fails the session with its last error lines
(`OpenOCD exited before it was ready (exit code 1): Error: unable to find a matching CMSIS-DAP
device`; gdb is never started), one that never listens within `ready_timeout_s` (30) is killed, a
fixed `port` something else holds is refused. From then on a watcher fails the session when the
server dies (`exited unexpectedly`). gdb gets the program on its command line, so breakpoints
verify before the connection exists (as for a launch), and `attach` carries `program` and
`target` (`launch::arguments`; gdb's DAP attach issues `target remote`). Connecting halts the
target, and gdb reports that stop *after* the attach answer: the session is **held** in `starting`
(`Data::hold`; the preparation waits for the held stop, `held_stop`, and says what it is doing in
`phase`: `Initializing the target`, `Resetting the target`, `Downloading fw.elf`, `Running`). The
preparation sends gdb commands through the console's channel (`evaluate`, context `repl`, 10
minutes each, echoed as `repl-in`/`repl-out`/`repl-err` like typed commands): `init`, `reset`, then
with `download` `load` and `reset` again (the new image starts from the reset vector), then — with
`stop_on_entry` — `thbreak <stop_at>` (a temporary *hardware* breakpoint: flash cannot take a
software one; if gdb refuses it the target stays halted and the console says why) and `continue`;
for `reset` nothing resumes it and the stop has the reason `entry`. A failing command ends the
session with the command and gdb's words. Preset defaults: `openocd` `reset = monitor reset halt`,
download; `jlink` `monitor reset`, `monitor halt`, download; `pyocd` `monitor reset halt`,
download; `st-util` none, download; `qemu-arm` none, no download (QEMU loads the image; its first
serial port is the console's `server` output).

*End.* Stop is a detach (`disconnect {terminateDebuggee: false}`: gdb never kills a target);
`finish` then ends the server (SIGTERM, SIGKILL after 2 s, its whole group). A server also dies
with Workbench (`ProcGroup::prepare_dies_with_parent`: `PR_SET_PDEATHSIG` on Linux, the job object
on Windows), because nothing else tells it its parent is gone (gdb ends on stdin EOF, a server
does not): a crash or SIGKILL never leaves an OpenOCD holding the probe. Rerun plans again,
new ports included. A child session never inherits the remote plan. Refused with the way out:
an adapter that is not a gdb.

*Live Watch* (`live.rs`, `tcl.rs`; web `LiveWatchView.tsx`, `liveStore.ts`). gdb's DAP refuses `evaluate` and
`readMemory` while the program runs (`notStopped`), so a running target is read through OpenOCD's Tcl RPC
port (a command and `0x1a`, the reply and `0x1a`, no status: a failure is the message). `Server::live_port`
names it (`{port3}` in the OpenOCD preset; `[debug.servers.<id>] live_port` for another OpenOCD; validated
in `remote_plan`: a `{port2}`…`{port9}` the arguments use), `start_server` stores the issued port in
`Session::live` and calls `live::start`. **Trust:** that port runs any OpenOCD command (`exec`); `TclClient`
can only build `read_memory <addr> <8|16|32|64> <n>` from numbers (its `call` is private), OpenOCD 0.12
listens on loopback, the routes that add, remove or retime are user-only, and the batch gdb below runs
in `data_dir/debug/tmp` (Python would import `json.py` from a project directory) with `-nx`,
`auto-load off` and no debuginfod. *Finding the address:* `resolve` runs the session's own gdb (adapter
command and arguments minus `-i dap`) as `-batch` on the ELF with a one-line `python WB_EXPR = "<expr>";
exec(<code>)` that prints `WBLIVE {addr,size,kind,type}` (lvalues only; `kind` from the type code:
`int`/`uint` by casting -1, `float`, `bool`, `ptr`, `enum`, else `bytes`); it needs no target, so it works
while the program runs. The address of the ELF is a link-time one, so `fixed_address_only` refuses what
follows a pointer or an index held in memory (gdb would answer from the file's initial value). At most 16
items of at most 64 bytes; `peripheral_note` refuses an address inside an SVD register with `readAction`
and flags the peripheral regions. *Reading:* one poller task per session (`poll`: every `interval_ms`,
default 250, 50-5000; idle while the session is `Starting`) reads each resolved item with the widest
aligned access (`tcl::plan_read`), decodes it (`live::decode`: numbers, 64-bit values and bytes as
text), keeps the last sample and the history, and emits `debug.live {sessionId, samples|items|intervalMs|pausing|pauseMs}`; a transport
failure drops the connection and reconnects next cycle, a command failure is that item's error.
*Persistence:* the expressions are `ProjectDebug.live_watches`; a new session re-adds them in the
background after its server is up, an unresolvable one stays with its reason. REST: `GET|POST|PUT
sessions/{sid}/live` (snapshot, `{expression}`, `{intervalMs}`), `DELETE sessions/{sid}/live/{id}`; `409`
when the session cannot read while the program runs. `debug_state` carries `live` (expression, type, value) for agents.
`SessionInfo.live` turns the web tab on. **Verified:** a fake Tcl server and a fake batch gdb through the
real session code (values move, kinds, refusals, only `read_memory` on the wire, restore, agents);
`tcl`/`live` unit tests; on a NUCLEO-C092RC with the real OpenOCD preset and gdb-multiarch: variables of the
running blinky (`ticks` 500 ms apart, the LED's `ODR` toggling), the Live tab in headless Chrome in both
themes. **Not verified:** a vendor OpenOCD with `live_port`, a 64-bit target, big-endian parts.

*Reading by pausing* (`pausing.rs`; `Mode::Pausing`). A debug server with no Tcl port (J-Link, pyOCD, st-util, QEMU, a plain
OpenOCD) has no side channel to read memory while the core runs. A gdb session on an embedded target (`plan.remote`, adapter
kind gdb) can still read, by stopping the program for a moment: `SessionInfo.live` is then true with `liveMode: "pausing"`,
and nothing is read until the user allows it for the session (`PUT sessions/{sid}/live/pausing {enabled}`, user-only; the Live
tab asks first and says what it costs). Each round is `pause`, one `readMemory` per value, `continue`: values in ordinary
memory within 16 bytes of each other are one read (`plan_reads`, at most 256 bytes), peripheral registers are always read alone
at their exact size. The stop must not look like debugging, and the user's own motion must stay the user's. One lock decides
(`Session.quiet`): a round marks itself in flight (`begin_round`) and `session::on_event` swallows the `pause` stop it causes
(the state stays `running`, `stopEpoch` does not move, nothing is announced, a second report of the same halt goes with it);
but no round begins while the user's step is in flight (`stepping`, set by `control`, cleared by the next stop) or while their
Pause is on its way (`user_pause`, claimed by `claim_for_user_pause` after any round in flight has finished, and held until the
stop is shown), so a step is never ended by a read and a slow probe's stop is never taken for a read's. Every stop that is
shown is real, and a real stop is never resumed from here: the state is checked before the wait is trusted and again just before
`continue`. A stopped program is read without any pause, so the values follow stepping. A pause request that failed or was
slow still waits briefly for its stop, so a swallowed stop is always resumed; a `continue` that fails turns the stop into a real
one (the user hears of it, unless the session is already ending); a round that fails, or that read nothing, shows the reason on
every value and the next rounds wait longer. Not faster than every 100 ms. The poller times
each round and tells the user (`pauseMs`, a running average, in the snapshot and with the readings): on the NUCLEO through
OpenOCD about 45–50 ms per round, 17% of the time at 250 ms, which `SysTick` shows as 827 ticks a second instead of 1,000.
Hazard learned on the way: st-util 1.8.0 does not know the STM32C092 (`unknown chip id 0x44d`), wedges the probe on its first
memory read and crashes, leaving the core halted; recover with a USB reset of the probe and OpenOCD's `resume`.

*History* (`live::Point`, `LiveState.history`). The poller keeps the newest 12,000 readings of every item (a number, NaN for a
failed one or what is no number, and the digits of a whole number a double cannot hold), dropped with the item. `GET
sessions/{sid}/live/history?since=&limit=&maxPoints=&ids=` returns them as `{t, v, exact?}` per item (null for a gap; `maxPoints`
thins each series, every slice keeping its lowest and highest). The browser seeds its own buffer from it the first time it looks at
a session, so a reloaded page has the last minutes; agents and scripts read the same.

*Plots* (`plots.rs`; stored in `ProjectDebug.plots`, `data_dir/debug/<project>.json`). A plot is `{id, name, series: [{expression,
slot, hidden?}], windowMs, scale}`, validated on every write (id of letters, digits, `-` `_` up to 40; a name of up to 60
characters; up to 8 series, one colour slot 1–8 each, no expression twice; a span from `WINDOWS_MS`; scale `shared` or
`normalized`; at most 40 plots a project). REST: `GET plots`, `PUT plots/{id}` (add or replace one, user-only), `DELETE
plots/{id}` (user-only), `GET plots/{id}/data?seconds=&maxPoints=` (statistics and thinned readings of every series from the
project's newest session that reads values; a series that session does not watch says `watched: false`); each change is
announced as `debug.plots {projectId, plots}` so every browser and device shows the same. MCP: `debug_plots {plot?, seconds?,
maxPoints?}` (read-only: with no `plot` the list, with one the data; agents never change plots).

*Plot viewer* (`PlotPanel.tsx`, `plotStore.ts`, `plotBuffer.ts`, `plotMath.ts`, `plotDraw.ts`, `plotActions.ts`,
`liveSnapshot.ts`, `livePausing.ts`). The `debug.plot {projectId, plotId}` panel draws Live Watch's readings of the project's
active session; each plot is a configuration of its own, so a project keeps one per question and several can be docked side by
side. *Readings:* `plotBuffer` keeps up to 12,000 per item and session in plain arrays outside React state (`ingest` from
`debug.live` in `DebugProvider`, `seed` from the Live snapshot, `seedHistory` from the server's history, freed with the
session; a removed item's late readings are dropped; a failed reading or a non-number is a gap; a 64-bit value keeps its digits
in `Track.raw` for the tooltip, table and CSV while the line uses the nearest double), and `usePlotClock` re-renders a view at
most once per frame. The Live tab's sparkline reads the same buffer over at least the last 30 s (`sparklinePoints`).
*Configurations:* `plotStore` shows edits at once and writes each plot back (`PUT`/`DELETE`), listens to `debug.plots` (not
while its own writes are in flight, then it fetches the list once), and fetches the lists again after a reconnect; plots an
earlier version kept in the browser (`wb.debug.plots.v1`) move to the server the first time a project has none there. A series
is an expression with a colour slot given when it is added and never changed, matched by expression to the session's watch
list. One the session does not watch reads "not read" with a Watch button; adding a series during a live session watches it
first (`POST …/live`, the user-only route of the Live tab; bytes and unresolvable expressions are refused and the watch just
made is removed, using the server's list to know it is new). A new session brings the project's watches back, and the plot
follows the project's active session. *Drawing* (`plotDraw.ts`, canvas, colours read from the tokens when the theme changes):
one y axis only. Scale `shared` is the values' own unit; `normalized` draws every series as a percentage of its own range in
view on that one axis (never two scales), the tooltip, legend and table keep the real values. Lines are 2 px and break at a
failed reading or a hole longer than `plotGapMs`; `decimateRuns` keeps each pixel column's first, last and extremes, so spikes
survive. The crosshair snaps to readings (pointer, or Left/Right/Home/End/Esc on the focused chart) and a tooltip lists every
series; the legend lists names and values (and toggles, removes), names sit at line ends only for up to four lines that end
apart, and a table view with "Copy Readings as CSV" is the chart's twin. *Scrolling:* the view's right edge is `pausedAt` (null:
following the newest reading). The wheel scrolls through time, a drag pans, Ctrl/Cmd+wheel and `+`/`-` zoom through the spans
(5 s … 30 min, around the pointer; a following chart keeps following), PageUp/PageDown page, Home goes to the oldest reading and End
back to the newest, and an arrow key that steps past the edge scrolls with the crosshair; a scroll bar under the chart
(`PlotScrollbar`, lined up with the time axis, `role="scrollbar"`) shows the readings kept and the span in view, with Follow. A
panel squeezed shorter than its parts scrolls vertically. *Reach:* the Live tab's Plots button (New Plot, New Plot from Watched
Values, the saved plots) and each row's menu (Plot in New Plot, Add to …), and the palette (New Plot, Open Plot …). Desktop only.
**Verified:** Rust unit tests (validation, history, thinning, statistics, read planning) and an integration test of the plot
routes, history, data and `debug_plots` through the fake Tcl server; integration tests of reading by pausing through a fake
adapter that keeps running (the pauses stay invisible, a real pause is left alone, every pause is followed by its continue even
when the session is stopped; the user's step is not ended by a read; the user's pause is not taken for a read's when the halt is
slow; rounds that read nothing back off), the last two proven to fail without their fix; web unit tests (maths, buffer, store against a fake server including the migration, drawing against a recording
canvas); headless Chrome against a scratch instance with a fake board: both scales, hover, keyboard, scrolling by every input,
zoom, a second browser seeing and editing the same plot at once, history after a reload, migration of browser-only plots,
session end and restart, delete, 50 ms polling over 5 minutes (about 60 fps, no long tasks), in both themes. **On hardware**
(NUCLEO-C092RC, a blinky): through the OpenOCD preset, `ticks` advanced 1,004 a second, the LED toggle drew as a 500 ms square
wave, 50 ms polling held about 60 fps, and the firmware was running after Stop; through OpenOCD without a live port, reading by
pausing: the session showed only `running` with a constant stop counter, nothing was read before it was allowed, a user pause
stayed a real stop, a run to a line stopped for real in the middle of the rounds and stayed stopped, eight steps in a row (one of
them 0.7 s over a delay loop) each ended at its own stop, taking pausing away ended the reads, and the measured cost agreed with
the `ticks` rate. **Not verified:**
J-Link and pyOCD themselves (they take the same path as the plain OpenOCD), a program that is sensitive to being stopped, and
scrolling on the board (checked on the fake board only).

*Server output* (`servers::ServerWatch`, fed by `start_server` for every line of the debug server). An
`unknown chip id` line (st-util on a chip newer than its tables: it connects, then hangs on the first
memory read) adds a one-time hint to the console. Three `LIBUSB_ERROR_TIMEOUT` lines within 30 s (a stuck
probe, which the adapter would otherwise wait out for minutes) fail the session at once with the reason
and the server's tail, once the server is up; while it is still starting the startup reports its own end.
*Ports*: `process::pick_ports` takes a `usable` rule; on Windows (`bindable`) a candidate must also bind on
127.0.0.1, because Windows keeps port ranges for itself (WSAEACCES, WinError 10013) and a server told to
listen there fails to start. Elsewhere nothing in the range is reserved and a bind probe would be a
listener a forking thread copies.

*Extended-remote* (`extended`). gdb's DAP `attach` issues `target remote` only, so for a stub that
needs `target extended-remote` Workbench connects itself, through the console's channel, before
it sends the DAP request (`session.rs`, step 3b): `target extended-remote <connect>`, `set remote
exec-file <exec_file or program>` when the stub runs the program, then `init` (a probe's scan).
The request (`launch::plan_config`) is then a `launch` of the program for `extended` without
`attach` (gdb's `run` on the stub: gdbserver `--multi`; stops at `main` like a native launch, no
held connect-stop) or an `attach` whose `pid` is the target number (`attach <n>`; Black Magic Probe
after `monitor swdp_scan`), which carries no `target` because the connection exists.
`remote_plan` refuses `attach` without `extended` and `exec_file` anywhere but a stub that runs the
program. **Verified** with a real `gdbserver --multi`
(launch). **Not verified:** the attach form on a real probe; with GDB 17.1 the DAP server aborted
on an attach to an extended-remote target in the probe script, so BMP is written from gdb's
documentation.

*Output channels* (`channels.rs`, `itm.rs`). `[[debug.remote.channels]] {name?, port, format?,
itm_port?}`: a TCP port on this computer (a number, or `{port2}`…`{port9}` that the server's
arguments also use: `launch::channel_plans` refuses `{port}`, a placeholder nothing uses, a server
that is not started, `format` other than `text`/`itm`, `itm_port` above 31 or without `itm`, more
than 8). Once the server listens each channel connects (retrying every 2 s: RTT's port opens when the
program runs, a reset closes it; never blocking the session), and its bytes go to the console as
category `target` (the console logs `NAME connected (port N)` and `NAME closed`; a line without its
newline is shown once the channel has been quiet for 150 ms; with several channels each line starts
`[NAME] `). `itm` decodes a SWO stream (`Itm`: packets may be cut anywhere between reads; everything
but instrumentation packets, that is timestamps, overflow, synchronisation and the DWT sources, is
read past; the bytes of one stimulus port are the text). `target` joins `stdout` in the agent summary and in
`debug_state`'s console tail. **Verified:** a fake server (`fake_server.py --channel`), QEMU's real
UART through a channel, the ITM decoder on synthetic packets. **Not verified:** a real SWO pin or J-Link
RTT.

*Peripherals* (`svd.rs`, `peripherals.rs`). `svd` names a CMSIS-SVD file (project-relative, absolute or
`~/`; read once per session, `Session::svd`): peripherals (with `derivedFrom`), clusters flattened,
`dim` arrays, registers with their size, access and `readAction`, fields with enumerated values.
Routes (user-only: `GET sessions/{sid}/svd`, `GET …/svd/{peripheral}?read=&registers=`, `PUT
…/svd/{peripheral}/{register} {value, field?}`; an in-process caller is refused, because reading
memory-mapped registers has side effects). A register is read with DAP `readMemory` of exactly its
size (8 reads at a time), at the session's current stop, and only while it is suspended; a register
with a `readAction` or write-only access is `skipped` unless named in `registers`. A write is a
`writeMemory` of the register's size; a field is written by reading the register, replacing its bits
and writing it back (refused for a register with a `readAction`; a value that does not fit the field's
bits, or a name it does not have, is `400`). `SessionInfo.peripherals` turns the web tab on. **Verified:** the
parser on ST's STM32F407 SVD, the routes against the fake adapter (sizes, skips, faults per register,
read-modify-write, refusals, agents refused), SysTick on QEMU's Cortex-M3 (reload value, enable bits,
a field written and read back), the tab in headless Chrome in both themes.

*Dev containers.* A project that runs in its dev container builds there (`pre_launch` goes through
`SpawnSpec` with the container target, `plan.build_target`) while gdb, the server and the channels
stay on this computer (`plan.target` is `None`: the probe is here). `launch::substitute_paths`
adds the workspace pair of the container's mount (`/workspaces/app` → the project root) to the
configuration's `source_map`; `session.rs` hands them to gdb as `-iex "set substitute-path …"`
arguments, before it reads the program. **Verified** with a throwaway Debian container: the build
step ran in it (hostname), QEMU ran here, and a firmware whose debug information named
`/workspaces/proj` resolved its source, breakpoints and frames. **Not verified:** a cross compiler
inside the container.

*Agents.* `agent.rs` gives agents `debug_start`, `debug_attach`, `debug_restart`, `debug_evaluate`,
`debug_control` and `debug_breakpoints` beside the read-only `debug_state`. They share the session
helpers of the routes (`launch::plan_config`/`plan_attach` + `session::start`, `restart`, `control`,
`run_to`, `stop`, `evaluate_logged`, the breakpoint setters), act on the project
named by `projectId` (default: the caller's; **not** confined with `McpCtx::project_for` like every
other tool) and are `mutating`. The owner decided on 2026-10-02 that agents get all of it
with no opt-in, and that a Codex session is not refused by Workbench either: its own sandbox and
approvals decide. What is left is what the user's own tools provide: (1) the tools are `mutating`, so the
agent's own permission prompt and the Activity view apply; (2) the planner refuses a pre-launch run
that deploys or reaches another host, for every caller; (3) an agent's `repl` evaluation is echoed
into the console as `> expr   (agent)`; (4) the REST routes still refuse in-process callers;
(5) `debug_attach` refuses pid 1 and Workbench's own. This is a path for text an agent wrote, or read
in a repository, to run code as the user: a start runs the build step, the debug server and the
adapter, and gdb evaluates expressions (`$_shell("…")`, `call`, `python`), all outside the sandbox a
CLI such as Codex keeps its own commands in. `run_start` refuses a sandboxed session
(`Terminals::sandboxed_agent`); the debug tools deliberately do not. **Verified:** the fake adapter
(start, the stop it answers with, evaluate against the user's own evaluation, the console echo,
rerun, attach, refusals).

*Trust.* A server's command comes from config.toml or a preset, like an adapter's. A repository's
`[debug.remote]` supplies arguments and gdb commands (`server_args`, `init`, `reset`, `stop_at`,
`connect`): like `pre_launch` they run when the user starts the configuration, and the Start view
(tooltip, `LaunchConfigView.remote`) shows the server's command line and the commands first.
`connect` is one gdb line (gdb's own `| command` pipe syntax included). `source_map` and `svd` are
paths and text, never run. Agents have their own tools for sessions (`agent.rs`); the routes added for
the Peripherals tab are refused to them, and every write route still refuses in-process callers.

**Breakpoints** (`breakpoints.rs`) persist in `data_dir/debug/<project>.json` (0600):
line breakpoints (`id`, project-relative `path`, `line`, `enabled`, `condition`,
`hitCondition`, `logMessage`; one per line, 300 per file, 2000 per project), function
breakpoints, enabled exception filters per adapter id (absent: the adapter's defaults),
watches, `muted`, the last configuration started. A change sends `setBreakpoints` for that
file to every configured live session (an emptied file is sent empty once). Only enabled
ones are sent, only what the adapter's capabilities allow (a logpoint an adapter cannot do
is left out and reported unverified). Verification, per session from the answers and
`breakpoint` events (adapter ids map back to ours), is merged for the UI: verified when a
live session verified it, unverified with the adapter's message when sessions run and
none did, no status without a session. Exception filters an adapter announced are
remembered (per server run) so the Breakpoints view offers them.

**REST** under `/api/projects/{pid}/debug/`: `GET adapters`, `servers` (the debug servers with
their availability), `configs`, `processes` (this
user's processes from `/proc`, newest first, with `ptraceScope` and a hint); `GET|POST
sessions` (`{config, stopOnEntry?, pid?}`: an attach configuration that names no target —
no `pid`, no `connect`/`listen`/`target`/`waitFor`/… in `extra`, no program name for
lldb-dap/CodeLLDB — answers `400 pid_required`, and `pid` is the process the user picked;
Rerun reattaches to the same one), `POST sessions/attach {pid, adapter?, language?,
program?}`, `GET|DELETE sessions/{sid}`, `POST sessions/{sid}/stop|restart`, `POST
sessions/{sid}/control {action: continue|pause|next|stepIn|stepOut, threadId?}`, `POST
sessions/{sid}/run-to {path, line, threadId?}`, `GET sessions/{sid}/threads`,
`stack?threadId=&start=&levels=` (sources as `{path, inProject, name, sourceReference}`),
`scopes?frameId=`, `variables?ref=&start=&count=&filter=`, `source?ref=`,
`file?path=` (a file outside the project: only absolute paths the session's frames or
output named, a per-session allow-set; regular text files up to 5 MB, read in the dev
container when the adapter runs there; never Workbench's config or data directories,
config.toml's and the overlay's secret files, `~/.ssh`, `~/.gnupg` and similar credential
stores; devices only — agents read sessions through `debug_state`), `output?after=&limit=`; `POST sessions/{sid}/evaluate {expression, frameId?, context:
watch|repl|hover|clipboard}` (a `repl` evaluation is echoed into the console),
`set-variable {variablesReference, name, value}`, `completions {text, column, frameId?}`;
`GET servers` (the debug servers and whether each is installed), `GET sessions/{sid}/svd`, `GET
sessions/{sid}/svd/{peripheral}?read=&registers=`, `PUT sessions/{sid}/svd/{peripheral}/{register}
{value, field?}` (the register map, `409` unless suspended for reads and writes, `404` for a name the
SVD lacks, `422` for an SVD that cannot be read);
`GET breakpoints`, `PUT breakpoints/file {path, breakpoints}`, `PUT breakpoints/functions`,
`PUT breakpoints/exceptions {adapter, filters}`, `PUT breakpoints/mute {muted}`, `POST
breakpoints/clear`, `PUT watches {expressions}`. Adapter failures answer `422
debugger_error` with the adapter's message; a missing or unavailable adapter
`not_configured`; an ended session `409`.

**Events** (with `projectId`): `debug.session` (`SessionInfo`; `{id, projectId, removed:
true}` when forgotten), `debug.output {sessionId, lines}` (a flood sends 500 lines and the
UI fetches the rest by sequence), `debug.breakpoints` (the whole breakpoints view: lines,
functions, exception filters, muted, watches).

**UI.** Tool window `debug` (bottom, order 25): session tabs and the launch configuration
picker with Debug and Attach buttons on top; one row with the view tabs (*Threads &
Variables* — *Start* without a session —, *Console*, *Breakpoints*) and the session
toolbar (Rerun, Resume/Pause, Stop, Step Over/Into/Out, Run to Cursor, View Breakpoints,
Mute, Ask agent about this stop, the program's terminal, the state). Frames: thread
picker, stack (the first frame in the project within 15 is selected; a click opens its
source). Variables: an evaluate field (Enter evaluates, Ctrl+Shift+Enter adds a watch),
watches on top (evaluated per stop and frame), scopes (locals and arguments open; lazy
children; arrays over 200 elements in pages of 100; values changed since the last stop
highlighted; double-click sets a value when the adapter can; copy, add to watches).
Console: output by category, a REPL (gdb takes its own commands) with Tab completions and
history. Breakpoints: by file with enable boxes and edit/remove, function breakpoints,
exception filters, mute, remove all. Start: the configurations grouped (explicit, Cargo,
CMake, Python, Go) with their problems, Attach, and the adapters with availability and
install hints. A top-bar chip shows the current project's live session with Stop.
Dialogs: breakpoint properties (enabled, condition, hit count, log message); pickers in
the palette's look: *Debug…* (configurations) and *Attach to Process…* (substring filter,
ptrace explanation; opened for a launch configuration after `pid_required`, it attaches
that configuration to the process picked). Panel `debug.source` (`{projectId, sessionId,
path | sourceReference, name?, line?, column?, t?}`; id `debug.source:<projectId>:<path>`,
or `debug.source:<projectId>:<sessionId>:ref<n>`): a read-only Monaco view of a frame's
source outside the project (`file?path=`) or of source only the debugger has
(`source?ref=`, preferred whenever a frame has a `sourceReference`, as DAP says), with the
execution point and the selected frame; its models are `inmemory://debug-source/<sid>/…`
(never `file:`), hovering evaluates in its session. Frames and stops open it for every
frame that is not a project file. Editor (through Monaco's global hooks, see "Editor models"; Monaco is
hooked once it has loaded): the glyph margin (turned on in the files slice's editor)
carries breakpoints — red dot, dotted when conditional, amber log point, hollow grey
disabled, hollow red when a live session could not place it, grey when muted —, the
execution point (arrow and line) and a selected outer frame; a click toggles, Ctrl+click
enables/disables, Shift+click adds a log point, right-click opens the menu (edit, disable,
remove, conditional/log point, run to cursor, view breakpoints); a hover dot previews a new
breakpoint; breakpoints follow edits (decorations tracked, saved 0.7 s later); hovering an
identifier or member chain while suspended evaluates it (`hover` context, no calls).
A stop brings its source to the front and shows the tool window (not on a phone, whose
shell has no editor tab: no toast per stop there). The frame it shows: after a step or at a
breakpoint the top one when it has source (a step into a library shows the library); after
a pause, a signal or an exception the first project frame within 15. "Ask agent about this
stop" pastes the stop, the stack, the selected frame's variables and recent output into
an agent session (not submitted). Remote targets: the Start view marks their configurations
with a chip icon, shows what a configuration will run in its tooltip (`remoteLines`: the server's
command line, where gdb connects, the commands in order) and lists the debug servers under
*Debug servers (embedded targets)* next to the adapters; the header row shows the active
session's `server · target`, the console shows the server's lines in italics (`c-server`), its
REPL placeholder suggests `monitor` commands, and a halt at the reset vector reads *Paused (at the
reset vector)*.

| Command | Shortcut |
|---|---|
| Debug (the picked or last configuration; with neither, the Debug… picker) | Shift+F9 |
| Debug… (picker) | Alt+Shift+F9 |
| Attach to Process… | Ctrl+Alt+F5 |
| Resume Program | F9 |
| Step Over / Step Into / Step Out | F8 / F7 / Shift+F8 |
| Run to Cursor | Alt+F9 |
| Stop Debugging | Ctrl+F2 |
| Toggle Line Breakpoint | Ctrl+F8 |
| View Breakpoints (on a breakpoint line in the editor: edit it) | Ctrl+Shift+F8 |
| Show Debug | Alt+5 |
| Pause Program, Rerun, Mute Breakpoints, Ask Agent About This Stop, Debug *config* | — |

F9, F8, F7, Shift+F8 and Ctrl+F2 are taken in the capture phase while the current
project has a live session (Monaco binds F8, Shift+F8 and Ctrl+F2 itself); terminals keep
every key. Ctrl+F8, Alt+F9 and Ctrl+Shift+F8 are editor actions (they need the caret);
the palette commands act on the last focused editor.

**MCP** `debug_state` (read-only; for a remote target it adds `remote {server, target}`, and with
`registers: true` the CPU registers of the frame, 64 values: what a HardFault needs; the
debug server's output is part of the console tail): per session of the project (or `sessionId`) its
configuration, adapter, state, error, exit code, and when stopped the reason, threads,
the stack of the stopped thread (`#i function at file:line`, 30 frames), the locals of a
frame (`frame`, default 0; scopes marked expensive, registers, globals and statics left
out; 60 values of up to 300 characters; secret values masked) and the console's tail (the
newest 4000 characters of the last 40 entries). It only sends
`stackTrace`, `scopes` and `variables`. The tools of `agent.rs` act: the
session is `sessionId` or the project's only live one (`409` without one, `400` naming them when
there are several); `continue`, the steps and `runTo` wait up to `waitSeconds` (15, ≤300) for a stop
and answer with the `debug_state` report plus `settled`; `stop` ends it (a launched program is
terminated, an attach or microcontroller detached).

**Verified** (Linux, GDB 17.1, debugpy 1.8.22 on Python 3.14): unit tests (framing,
correlation, timeouts, adapter config, breakpoint store and DAP mapping, Cargo/CMake/
Python/Go derivation, cargo JSON parsing, path mapping, process list); integration tests
against a fake adapter (`fake_dap.py`: launch deferred like gdb's, breakpoints and
verification, stepping, run to cursor, evaluate/set variable/completions, console,
`runInTerminal`, `startDebugging`, stop, pre-launch success and failure, MCP, agent
refusal, shutdown, evaluation stops); real sessions through the REST API and the browser:
a C program built by a pre-launch run configuration (breakpoints, conditional
breakpoint, log point, step over/out, set value, watches, console REPL and completions,
exit code, pause of a running program, stop), a Rust binary through the derived Cargo
configuration (pretty-printed `String`/`Vec`), a Python script through debugpy with the
program in its own terminal, attach (refused under ptrace_scope 1 with the explanation;
allowed with `PR_SET_PTRACER`; detach leaves it running), the fake adapter in a real dev
container. Review fixes (phase-3 review): integration tests for adapters started outside
the project (a `python3 -m` adapter with the project shadowing `json`, `socket`, `debugpy`;
launch and attach), secrets absent from every REST and MCP answer, Stop vs. an adapter
crash, pruning events, `pid_required` and Rerun of such an attach, child sessions over a
connection to the parent's adapter, the `file?path=` allow-set; the oldest-tag rule in
`client`; with real debugpy (`WORKBENCH_TEST_DEBUGPY=<PYTHONPATH dir>` enables
`real_debugpy_debugs_subprocesses`): a subprocess's breakpoint hits in a child session,
and stopping the parent ends the child and its process; in the browser (both themes):
Step Into a C function compiled from a file outside the project (the `debug.source` view
with the execution point), a debugpy `sourceReference` frame, a Python subprocess child
session, Shift+F9 opening the picker, an attach configuration asking for its process,
*Stopped*/*Detached* labels, pruned tabs leaving, no toasts on the phone. **Not verified:**
lldb-dap, CodeLLDB and delve (not installed here: presets and dialects only), a real
debugger inside a dev container, child sessions of a TCP adapter (js-debug style: the code
path is the one the fake adapter's loopback child uses), the phone (no mobile tab:
debugging is desktop-only).

**Verified (embedded targets)** (Linux; GDB 17.1, QEMU 10.2.1, arm-none-eabi-gcc 14.2.1, OpenOCD
0.12.0, unpacked from Ubuntu's packages into `~/.cache/workbench-tools/embedded`, nothing
installed): unit tests (config parsing and merging, server presets and ports, the ELF header, the
choice of GDB, port allocation and the listener probe — a client socket is not a listener, an
IPv6-only listener is found —, remote plans and their mistakes, the `target` argument); integration
tests against the fake adapter and a fake server (`fake_server.py`: delayed, failing, dying,
SIGTERM-proof; it notes any client that connects): the whole sequence in order with the connecting
stop held back until the download has finished (polled during a slow `load`, and in the order of
the emitted events), `stop_at` variants and an unknown location, a failing command, a server that
fails before it listens or never does, one that dies under a live session, one that ignores
SIGTERM, a stub that already runs, every configuration mistake answered before anything starts,
agents refused; with real tools (`WORKBENCH_TEST_EMBEDDED=<dir>` or PATH; skipped without them): a
Cortex-M3 firmware built by the pre-launch step and run on QEMU's `lm3s6965evb` through
gdb-multiarch — stop at `main`, a breakpoint verified before the connection, `.data` initialised by
the firmware's own startup code, the stack, arguments and registers (`pc` `<fib+8>`), step, pause
of a free-running core, `monitor info registers` in the console, Stop and the port closing — once
with the image downloaded and the target reset twice; a host program through a real `gdbserver
--once` with native gdb (the readiness probe leaves its one connection to gdb); OpenOCD 0.12.0
started for real by the preset against a configuration without a probe (its three ports taken from
`{port}`, `{port2}`, `{port3}`; `Error: unable to find a matching CMSIS-DAP device` as the
failure); a live QEMU session of a scratch instance whose Workbench was SIGKILLed (QEMU and gdb gone
within 0.25 s) and one that got SIGTERM (nothing left either). In headless Chrome, both themes: the Start view, the QEMU session (the source with the
execution point and the breakpoint, frames, the Registers scope, the header chip, the console with
the server's italic lines), the OpenOCD failure. vitest: the tooltip and subtitle texts, the chip,
the halt label. **Not verified:** any real probe — OpenOCD (a chip behind it), J-Link GDB Server,
pyOCD and `st-util` were never run against hardware, so their presets' default commands follow
their documentation; `load` through a real flash driver; the vendor GDBs (Arm GNU Toolchain,
Espressif, RISC-V) beyond the version and Python probe; Windows (type-checked, not run); a real
SWO or RTT stream; attach on an extended-remote stub (Black Magic Probe); a cross toolchain inside a
dev container. RTOS-aware thread names are whatever the server gives gdb.

### Version control: interactive rebase, line staging, changelists, shelf, bisect (git)

`server/src/git/{lines,rebase_i,changelists,shelf,bisect}.rs` and
`web/src/features/git/**`. Everything runs on the host's git CLI, like the rest of the
slice; every mutation takes the repository write lock and emits `git.changed`.

**Line staging** (`lines.rs`). `GitFileDiff` gains `canSelectLines` and `lines:
[{hunk, kind: 'add'|'del', line, at}]` (`line` on its own side; `at` = the modified-side
line a deletion shows at; empty above 50,000 changed lines). `POST
…/git/{stage,unstage,discard}-lines {path, fingerprint, lines: [{kind, line}]}` re-runs the
diff (`working` for stage/discard, `staged` for unstage), refuses a changed fingerprint
(409) or a line that is not a change (409), and builds a minimal patch from the parsed
hunks: forward (stage) keeps selected changes, turns unselected deletions into context
and leaves unselected additions out; reverse (unstage, roll back; applied with `-R`)
does the mirror image. Positions are exact on the side the patch applies to and
shifted by the emitted hunks' delta on the other; `-N,0` hunks follow git's convention.
A line without a final newline stays last on its side: when turning a change into
context would put lines after it, the change is kept and a copy with a newline is
emitted (the smallest valid patch). Lines are raw bytes (CRLF and any encoding
round-trip). A working tree git checks out with CRLF over an LF index (`core.autocrlf`,
`text`/`eol=crlf` attributes): git's diffs already show it with LF, so the staging patches
are LF and `git apply` writes CRLF back when rolling back. On every OS Workbench follows git
for any file git reads with LF although it has CRLF on disk: the working-tree side
(`modified`, a conflict's `merged`) is shown with LF and a conflict resolved with edited
text is written back with CRLF (`eol.rs` reads `git ls-files --eol` and `core.autocrlf`,
only for a file with a CRLF in it: an LF file costs no git call). Besides the checkouts
above, that is a file saved with CRLF over an LF index under `text`, `text=auto` or
`core.autocrlf=input`, and CRLF committed as is under a `text` or `eol` attribute (git shows
every line changed until it is renormalized). Files git does not convert (`-text`, CRLF
committed as is under the automatic conversions, no conversion configured) keep their
bytes. Part of an untracked file becomes a `new file` patch; an intent-to-add
entry gets a modification patch; renames patch the new path; every line of a new/deleted
file becomes the file-level operation; partial roll back of a deleted file and partial
unstage of a staged deletion are refused. Binary, LFS, symlink, submodule and conflicted diffs offer no lines.

**Partial commit** (CLion's line checkboxes). `POST …/git/commit` takes `partial: [{path,
fingerprint, lines}]` next to `paths`: lines of the HEAD → working tree diff (`compare`
mode, `base=HEAD`, empty `head`). The commit is built in a temporary index holding HEAD
(whole files added, selected lines applied with `git apply --cached`), committed with
`GIT_INDEX_FILE` pointing at it (hooks see that index), and the real index then takes
the committed version of those paths (`git reset -q HEAD -- …`), so what was not
selected stays as unstaged changes and other staged files stay out. Refused during a
merge and for the first commit. A rebase stopped at an `edit` step accepts commits
(amend or new ones). A renamed file (the diff has `oldPath`) is first renamed in the
temporary index (HEAD's blob and mode of the old name under the new one), then its lines
are applied, so part of a rename commits as a rename.

**Interactive rebase** (`rebase_i.rs`). `GET …/git/rebase/plan?from=<commit>|onto=<ref>` →
`{head, branch, base, root, onto, commits (oldest first: sha, subject, message, author,
time, pushed), skipped, dirty, merges, pushedRef, rewritesAll, state}`; `pushed` = on any
remote-tracking branch (the upstream or another one: a branch that tracks `origin/main` but
was pushed as `origin/topic` counts, like Undo Commit's check); `pushedRef` names the remote
branch holding the newest pushed commit (the upstream when it does). Onto a branch the
commits are listed like git's todo generator does (`--right-only --cherry-mark
<base>...HEAD`): commits already on the target as a cherry-pick (patch-equivalent, not
empty) go to `skipped` (git leaves them out, so they disappear from the branch; shown
struck through under the list) instead of `commits`. The commits the run rewrites start at
the first entry that is not an in-place `pick`, or earlier at the kept commit a
squash/fixup melds into (it is amended although its own entry is an unchanged `pick`);
pushed ones among them, plus pushed skipped commits, need `confirmPushed`.
`POST …/git/rebase/interactive {from|onto, head, entries: [{sha, action, message?}],
autostash, confirmPushed, opId?}` → `202 {opId}`. Refused: HEAD
moved (409), a merge in the range (flattening), a dirty tree without autostash
(`409 dirty_tree`), rewriting pushed commits without `confirmPushed` (`409 pushed`),
anything but a clean state, an edited plan that is not the planned set, a squash/fixup
without a kept commit above it, an empty reword. It runs as a git op (`git.op`, op
`rebase`, the write lock held) with `GIT_SEQUENCE_EDITOR` = `workbench git-editor todo
<staging>` and `GIT_EDITOR` = `workbench git-editor message <git dir>` (a new CLI
subcommand, `main.rs` → `git::cli_git_editor`): the todo helper checks that git's todo
lists exactly the planned commits (else the rebase stops before anything happens),
copies the messages into `<git dir>/rebase-merge/workbench/` (they live exactly as long
as the rebase) and writes our todo; the message helper finds the step in
`rebase-merge/done` (a `reword`, or the last step of a chain containing a `squash`) and
writes the prepared message, or leaves git's. The run uses a `core.commentChar` no line
of any message starts with, so `#123` lines survive. The staging folder
(`data_dir/git/rebase/<pid>-<rand>/`) is removed when the op ends. Stops (`edit`,
conflicts) end the op with `stopped: true` (and `conflicts`), and use the existing
Continue / Skip / Abort; `continue` keeps using the message helper while such a rebase
runs (a reword that stopped on a conflict still gets its message). `GitStatus.stateDetail`
gains `interactive`, `edit` (stopped at an `edit` step) and `stopped` (sha).

**Changelists** (`changelists.rs`). `data_dir/git/changelists/<pid>.json` `{version, active,
lists: [{id, name, comment, created}], files: {path: listId}, seen: {path: {base, away}}}`,
keyed by project-relative path. Reconciled with the status on every `GET …/git/status`
and changelist read: changed tracked files without a list join the active one (new
changes go to the active list), unknown ids fall back to the active list; a missing or
corrupt file starts over. Untracked and ignored files are not in lists. A file whose
change leaves the working tree (stash, shelve, an autostash during Update Project or a
rebase stopped at `edit`) keeps its entry, marked `away` (not on a truncated status): when
the change comes back and HEAD still has the version it was made against (`base`, the
status's `hH` blob), it returns to its list; when HEAD's version changed meanwhile (the
file was committed, e.g. from a terminal) it is a new change and joins the active list.
Entries away longer than 14 days (or beyond 5,000, oldest first) are pruned; a rollback
in Workbench (`POST …/git/discard`) forgets the files at once. Routes: `GET|POST
…/git/changelists` (create `{name,
comment, active, paths}`; names unique case-insensitively, 409), `PATCH|DELETE
…/git/changelists/{id}` (rename, comment, `active: true`; deleting moves the files to the
active list, the last list stays), `POST …/git/changelists/move {paths, to}`. Event
`git.changelists {}`.

**Shelf** (`shelf.rs`). `data_dir/git/shelf/<pid>/<id>/meta.json` `{id, name, created, base,
branch, files: [{path, oldPath?, status, binary, patch, changelist?}], viewCommit?}` and one
`git diff --binary --full-index` patch per file under `files/`. Shelving builds the patch
in a temporary index (HEAD + the files' working-tree state, untracked files included,
renames paired), writes the shelf (staged under a dot folder, then renamed), checks that
the patch reverse-applies to the working tree, and only then rolls the files back
(`restore` from HEAD, or remove what HEAD lacks); `keep` saves a copy only. `GET
…/git/shelf` lists them (newest first), `GET …/git/shelf/{id}` adds `viewCommit` (a
dangling commit of the base + the shelved changes, rebuilt when gone, for the `commit`
diff panels), `POST …/git/shelf {name, paths|changelist, keep}`, `PATCH`/`DELETE
…/git/shelf/{id}` (rename, delete), `POST …/git/shelf/{id}/unshelve {paths?, remove,
changelist?}` → `{ok, conflicts, message, applied, conflicted, removed}` (shelving records
each file's changelist; without `changelist` unshelved files go back to that list when it
still exists, else wherever the changelists put them): `git apply
--3way`; modifications come back unstaged, new files and renames staged (like `git stash
apply`); conflicts leave unmerged entries for the conflict panel and keep the shelf; local
changes in the way answer 409. Event `git.shelf {}`.

**Bisect** (`bisect.rs`). `GET …/git/bisect` → `{active, termGood, termBad, bad, good, skipped,
current, start, remaining, steps, result, candidates, log}` (refs, `BISECT_*`,
`git rev-list --bisect-vars`; `result` from the log's `first bad commit`, both git
spellings). `POST …/git/bisect/start {bad?, good: [..]}` (good commits must be ancestors
of bad; a dirty tree in the way is reported as such), `…/bisect/mark {verdict:
good|bad|skip, rev?}` (custom terms honored), `…/bisect/reset`. No `bisect run`: nothing
executes by itself.

**Also**: `POST …/git/undo-commit {sha}` (CLion's Undo Commit: `reset --soft HEAD~1` for an
unpublished, non-merge, non-root HEAD; returns its message), `GET …/git/log?path=&lines=a,b`
(`git log -L`, "Show History for Selection"; `gitlog` panel params gain `lines`). With
`worktreeLines=true` the lines are working-tree line numbers (what an editor selection
has): they are mapped onto the logged revision's version through the revision → working
tree diff (`-U0`; a line in a replaced block maps to the old block, a line in an added
block to the old lines around it; 400 when every selected line is uncommitted), and a
file renamed since is logged under its old name. The editor action sends it (panel param
`worktreeLines`).

**Helpers and git's refusals.** `GIT_ASKPASS` for remote ops comes from
`util::os::helper::askpass_env` (`GitState.askpass` holds the environment): on Unix the
`data_dir/git-askpass` wrapper script as before; on Windows the absolute `workbench.exe`
itself with `WORKBENCH_HELPER=askpass`, also as ssh's `SSH_ASKPASS` with
`SSH_ASKPASS_REQUIRE=force`, so a passphrase or unknown host key fails the op at once
(remote ops start without a console), and `GCM_INTERACTIVE=never`, so Git Credential
Manager, which git asks first, never opens a sign-in window. For the GitLab host askpass
answers for, remote ops empty git's credential helper list on every OS, so Credential Manager
is neither asked for it nor handed Workbench's token (Security model, "Git credentials").
`main.rs` answers such a call before clap parses
anything: the variable set and a single argument that is not a subcommand or an option
(`askpass_prompt`), so hooks and the rebase editor, which inherit the variable, still run
their commands. `GIT_EDITOR`/`GIT_SEQUENCE_EDITOR` quote their paths for sh with `/`
separators (`rebase_i::sh_path`; Git for Windows runs them with its sh). On Windows
(`os::fs::FOREIGN_OWNERS`) a repository git refuses for its owner (`safe.directory`,
"detected dubious ownership") answers `403 unsafe_repository` with git's message verbatim
(it names the owners and the command that trusts the folder) instead of `not_a_repo`.
The check is core's `util::git::refuses`, which the other readers of a checkout share:
`util::git`'s `try_` queries say why git gave no answer (`Failure`: not installed, timed
out, refused, git's message, or a working folder that is gone, which is not a missing git
although the spawn fails with `NotFound`). `From<Failure> for ApiError` answers a missing
git, a timeout and a refusal as this slice does (`not_configured`, `timeout`,
`403 unsafe_repository`); every other failure, a folder that is no repository among them
(this slice's `404 not_a_repo`), is `422 git_error` with git's message. So a project summary
warns about a refused folder with the command that trusts it
(`util::git::refused_warning`), a deploy reports git's failure instead of "no commits", and
the forge pollers and CI summaries (`…_logged`) still leave the branch out but log a
refusal, a missing git or a timeout once per folder instead of dropping it silently. The UI
keeps the message's line breaks (`ErrorBox`), copies git's `git config --global --add
safe.directory …` line (`trustCommand`, through `@/ui`'s `copyText`, which falls back to
`execCommand` on plain HTTP), and the status bar shows "Untrusted repository" where the
branch would be.
Remote ops that fail because ssh would have had to ask (an unknown host key, a key with a
passphrase: `Permission denied (publickey)`) get a hint for doing that once in a terminal or
loading the key into an agent; a changed host key gets a warning to check its fingerprint
first, and a revoked one a warning not to trust it again (`remote::explain_failure`).

**UI.** Commit tool window: tabs **Changes / Stash / Shelf**; Changes groups by the
staging area (as before) or by **changelists** (toolbar ▸ Group by), with a checkbox per
file and list for what the commit includes (default: the active list; a partly included
file shows an indeterminate box and "partial"), drag files between lists, list and file
menus (set active, commit changelist, shelve, move to…, new/edit/delete). The diff panel:
select lines (editor selection or the Monaco context menu: Stage / Unstage / Rollback
Selected Lines), a line-checkbox mode in the glyph margins (Shift+click toggles the whole
change; forces side-by-side), and in the HEAD → working tree diff opened from the
changelist view the checkboxes choose the lines to commit (a compact "3/4 lines" badge,
Include / Exclude All). The diff toolbar wraps onto a second row in a narrow split.
Interactive rebase dialog (log ▸ Interactively Rebase from Here… / Edit Commit Message… /
Drop Commit…, branch menus ▸ Interactively Rebase 'x' onto 'y'…, palette): rows oldest
first, action select and P/R/E/S/F/D keys, drag or Alt+↑/↓ to reorder, inline messages
(one editor per squash chain, on its last squash row: git's combined message derived from
the current rows until the user edits it, then kept and flagged when the chain's commits
change, with "Use the Combined Message"; only that row sends a message), pushed markers,
skipped (already applied) commits, typed confirmation (the branch name) before rewriting
pushed commits, autostash. The op card of a stopped rebase
offers Continue / Abort (or Resolve Conflicts). Bisect: log menu ▸ Start Bisect: This Is
Bad/Good…, a banner (Commit window, log, phone) with progress, the commit under test,
Good / Bad / Skip / Reset and the result, and log markers (bad, good, skip, testing,
first bad; commits outside the range dimmed). Undo Commit… on HEAD in the log, Compare
with Branch… (file menus, diff toolbar), and **Git: Show History for Selection** in every
file editor's context menu (a global Monaco hook on `file:///<projectId>/…` models).
Palette: Shelve Changes…, Unshelve Changes…, New Changelist…, Interactively Rebase onto
Branch…, Undo Last Commit…, Bisect: Start… / Mark Good / Mark Bad / Skip / Reset. No new
shortcuts.

**MCP.** `workbench_changelists` (read-only: lists with their files, shelves with their
files). Nothing that stages, commits, shelves, rebases or bisects is exposed. The git tools
now resolve the project with `McpCtx::project_for` (a session names only its own project).

**Verified**: unit tests (patch building: forward/reverse, adjacent changes, zero-count
hunks, no newline at EOF both ways, CRLF bytes, new files, path quoting; todo generation,
chains, pushed counts incl. squash/fixup into a pushed commit, comment characters; the
editor helper; changelist reconcile, away/return/commit-meanwhile, expiry, cap and repair;
working-tree → revision line mapping; shelf listing and splitting; bisect parsing) and
integration tests on
throwaway repositories (line staging including CRLF/autocrlf, untracked, intent-to-add,
deleted and renamed files, stale fingerprints; partial commit; undo commit; real
interactive rebases through the helper: reword/squash/fixup/drop/reorder, edit stop +
amend + continue, conflict stop + continue keeping the reword, pushed/dirty/moved/merge
guards, pushed on another remote branch, fixup into a pushed commit, onto a branch with a
cherry-picked and an empty commit, autostash; partial commit of a renamed file; shelf
round trips with text, binary, new, deleted and renamed files,
partial unshelve, keep, 3-way conflicts, local changes in the way; bisect to the first
bad commit; `log -L` incl. working-tree lines and a staged rename; changelists over the
REST routes and MCP incl. stash/pop, a commit from a terminal, rollback and unshelving
into the recorded list). In the browser (both
themes, a depth-20 clone and a synthetic repo): line checkboxes and staging, a partial
commit end to end, the changelist view, a real interactive rebase with a conflict stop,
bisect to the result, shelve/unshelve, Show History for Selection, Compare with Branch,
Undo Commit, the phone banner. Not verified: huge repositories (plans cap at 1,000
commits, shelves at 10,000 files).

### Confluence authoring and Jira boards (atlassian)

`server/src/atlassian/{comments,files,pages,agile}.rs` and `web/src/features/atlassian/**`.
The aim is that the owner never needs Confluence in a browser: comment, attach, mention,
link, label, move, copy and delete from Workbench. Jira boards are general-purpose and
verified only against a mock server.

**Inline comments** (`comments.rs`, v2). A comment is anchored by
`inlineCommentProperties {textSelection, textSelectionMatchCount, textSelectionMatchIndex}`
(zero-based index; count > index). Confluence matches the selection against the rendered
page, so the server counts non-overlapping occurrences in the text of the same sanitized
`view` HTML the UI shows (`html::text_content`, `html::occurrences`); the UI counts in its
DOM (`confluence/selection.ts`) and sends both numbers. A different count means the UI shows
an older version: 409, nothing posted. A selection must stay inside one block (paragraph,
list item, cell, heading), never in code, have no line break and at most 1000 characters;
an ambiguous one (several occurrences, no index) is refused. Resolve / reopen and edits are
`PUT …/{inline|footer}-comments/{id}` with version + 1 and the body (the current one when only
the state changes); edits carry the version they started from (409 when it moved). Dangling
comments cannot be resolved (Confluence refuses). Deletes remove the thread.
`CommentOut` adds `markdown` (the body as markdown, mentions as `[@Name](mention:<accountId>)`),
`editLossy` and `resolvedBy`/`resolvedAt`. `comment_md.rs` writes that markdown to be parsed
again: text is escaped (`src/*.rs`, `__init__`, a paragraph starting `1. ` stay literal), `<br/>`
is a hard break (`\` at the end of the line), task lists are `- [ ]` items. `editLossy` is decided
by the round trip: `markdown::to_storage(markdown)` is compared with the original after
normalizing what carries no meaning (`local-id` and other ids, whitespace, `b`/`strong`, a `p`
inside a list item or not, table column widths); any other difference (macros, page links,
colours, a table without a header row…) is flagged in the UI. `markdown::to_storage` turns `mention:` links into
`<ac:link><ri:user ri:account-id=…/></ac:link>`, so agents and the comment composer can mention.
`GET …/comments?replies=false` skips the per-thread reply requests (the page view colours
highlights from it).

**Attachments** (`files.rs`). List: v2 `pages/{id}/attachments` (newest first, 500 cap,
trashed ones hidden), each with Workbench's proxy URL. Upload:
`POST /api/confluence/pages/{id}/attachments?name=&comment=&replace=` with the raw file as
the body, streamed browser → Workbench → Confluence as v1 multipart
(`POST|PUT /wiki/rest/api/content/{id}/child/attachment`, `X-Atlassian-Token: no-check`,
`minorEdit=true`): `Content-Length` is required (411), 100 MB cap (413 before anything is
sent), the stream refuses more bytes than announced, a 15-minute timeout, no retry on 429.
An existing name answers 409 `exists` unless `replace` (a new version through `PUT`). Delete:
v2 `DELETE /attachments/{id}` (to the trash). Downloads use the existing proxy
(`?download=1` forces a download).

**Page operations** (`pages.rs`). Labels: v1 `POST content/{id}/label` (lowercased; no
spaces or `!#&()*,.:;<>?@[]^`, checked before sending), `DELETE content/{id}/label?name=`.
Move: v1 `PUT content/{id}/move/{before|after|append}/{target}`; before/after a top-level
page is refused (Confluence's tree hides top-level pages). Copy: v1 `POST content/{id}/copy`
(destination `parent_page`, else the original's parent, or `space`; attachments and labels
optional; permissions, properties and custom content never). A top-level page (the space home)
has no parent to copy next to: without `parentId` or `spaceKey` the answer is a 400 naming the
page, and the Copy dialog asks for the page to put the copy under instead of offering "Next to the
original". Trash: v2 `DELETE pages/{id}`;
restore: v2 `PUT pages/{id}` with `status: current` on the trashed page (only the status
changes). Watching: v1 `user/watch/content/{id}` (GET/POST/DELETE). People:
v1 `search/user?cql=user.fullname ~ "…"` (names cached for rendering). `PageOut.users` gives the
names of the accounts a page mentions, for the editor's mention chips.

**Jira boards** (`agile.rs`, `/rest/agile/1.0`). Boards (paginated, 500 cap, by name or
project), a board's columns (configuration: column → status ids, WIP min/max) and quick
filters, sprints (`active,future,closed`; kanban boards have none: their 400 is "no
sprints"), issues of the board, of a sprint or of the backlog (`fields` = the search fields,
100 a page, 500 cap, optional JQL). Moving a card is a workflow transition:
`GET /api/jira/issues/{key}/transitions` lists them, the UI picks the one whose target status
is in the target column (a menu when several, a warning when none) and runs the existing
transition route, optimistically (rolled back on failure).

**Routes** (all under the existing prefixes):
`DELETE /api/confluence/pages/{id}` (trash), `POST …/pages/{id}/restore`,
`POST …/pages/{id}/inline-comments`, `PUT|DELETE /api/confluence/comments/{inline|footer}/{cid}`,
`GET|POST …/pages/{id}/attachments`, `DELETE /api/confluence/attachments/{att}`,
`GET|POST …/pages/{id}/labels`, `DELETE …/pages/{id}/labels/{name}`, `POST …/pages/{id}/move`
`{position, targetId}`, `POST …/pages/{id}/copy` `{title?, parentId?, spaceKey?, copyAttachments,
copyLabels}`, `GET|PUT …/pages/{id}/watch`, `GET /api/confluence/users?q=`;
`GET /api/jira/boards?name=&project=`, `GET /api/jira/boards/{id}`, `…/{id}/sprints?state=`,
`…/{id}/issues?sprintId=|backlog=true&jql=`, `GET /api/jira/issues/{key}/transitions`.

**Events.** No new types: `confluence.page {pageId, action}` gains the actions
`comment-updated`, `comment-resolved`, `comment-reopened`, `comment-deleted`,
`attachment-added`, `attachment-deleted`, `labels`, `moved`, `deleted`, `restored` (a copy is
`created`); `jira.issue` also refreshes board queries.

**UI.**
- Page view: highlights coloured by their comment (resolved ones plain, the active one
  stronger); selecting text shows **Comment** (or Ctrl+Alt+C, not while typing in a field),
  the passage stays highlighted (CSS Custom Highlight API) while the comment is written in the
  side pane.
- Side panes (one at a time, remembered): Comments (Page / Inline tabs; threads with reply,
  edit and delete of your own, resolve / reopen, "Show resolved", @mentions in the markdown
  composer) and Attachments (previews, upload by button or drop with progress and cancel,
  replace-as-new-version confirmation, download, move to trash). Both cover the page in a
  narrow panel (container queries).
- Comment drafts (`confluence/drafts.ts`, a zustand store mirrored to this tab's
  sessionStorage, 50 drafts, a week): the text of a new page comment, a reply, an edit or a new
  inline comment (with its anchor) lives there until posted or cancelled, so switching tabs,
  closing the pane or a failed refresh loses nothing; an inline comment left unsent shows as
  "Unsent inline comment" in the Inline tab and can still be posted (the server re-checks the
  anchor). An edit keeps the version it started from and saves against it: when the comment
  moved (seen on refresh, or the save's 409) the card shows their newer text above the editor
  with **Discard mine** / **Overwrite with mine** (a save against the version now shown).
- A refresh that fails while a page, its comments, its attachments or a Jira issue are on
  screen keeps them (and any edit) and shows "Could not refresh … Retry" above them; the error
  box replaces content only when nothing was loaded yet.
- Header: labels as chips (× removes, + adds). More menu: Move…, Copy…, Watch / Stop watching,
  Move to trash… (typed title; the toast offers Restore). Page tree context menu: Move up /
  Move down (among siblings), Move…, Copy…, Move to trash….
- Rich editor: `@name` → people → mention; `[[title` → pages → page link; Ctrl+K (the editor
  keeps the key, so the palette does not open) or the toolbar → a link dialog (page by title
  or a web address; the selection becomes the link text; edit / remove a link); paste, drop or
  the paperclip upload files to the page (clipboard images get `image-YYYYMMDD-HHMMSS.png`, a
  taken name gets `-1`, never replaced) and insert `<ac:image><ri:attachment …/></ac:image>` or an
  attachment link, with a placeholder chip while uploading. All of these are storage atoms kept
  byte for byte, so they survive edit round trips and render in view mode.
- Jira tool window: Issues | Boards tabs; the Boards tab lists boards (the project's
  `[links.jira]` project keys first) and opens panel **`jira.board`** `{boardId}`
  (id `jira.board:<boardId>`): sprint picker (active, future, closed, backlog, all), sprint goal
  and days left, quick filters as chips (combined with AND), a card filter, columns with WIP
  limits, statuses no column maps in "Other statuses", drag to transition. Palette command
  **Jira: boards**.
- Core addition: `api.upload(path, blob, query, onProgress, signal)` in `api/client.ts`
  (XMLHttpRequest, for upload progress; same device key and error mapping as `request`).

**MCP tools.** `confluence_add_inline_comment` (mutating; `selection`, `occurrence` 1-based,
count taken by the server), `confluence_upload_attachment` (mutating; a file inside the calling
session's project: relative or absolute inside the root, 50 MB; the answer includes the storage
markup to show it). Refused, checked both on the path as given and on the file it really is
once symlinks are followed (`docs/notes.txt -> ../.env`, a folder linked into `.git/`; the
canonical file is what is read): hidden files and folders, key and token names, and whatever
`files::Sensitive` withholds (its built-in credential names plus the project's `sensitive`
patterns, gitignore-style, so `secrets/` also covers `config/secrets/…`), `confluence_labels` (mutating: lists, adds,
removes), `jira_boards`, `jira_board_issues` (read: columns with their issues; `sprint` =
active | backlog | board | an id).

**Verified.** `mock_tests.rs` (the mock now models inline comments with anchoring, comment
versions, v1 multipart uploads, labels, move, copy, trash/restore, watching, people and Jira
Software boards/sprints/backlog/transitions): every write path above, the refusals (stale
counts, stale versions, bad labels, top-level siblings, oversized or unannounced uploads,
secrets through MCP, including symlinks to them and nested `sensitive` folders) and all five
tools; `comment_md.rs` tests the escaping, hard breaks, task lists, tables and what is flagged
lossy, and that comments written as markdown edit back to the same storage. In the browser against the mock: selecting and
commenting with a mention, resolving, editing, attachments (upload, new version, delete),
the editor (mention, `[[`, Ctrl+K, pasted image, save → the storage the mock received),
labels, move, copy, trash and restore, the board (drag-transition, quick filter, backlog), both
themes; after the review: an edit racing another device's save (conflict shown, a stale save
refused, overwrite and discard), an edit racing a Confluence-side change (409), drafts kept
across tab switches, closing the pane and a site that stopped answering (stale notices, no
error box), an unsent inline comment posted after reopening the pane, Copy… of the space home
(asks for a parent, copies under it), and a comment with globs, `__init__`, `1. `, a hard break
and a task list saved back unchanged. Against a real Confluence Cloud site, GET only: inline and footer comments (dozens of detached
inline comments on one page), attachments with previews, labels, watching, people search,
the editor on a page with 26 page links, and Jira reported as not configured.
**Not verified live** (no writes to the real site): the exact match counting Confluence
applies to `textSelection` (documented only loosely by Atlassian; mismatches surface as
Confluence's 400), whether `PUT inline-comments` needs the body to change state, v2 restore
and v1 copy, all Jira Software calls. Not built: ranking cards within a column, estimates on
cards, footer-comment resolution (the v2 API has no field for it).

### Phone app and push, service install (platform)

`server/src/platform/push/**`, `server/src/platform/service.rs` (`service_windows.rs` and
`src/bin/workbenchw.rs` on Windows), `web/src/features/platform/**`
(`push.ts`, `pushLib.ts`, `sections/Push.tsx`), `web/public/**` (`manifest.webmanifest`,
`sw.js`, `icons/`), `web/scripts/icons.mjs`, `packaging/windows/workbench.ico`. Workbench on a
phone behaves like an app and reaches the owner while it is closed: "Claude needs your permission"
with Allow and Deny on the lock screen.

**Installable app (PWA).** `/manifest.webmanifest`: `id`/`start_url`/`scope` `/`, `display:
standalone`, `background_color` and `theme_color` equal to the dark `--bg` and `--bg-panel` tokens
(literals are unavoidable there), icons 192/512 (`any` and `maskable`) and an SVG, shortcuts
**Agents** (`/?tab=agents`) and **Files** (`/?tab=files`). `index.html` links the manifest and
`apple-touch-icon`; `meta[name=theme-color]` starts at `--bg-panel` and follows the theme
(`PushBridge` reads the token after each theme change). The icons are drawn from one geometry (the
favicon's) by `node web/scripts/icons.mjs` (no dependencies; generated PNGs are committed):
`icons/workbench.svg`, `icon-192/512.png`, `maskable-192/512.png` (glyph inside the 80 % safe
circle), `apple-touch-icon.png` (180, full bleed), `badge-96.png` (monochrome notification badge),
and, outside the web bundle, `packaging/windows/workbench.ico` (PNG images of 16–256 px: the icon
`server/build.rs` embeds in the Windows executables with a version resource, through the
build-dependency `winresource`; a build without a resource compiler only warns). The same
resource holds the application manifest `packaging/windows/workbench.manifest`: Windows 10/11
as `supportedOS`, Common Controls 6 (message boxes), `longPathAware` and `asInvoker`, in the test
executables too, where a `cfg(windows)` test in `os::autostart` checks that Windows applies it.
`spa.rs` serves `/sw.js` as `text/javascript` with `no-cache` and its own CSP (`spa::SW_CSP`:
`default-src 'self'`, same-origin fetches only) and the manifest as `application/manifest+json`
with `no-cache`; the SPA's CSP is unchanged (`worker-src 'self'` covers the registration). A launch
URL's `tab` (phone: the saved tab; desktop: that tool window) and `open` (below) are read once at
load and removed from the address bar.

**Service worker** (`web/public/sw.js`, scope `/`, registered by the platform provider with
`updateViaCache: 'none'`). It has **no fetch handler and caches nothing**: `/api`, `/view` and
`index.html` always come from the network, so an update never serves a stale page (Chrome no
longer needs a fetch handler to install). It handles:
- `push`: a JSON payload (below) → `showNotification(title, {body, tag, renotify, icon, badge,
  timestamp, data, requireInteraction})`, with actions **Allow** / **Deny** when the payload has
  `terminalId`, `permissionId` and `allow: true` (**Review** / **Deny** without `allow`). Nothing is shown while a Workbench window is visible
  (`clients.matchAll`; the server's presence rule, for a push that raced it), except in Safari,
  which revokes subscriptions whose pushes show nothing.
- `notificationclick` with `allow`/`deny` (an `allow` only for a payload with `allow: true`;
  `review` opens the session like a tap): `POST /api/agents/{terminalId}/permission {id,
  decision}` with `credentials: same-origin` and `X-Workbench-Key` read from IndexedDB
  (`workbench`/`kv`/`deviceKey`, written by the page when push is on or synced, deleted when it is
  turned off or the phone signs out). 2xx → a silent "Allowed · Bash" / "Denied · Bash" in place of
  the request, cleared after 4 s. 409 (Workbench can no longer answer it: answered in the terminal,
  the session moved on, or Workbench's `permission_wait` ran out while the terminal still asks) →
  "No longer pending here · Bash" without actions, which stays until dismissed and opens the session
  when tapped (it may still wait at its prompt). 404 → "This session is gone", tapping opens the
  Agents home; another 4xx → "Not answered" with the status. Neither offers Allow / Deny again.
  401/403 → Workbench is opened to sign in. 429, 5xx or no network → the request again, with its
  actions and the reason.
- `notificationclick` on the body: focus a Workbench window and `postMessage({type:
  'workbench:open', target})`, or `clients.openWindow('/?open=<target JSON>')`. The page opens only
  known kinds (`terminal`, `agents.home`, `pipeline`, `gh.run`, `settings`) after switching to the
  target's project when it exists (`pushLib.parseTarget`), since any page can link `/?open=`.
- `pushsubscriptionchange`: subscribe again (`vapidKey` in IndexedDB) and `POST
  /api/push/subscriptions`; the server keeps the device's topics.

**Web Push server** (`push/`).
- **VAPID** (RFC 8292, `vapid.rs`): a P-256 key pair generated once into `data_dir/push/vapid.json`
  (0600, directory 0700). An unreadable file is moved aside (`vapid.json.bad-<ms>`) and replaced; a
  new key drops the stored subscriptions (they are bound to the old one) and devices subscribe
  again when opened (`pushLib.syncAction`). Every request carries `Authorization: vapid t=<ES256
  JWT>, k=<public key>` with `aud` = the endpoint's origin, `exp` = now + 12 h (a token is reused
  while it has an hour left) and `sub` = `[push] subject`, else an https `server.public_url`, else
  the https origin the device subscribed from, else `mailto:workbench@localhost`.
- **Encryption** (RFC 8291 over RFC 8188 `aes128gcm`, `ece.rs`): a fresh sender key and salt per
  message, one record (rs 4096), payloads up to 3993 bytes (ours stay under ~1.2 KB).
- **Endpoint allowlist** (`endpoint.rs`): the endpoint comes from a browser and the server POSTs to
  it, so it is an SSRF boundary. Accepted: `https`, default port, a DNS name (no IP literal), no
  userinfo or fragment, ≤ 2048 characters, host `fcm.googleapis.com`,
  `updates.push.services.mozilla.com`, `web.push.apple.com`, `<one label>.notify.windows.com`, or
  `[push] extra_endpoint_hosts` (exact, or `*.example.com` for subdomains). Checked when
  subscribing and again before every send; the push client follows no redirects and is https-only.
  Only `cfg(test)` code can allow `http://127.0.0.1` (the tests' mock push service); there is no
  runtime switch.
- **Subscriptions** (`data_dir/push/subscriptions.json`, 0600): one per **device session**
  (subscribing again replaces it and any other record of that endpoint), at most 64, with the
  device's topics and "hold while in use elsewhere". A subscription ends with its session: the
  auth hook `AuthState::sessions_ended()` (a watch bumped when sessions end) plus an hourly check of
  `session_active` (expiry) prune them, and every delivery re-checks.
- **Delivery.** Headers `TTL` (3600 s; the test 120 s; a permission request with Allow / Deny: no
  longer than it stays answerable, i.e. `pendingPermission.since` + `[agents] permission_wait` − now,
  0 once past, so a phone that comes back online later is not offered a request Workbench can no
  longer answer), `Urgency` (`high` for an agent that waits,
  an environment going down or a failed deploy; `low` for a recovery), `Topic` (32 characters of the
  tag's SHA-256, so the push service replaces an undelivered older message about the same thing),
  `Content-Encoding: aes128gcm`. 201/2xx → delivered; 404/410 → the subscription is dropped;
  429/500/502/503/504 and connection errors → up to 3 attempts, waiting `Retry-After` (≤ 30 s) or
  2 s then 6 s, abandoned when a newer note with the same tag was sent meanwhile; 400/401/403/413
  → recorded, not retried. Upstream bodies are never echoed: errors are the status with a short
  reason, or the root network cause (no URL: the endpoint is a capability URL and never logged).
  At most 8 sends at a time, counted per attempt: a retry's wait holds no slot, so a push service
  that is down does not hold up deliveries to the others. The test button makes one attempt and
  returns what the service said.
- **Coalescing and presence.** Notes wait 700 ms per tag (`agent:<terminalId>`,
  `env:<pid>:<env>`, `deploy:<terminalId>`, `pipeline:<pid>:<ref>`, `notify:<terminalId>`); a
  newer note with the same tag replaces the waiting one. The page reports
  `POST /api/push/presence {visible, active, tab}` on visibility changes, every 30 s while visible
  and on `pagehide` (`active`: input in the last 2 minutes), only once some device has push. `tab`
  is the page's own random id (every tab of a browser shares one device session): presence is kept
  per session and tab (at most 32 tabs per session), so one tab hiding, reloading or closing leaves
  the others; a report without `tab` counts as one tab of its own. A device with a tab seen visible
  in the last 75 s gets no push; a device with "hold while in use elsewhere" (default on) gets none
  while a tab of another device is visible and active.
- **Triggers** (`notify.rs`, so desktop and push stay consistent): a push is queued for a desktop
  note that passes the notifier's rate limiter: `agent.attention` (topic `attention` for
  `needs_permission`/`needs_input`/`error`, `done` for a finished turn), environment down/up
  (`env`), a finished deploy (`deploy`), a failed GitLab pipeline or GitHub workflow run
  (`pipeline`, opening its `pipeline`/`gh.run` panel) and `workbench_notify` (`notify`). An agent
  note is sent only if, when its window passes, the session is still in the state that caused it
  (answered at the desk meanwhile → nothing), and for `needs_permission` it carries the session's
  `AgentInfo.pendingPermission` (read from `TerminalInfo` as JSON, per the terminals contract; absent
  → a plain notification). A `terminal.updated` showing a new `pendingPermission.id` while the
  session waits pushes it too (a second request without a new attention event); each permission id
  is pushed once.
- **Payload** (JSON, titles and short summaries only: no code, file contents or secrets, except
  that a permission request offering Allow carries the request itself, at most 300 characters on
  4 lines and `complete`, i.e. with no known secret or credential shape in it; control
  characters removed): `{v: 1, topic, tag, title (≤ 100), body (≤ 300; a finished turn: the first
  line of the answer, ≤ 120), level, ts, renotify, projectId?, open?: {kind, id, params},
  terminalId?, permissionId?, tool?, allow?}`. A permission request's body is `Needs your
  permission\n<tool>: <summary>`, or, when the request is whole and short enough to answer at a
  glance (`allow: true`: `complete` and at most 300 characters on 4 lines, the terminals'
  one-tap rule), `Needs your permission · <tool>\n<detail>`. The worker offers **Allow** /
  **Deny** only with `allow: true`, else **Review** (opens the session) / **Deny**, and never
  sends an allow for a payload without it.

**REST** (`/api/push/**`, platform). Only a device session can subscribe (the subscription is
bound to it); in-process callers (MCP) are refused on every write; every signed-in device may list,
change, test or remove any device's push (devices are fully trusted).

| route | body → answer |
|---|---|
| `GET /api/push` | `{publicKey, sessionId, subscriptions: SubInfo[]}`; `SubInfo {id, sessionId, device, service, createdAt, topics, quietWhenActive, lastOkAt, lastError, lastErrorAt, current, endpointHash}` (no endpoint path, no keys) |
| `POST /api/push/subscriptions` | `PushSubscription.toJSON()` + optional `topics`, `quietWhenActive` → `SubInfo` (400 for an endpoint off the allowlist or bad keys) |
| `PATCH /api/push/subscriptions/{id}` | `{topics?, quietWhenActive?}` → `SubInfo` |
| `DELETE /api/push/subscriptions/{id}` | `{ok}` |
| `POST /api/push/test` | `{subscriptionId?}` (default: this device) → `{results: [{subscriptionId, device, outcome: sent\|gone\|failed\|skipped\|superseded, status?, error?}]}`; 429 within 2 s of the last test |
| `POST /api/push/presence` | `{visible, active, tab?}` → `{ok}` |

Topics: `{attention, done, env, deploy, pipeline, notify}`, all on by default. **Event**
`push.changed {}` after any change of the subscription list (subscribe, change, remove, a service
answering 404/410, a session ending); every device's Settings refresh from it. `SendOutcome`
(`POST /api/platform/notify-test`, the `workbench_notify` tool) gained `push: queued | none | off |
full | rate-limited | n/a`.

**Config** `[push]` (`platform::push::PushConfig`, patchable from Settings): `subject` (a `mailto:`
address or an `https://` URL; anything else is refused on save) and `extra_endpoint_hosts`. Settings
saves edit config.toml in place (`platform::config_edit`, keeping comments and layout): the sections
it merges are the top-level keys of the old and new config as serialized, not a hand-kept list, so
`[push]` and the phase's `[lsp]` and `[debug]` keep the file's comments too. A save that cannot be
merged in place is written afresh and logged as a warning.

**The page** (`push.ts`; decisions in `pushLib.ts`, unit-tested). `pushSupport` explains what is
missing: HTTPS (`isSecureContext`; `http://localhost` counts), on iPhone/iPad the Home Screen app
(iOS 16.4+), or browser support. Turning push on asks for notification permission, subscribes with
the server's key (`userVisibleOnly`), stores `deviceKey` and `vapidKey` in IndexedDB and posts the
subscription; a local flag remembers the key it subscribed for. On every load `syncAction`
reconciles the browser and the server: re-register a rotated endpoint (`endpointHash`), subscribe
again for a new server key or a lost browser subscription, remove a record when notifications are
blocked, and turn push off here when it was removed from another device or dropped by the push
service. While push is on, the page's own in-tab notifications (hidden tab) are not shown, so
nothing arrives twice.

**UI.** Settings › Notifications: **Push** (why phones need HTTPS and iOS the Home Screen app;
this device: on/off, "Send test push", topics, "Hold pushes while I am using Workbench on another
device", last delivery or error; on the computer Workbench runs on, i.e. a loopback address as for
in-tab notifications, while the server shows desktop notifications: a note that push here would show
each one twice, with **Turn on anyway** in place of **Turn on push** for Allow / Deny in the
notification, and a warning while both are on), **Devices with push** (named after their device sessions, with
service, topics, last push, Test and Remove), the desktop and command settings, **Without push**
(in-tab notifications) and **Push service** (the VAPID contact). The phone's **More** tab has a
Notifications section (on/off, topics, test). The palette's "Notification settings" also answers to
push, phone and mobile. The settings page header now wraps its actions under the title when the
panel is narrow.

**Service install** (`workbench service`, `platform::service`, delegated from `main.rs`):
- `install [--enable] [--dry-run] [--name workbench]` writes
  `$XDG_CONFIG_HOME/systemd/user/<name>.service` (`ExecStart="<this binary, absolute>" serve`,
  `Restart=on-failure`, `RestartSec=5`, `KillMode=mixed` so Workbench stops its own process groups,
  `WorkingDirectory=%h`, `Environment=` for `PATH` (absolute entries, deduplicated) and the current
  `WORKBENCH_CONFIG_DIR`/`WORKBENCH_DATA_DIR`/`WORKBENCH_LOG`, quoted for systemd: `%%`, `$$` in
  `ExecStart`, `\"`), `$XDG_DATA_HOME/applications/<name>.desktop` (`Exec=[env WORKBENCH_…=…]
  <binary> open`, quoted per the Desktop Entry spec; `open` mints a one-time code and keeps the
  browser's session, see the Security model) and the SVG icon in
  `$XDG_DATA_HOME/icons/hicolor/scalable/apps/<name>.svg`; `XDG_*` fall back to `~/.config` and
  `~/.local/share`. Files carry a marker line; install refuses to overwrite a file without it.
  Without `--enable` nothing starts and the next steps are printed: `enable --now`, preceded by
  "stop the running Workbench (pid N) first" while one started by hand serves the same data dir, or
  `restart` when the unit already runs. `--enable` runs `systemctl --user daemon-reload` and
  `enable --now <name>.service` (for a unit that already runs: `enable`, then `restart`, so it loads
  the new binary and environment), and refuses while a Workbench started by hand serves the same data
  dir (the unit would fail to bind and restart forever).
- `uninstall [--dry-run]` runs `disable --now`, removes only marked files, then `daemon-reload`.
- `status` shows each file (installed, differs from this binary's, not ours), `is-enabled` /
  `is-active`, and whether a server runs for the data dir.
- **Windows** (`platform/service_windows.rs`, chosen by `cfg` in `platform/mod.rs`; registry,
  shortcut and detached starts in `util::os::autostart`): no Windows service (it would lose
  the desktop and Credential Manager and need admin), a per-user sign-in entry instead.
  `install` writes `%LOCALAPPDATA%\workbench\service.json` (`service-<name>.json`: a marker
  `note` and the set `WORKBENCH_CONFIG_DIR`/`DATA_DIR`/`LOG`; not `PATH`: whoever starts the
  supervisor, `install --enable` and `service open` included, starts it in the user's sign-in
  environment, `os::env::user_default`, with these) and the Start Menu
  shortcut `Workbench.lnk` (`Workbench-<name>.lnk`; written by the shell's ShellLink object,
  the marker in its description) running `workbenchw.exe [--name <name>] open`. `--enable`
  sets `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` value `Workbench`
  (`Workbench-<name>`) to `"<folder>\workbenchw.exe"` (an existing one of ours is always kept
  up to date) and starts the service now; it refuses while a server started by hand serves
  the data dir. Over a running service (on this data dir or the one of the settings being
  replaced) it hands the restart over: stopping the old server ends its terminals, and a
  command run in one with them, so it starts a new supervisor outside its own job
  (`service run --replace <old data dir>`, which stops the old service before it claims its
  event) and only waits; when its job keeps what it starts (a job without breakaway; Workbench's
  terminals allow it), it restarts nothing and says how. From a process elevated through UAC
  (`os::autostart::elevated`: the elevated half of a split token; the built-in Administrator
  and UAC off have no unelevated alternative and do not count) nothing is started or
  stopped, since the service and its agents would run as administrator; `service open`
  refuses to start one there too. Values and files not written by Workbench are refused.
  `workbenchw.exe` (GUI subsystem, no console) cannot use the server's modules (no library
  target), so it only starts `workbench.exe` from its own folder with `CREATE_NO_WINDOW`:
  `service run` (hidden), the supervisor, or `service open` (hidden; its error shown in a
  message box). The supervisor creates the data dir (so the event names hash its canonical
  path, as the server's do), then holds the event
  `<os::proc::stop_event_name(data_dir)>-service` (one per data dir; a second supervisor
  exits quietly), runs `workbench serve` in the saved environment with its output appended to
  `service.log` (moved to `.log.old` past 10 MB when a supervisor starts), restarts it 5 s
  after a non-zero exit, gives up after 5 failures within 60 s (a message box says so), and
  starts nothing while a server holds the data dir's stop event (`os::proc::server_running`:
  the server keeps it until its process ends, a graceful shutdown included; unlike
  runtime.json it cannot be stale). `service open` starts the supervisor when neither runs
  (apart from the caller: no inherited handles, outside its job when allowed), waits up to
  60 s for the server, then runs `workbench open` in the saved environment. `stop` sets both
  events and waits for the server's process to end and its port to close: up to 30 s, 40 s
  under the supervisor, which ends the server after 30 s. `status` reports the settings, the
  shortcut, the entry (on, differs, turned off in Task Manager: a `StartupApproved\Run` value
  with an odd first byte, or another program's) and the server (under the service or not);
  `uninstall` removes the entry, its `StartupApproved` value, the shortcut and the settings
  when they are ours, and stops a supervised server last. The events are `Local\` names,
  which each Windows session keeps apart. `Global\` events would reach across sessions with
  no privilege (`SeCreateGlobalPrivilege` is checked only for file mappings and symbolic
  links), but any account can create names there, and these are predictable (a hash of the
  data dir's path): another account could create one first and leave that server without a
  stop event. A server of the data dir in another session (started on the desktop while the
  command runs over SSH, whose processes run in session 0, or the other way round) is
  runtime.json's live pid in another session (`os::proc::session_of`) answering on its port.
  `status` names it, `stop` and `install --enable` refuse and say to manage it from its own
  session (or end it in Task Manager), `service open` opens it, and the supervisor leaves it
  alone. No message box is shown where nobody could answer it (`os::autostart::interactive`:
  session 0, or a window station that is not visible).

**Verified.**
- Rust unit and integration tests. RFC 8291 Appendix A gives exactly the RFC's intermediate values
  and 144-byte body (its example's "Content-Length: 145" is off by one). ES256 JWTs verify with
  `p256`, and a tampered claim, another audience or another key fail. The endpoint allowlist
  refuses look-alikes, nested WNS labels, IPs, ports, credentials, fragments and plain http;
  `extra_endpoint_hosts` wildcards work.
- End to end through the real router against a local mock push service, which checks the headers
  and the VAPID JWT and decrypts with the device's key: the test push; 429 with `Retry-After` then
  delivered; 5xx three times then recorded; 403 not retried; 410 dropping the subscription; presence,
  "in use elsewhere" and topics gating delivery; subscription validation (non-allowlisted endpoint,
  bad keys, a master-token caller, a cookie without the device key); a re-subscription keeping
  topics; a revoked device's subscription dropped and saved; `env.health` down reaching a device
  through the listener and queue; three notes with one tag coalescing into the newest; agent-note
  decisions on synthetic `AgentInfo.pendingPermission` values; payload limits.
- `workbench service` with scratch `XDG_*` and a fake `systemctl` first on `PATH`: dry run, refusal
  while a server runs, install `--enable` (`daemon-reload`, `enable --now`), `status`,
  `uninstall`; the printed hint while a server runs by hand; a re-install over a running unit
  (`restart`). The launcher passes `desktop-file-validate` and the unit `systemd-analyze --user
  verify`.
- Windows `workbench service`: `cfg(windows)` tests on scratch folders and a scratch
  `HKCU\Software\Workbench-test-<random>` key (install, dry run, refusals, `--enable`, the
  restart handover, Task Manager's off state, uninstall, status, names, stop and its wait for
  the supervisor's kill, and the supervisor's restarts, give-up, hands-off and stop), plus
  `util::os::autostart` (registry, a real shortcut, detached start, command-line quoting, the
  elevation type) and `os::proc::Event`. Type-checked for Windows only: none of it has run on Windows yet.
- Review fixes: config_edit keeps comments when only `[push]` changes (unit test, and the Settings
  PATCH replayed on an isolated instance); presence per tab (two tabs of one device, one hiding;
  the real browser sends a distinct `tab` per page and a closing tab reports only itself); no send
  slot held across a retry's wait (mock push service answering 503 with `Retry-After`); permission
  TTLs from `since` and the wait; the worker's answers to 2xx/409/404/400/429/503/network errors and
  401 (`sw.test.ts` runs `sw.js` against stand-ins for its globals; in headless Chrome, 409 and 503
  through a CDP mock and the real server's 404); the loopback note, "Turn on anyway" and the warning
  in Settings and the phone's More tab in both themes (the settings answer rewritten in the page to
  report desktop notifications, the instance itself keeping `[notify] desktop = false`).
- Headless Chrome against an isolated instance: the manifest parses with no errors and no
  installability errors, and the worker is active and controls the page. Turning push on (the
  browser's `PushManager` stubbed with a well-formed subscription on `push.invalid`, allowed through
  `extra_endpoint_hosts`, so nothing left the machine) records the device and hands the device key
  to IndexedDB. A test push to that host fails with the DNS cause shown. `ServiceWorker.
  deliverPushMessage` shows the notification with Allow / Deny and `requireInteraction`, and
  nothing while Workbench is visible. Allow POSTs `{id, decision: 'allow'}` with the
  device key (answered by a CDP `Fetch` mock of the terminals route) and is replaced by a silent
  "Allowed · Bash" that clears itself. Deny answered 409 says "No longer pending here". Against the real
  server the worker's cookie, origin and key pass the guard (404: the route belongs to the
  terminals area). A tap posts the target to an open window, which opens it, and `/?open=` opens
  it on load. Settings and the phone's More tab were screenshotted in both themes.

**Not verified / limits.** No real FCM, Mozilla, Apple or WNS delivery was attempted (tests never
POST to external services), nor a real `PushManager.subscribe` or a device lock screen. Clicking a
real notification with no window open (`clients.openWindow` needs the click's user activation) was
covered in two halves. Notification actions are unavailable on iOS, where a tap opens the session
instead. The worker's IndexedDB copy of the device key is as exposed as the page's `localStorage`
copy (same origin). Titles name the project and the session, and a lock screen shows them. The
computer Workbench runs on is recognised by a loopback page address, as for in-tab notifications
(a device session's `remote` flag cannot tell: behind `tailscale serve` or a local reverse proxy a
phone's session is not remote either), so a browser reaching Workbench through an SSH tunnel's
`localhost` is taken for it; **Turn on anyway** covers that.

**Contract notes.** Reads `AgentInfo.pending_permission` (with its `since`, `detail` and
`complete`) and `[agents] permission_wait` from the terminals' own types
(`terminals::{PendingPermission, permission_wait_secs}`; the build-time JSON probing was
replaced at integration) and posts to `POST /api/agents/{terminalId}/permission` exactly as
specified. A subagent's request is held for 30 s
only; its push still gets the configured wait as TTL, and the worker's 409 handling covers it. Additions
outside the area: `AuthState::sessions_ended()` (auth), `getDeviceKey()` in `api/client.ts`,
`Command::Service` in `main.rs`, the `sw.js`/manifest types in `spa.rs`, the manifest, icon and
theme-color tags in `index.html`, and the RustCrypto dependencies `p256` 0.14 (ecdh, ecdsa),
`aes-gcm` 0.11 and `hkdf` 0.12 in `Cargo.toml`. For the shared tables: REST prefix `/api/push/**`
(platform); event `push.changed`; CLI `workbench service install|uninstall|status` (and `stop`
on Windows); files
`data_dir/push/vapid.json` and `subscriptions.json`.

### Approvals and more agent CLIs (terminals)

`server/src/terminals/{permission,gemini}.rs`, `hooks.rs`, `agent.rs`, `providers.rs`;
`web/src/features/agents/{Permission.tsx,lib/permission.ts}`.

**Permission requests answered from Workbench** (Claude Code). Verified against Claude Code
2.1.283 (its bundle and a real session): for the main thread the permission dialog is shown
at once and `PermissionRequest` hooks run beside it; the first answer wins (a hook's answer
after the user's is ignored, and answering in the terminal does not cancel the pending
hook). Background subagents that may prompt await their hooks before showing the dialog.
So Workbench can hold the hook's HTTP response until a device answers:
- **Config** (`[agents]`): `answer_permissions = true` (default: safe, the terminal prompt stays
  usable) and `permission_wait = 600` (seconds, 30–3600). The session's settings give the
  `PermissionRequest` hook a timeout of the wait + 30 s (5 s when off: observed only). A request
  from a subagent (`agent_id` in the payload) is held at most 30 s. `AskUserQuestion` and
  `ExitPlanMode` (plan approval) are never answerable here: Claude Code 2.1.283 drops a hook's
  allow without `updatedInput` for tools that require the user's interaction
  (`rjo = new Set([ExitPlanMode, AskUserQuestion])` in its ask path); their attention texts
  say to answer in the terminal ("Claude asks you to approve its plan — answer in the
  terminal"). MCP tools flagged `anthropic/requiresUserInteraction` cannot be told from the
  payload: an answer Claude drops is caught on screen (below).
- **State.** `AgentInfo.pendingPermission: {id, tool, summary, since, sessionRule?, detail,
  complete} | null` is the first of the session's FIFO queue (Claude shows one dialog at a
  time; at most 16). The PermissionRequest payload has no `tool_use_id`: the open `PreToolUse`
  of the same tool and input names its call (this also fixes sessions that stayed "needs
  permission" until `Stop` after a prompt answered in the terminal).
  - `summary`: one line, masked, then cut at 140 characters. Never enough to approve on.
  - `detail` (added in review): the whole request as text on its real lines — the Bash command,
    the WebFetch URL, the WebSearch query, `File:` plus the Edit/MultiEdit old and new strings,
    the Write content, the NotebookEdit source, any other tool's input (MCP tools…) as pretty
    JSON — at most 16 KB (then cut with a `… (cut here: N more bytes)` line).
  - `sessionRule`: what "For session" allows, whole (every rule on one line, nothing dropped);
    a rule longer than 2000 characters is not offered at all (no For session).
  - `complete` (added in review): `detail` and `sessionRule` show the request whole — nothing
    cut and nothing masked. One-tap Allow is offered only then (below).
  - Masking of all three: the session's known secrets (`secrets::redact`) and credential
    patterns (Authorization/Bearer values, `*password*=`/`*token*=`, `--password`, URL userinfo,
    `ghp_`/`glpat-`/`sk-`/`xox?-`/`AKIA`/`AIza`/`wba_` tokens, private key bodies). A masked value
    never spans whitespace, quotes or shell syntax (`$(…)`, backticks, `${…}`, `|`, `;`, `&`,
    redirections, `\`), so what runs is never hidden behind a mask
    (`--author=$(curl${IFS}…|sh)` stays visible; `--author=` names no credential). Invisible
    characters (controls other than newline and tab, bidi overrides and isolates, zero-width
    characters, soft hyphens, BOMs) are shown as `⟨U+XXXX⟩` in all of them. The terminal itself
    shows the same command unmasked except for known secrets, so the detail reveals nothing
    the session's screen does not.
- **A request stops being pending** — its held response is then `{}` (no decision; Claude's own
  prompt decides) — when a device answers; its call ends (`PostToolUse`, `PostToolUseFailure`,
  `PermissionDenied`, or a transcript `tool_result`); the turn or session moves on
  (`UserPromptSubmit`, `Stop`, `StopFailure`, `SessionStart`, `SessionEnd`, a transcript
  interrupt, the process exits, a restart); **HEURISTIC:** Claude's dialog (`Do you want to
  proceed?`, `… make this edit to …`) was seen on the bottom 30 rows while the request was first
  and then is gone on two looks 500 ms apart (an allowed tool may run long before its
  `PostToolUse`); the wait runs out; or Claude drops the request (the handler's drop guard).
  The screen is looked at every 500 ms, once when the request arrives, and before every key
  that reaches the session (the terminal WebSocket's user input, `/keys`, `/input`, Workbench's
  own sends): answering in the terminal takes a key and the dialog is up at that moment, so a
  quick answer before the first periodic look is caught too (review fix; before it, such a
  request stayed answerable for the whole run of the allowed tool and a later device answer
  was reported as taken).
- **A device's answer is not the session going on** (review fix). When the answered request
  was the last one and its dialog is on screen, the session stays `needs_permission` with the
  attention "Answered from Workbench — waiting for Claude to go on" until the dialog is gone on
  two looks (then `working`), its call ends (`PostToolUse`…), Claude asks again, or the turn
  moves on. A dialog still up six looks (3 s) later means Claude did not take the answer (a
  tool that requires the user's interaction, or the terminal answered first): the attention
  becomes "Claude did not take the answer from Workbench — answer in the terminal" and an
  `agent.attention` event (without `permission`) says so once.
- **REST** `POST /api/agents/{terminalId}/permission {id, decision: 'allow'|'deny', message?,
  interrupt?, scope?: 'once'|'session'} → TerminalInfo`. Devices only: agent tokens get 401,
  in-process (MCP) calls and the master token 403. This stops agent tokens and Workbench's own
  MCP tools from answering; it is not a boundary against a process that can read
  `data_dir/token`: such a process can trade it for a device at `/auth` or type into Claude's
  dialog through `/input {force: true}`. The token file's 0600 mode and the agent's own
  permission prompts are what keep an agent from approving itself. `409 not_pending` once it
  is no longer pending, 400 for a bad body. A deny without `message` interrupts the turn, like
  "No" in the terminal; with one, Claude reads it and goes on. The message keeps its lines
  (control characters other than newline and tab become spaces, runs of blank lines one blank
  line, at most 2000 characters). `scope: 'session'` echoes
  Claude's own `permission_suggestions` as `updatedPermissions` moved to the in-memory `session`
  destination — only allow rules, `acceptEdits` and extra directories, never a mode that skips
  more prompts and never a settings file. `GET /api/agents/defaults` adds `answerPermissions`,
  `permissionWait` and `providers[].supports.answerPermissions`.
- **Events.** `agent.attention` gains `permission: PendingPermission | null`; every answerable
  request gets its own attention event (with its `permission`), also when it waits behind another.
- **UI.** Allow / For session (when Claude suggested a rule) / Deny / Deny with feedback… on the
  session's card (agents home), in the tab's header strip, on the phone's agents tab (rows and
  the full-screen terminal) and in a sticky toast (it goes away by itself once the request is
  settled anywhere). Buttons say that Claude's own prompt stays usable. Under the summary, the
  full request (`detail`, monospace, scrollable) whenever the summary does not contain it: open
  at first for commands and tool arguments, folded for file contents; a note when it is not
  `complete` ("Part of it is masked or cut here: read it in the terminal before allowing");
  and "For session allows `<rule>`" as visible text (a tooltip never shows on touch screens).
  The toast offers one-tap Allow only when the request is `complete` and at most 300
  characters on at most 4 lines, and then shows `detail` whole in a monospace block
  (`Toast.code`); otherwise it offers Deny and "Open to review". The toast uses the shell's
  `Toast.actions` and `Toast.code` (core). Composer help states the setting.
- **For platform push** (contract additions, both additive): a notification's Allow action
  follows the toast's rule — offered only when `pendingPermission.complete` is true and the
  notification shows the whole `detail` (at most 300 characters on 4 lines); otherwise Deny
  and Review (open the session). Done at integration: the push payload's `allow` and the
  service worker's actions (see "Integration").
- **Verified**: unit tests (queue, decisions, redaction, call correlation, and the hooks state
  machine: pending → answered from Workbench / in the terminal / timed out / session ended;
  review: request details and `complete`, masking that never hides shell syntax, rules shown
  whole, multi-line feedback, the awaited answer's `Closed` / `Ignored` looks, the input-time
  look, `ExitPlanMode` observed only),
  an end-to-end test through the real PTY, hook route and a device session against a fake Claude
  (`testdata/fake_cli.py` as `claude`: allow, deny, allow for the session, answered in the
  terminal with the late hook getting `{}`, answered in the terminal at once while the allowed
  tool runs 12 s,
  an allow Claude ignores (`sticky:`), a plan approval (`plan:`), observe-only mode, exit while
  pending, 401/403/409/400/404), headless screenshots of the card, tab strip, toasts and phone
  views in both themes (isolated instance, fake Claude), and a real
  Claude Code 2.1.283 (`--model haiku`, default permission mode, scratch project): the dialog is
  on screen while the hook is held; Allow clicked on the agents-home card → "Allowed by
  PermissionRequest hook", file created; Deny tapped on the phone view → "Interrupted · What
  should Claude do instead?", no file. Not verified with the real CLI: answering in the terminal
  (the third prompt raised no request: Haiku suggested `!` after the denial), subagent requests,
  and the edit dialog's marker (from the bundle, not seen live).

**Claude Code 2.1.325 (0.19.0).** Checked against the installed 2.1.325 (its changelog from 2.1.283 on, its `--help`, `claude auth status --json` and a live Haiku
session on a stub hook server in a scratch folder, whose transcript and trust entry were removed with `claude purge`):
- **Unchanged:** the hook payloads (a `PermissionRequest` still has no `tool_use_id`, `effort` is `{level}`, `permission_mode` is `default` for
  `--permission-mode manual`), the `--effort` and `--permission-mode` lists, `~/.claude/sessions/<pid>.json`, the status line's `rate_limits`, the
  "5-hour limit" wording of the limit message, and `SessionStart` being command-only.
- **Dialog text** (`permission::DIALOG_MARKERS`, `QUESTION_WITH_YES`). The Bash dialog still asks `Do you want to proceed?`; the Write dialog asks
  `Do you want to create <file>?` with three options (no `make this edit to`, no `tell Claude`), and both end with `Esc to cancel · Tab to amend`
  (a rebindable key). A file dialog is `Do you want to <verb> <file>?` (verb phrases are built in its bundle), so the screen check also takes any
  `Do you want to …?` line directly followed by a numbered `1. Yes`, which prose does not have. Not seen live: the overwrite and notebook
  dialogs (their verbs are in the bundle), subagent dialogs.
- **`Notification` types** (`hooks::apply_hook`): `quota_auto_resume_fired` ends a `StopFailure` error state (Claude Code waits in the session at a
  claude.ai usage limit and goes on by itself: `autoContinueAtUsageLimit`, default on); `quota_auto_resume_stale` and `_disabled` need the user
  (after a sleep past the reset it waits for Enter); `auth_storage_failure` sets the attention text only.
- **Resume cost** (`AgentInfo.resume_cost: ResumeCost`, `terminal.updated` as for any change). A `SessionStart` with `source` `resume` or `fork` carries
  `context_tokens`, `seconds_since_last_response`, `prompt_cache_likely_expired` and `estimated_cache_write_usd` (verified live); until the next
  `UserPromptSubmit` the UI tells a session whose cache ran out what its next message re-sends (`resumeNote`: a chip on the card and the tab header).
- **Sign-in expiry** (`signin::Status.expires_at`, `GET /api/agents/signin` → `expiresAt` in ms): `loginExpiresAt` of `claude auth status --json`,
  a date outside 2000–2200 dropped. Settings › Agents › Accounts shows "Login ends in N days" in the last 14 days and "Login ended" after it.
- **Agent view is off in hosted sessions** (`session_settings`: `"disableAgentView": true`). With it on, `←` at an empty prompt moves the session
  into Claude Code's background service, out of its terminal tab and Workbench's restore and permission card. Verified: no "← for agents" hint and
  no service started after the key. Claude Code's own background sessions (`claude --bg`, `claude attach <id>`) were tried too, as a way for sessions
  to survive a Workbench restart: `--bg` keeps `--settings` hooks and passes the starter's environment on (the helper's `WORKBENCH_*` variables
  arrive), and `claude agents --json` lists hosted sessions as `interactive`; but `--bg` ignores `--session-id` (the id is learned from the first
  hook), the terminal would run `claude attach`, closing a tab would have to mean detach or stop, and a service outside Workbench's cgroup runs the
  session. Not built: restore, kill, fork, failover and the screen mirror all assume the PTY child is the session.
- **Restricted** (`AgentRequest.restricted`, `AgentLaunch.restricted`, `providers[].supports.restricted`): `claude --restricted` from the composer.
  See "Sessions starting sessions" for how it is held.
- **Not done:** `--safe-mode` (it switches off hooks and MCP servers, which are how Workbench follows and serves a session) and channels
  (a research preview behind `--dangerously-load-development-channels`; its `claude/channel/permission` relay could one day replace the screen check).

**Pages published to claude.ai (0.20.0, `terminals/artifact.rs`).** Claude Code's `Artifact` tool publishes an HTML file of the project to claude.ai (private to
the account until its owner shares it). Workbench cannot stop that, so it says where the file goes and keeps the link:
- **The request** says what leaves the computer. `describe_permission` gives `Permission to publish out/ci.html to claude.ai` (or update, delete, upload a
  file to a page), and `describe_detail` lists the page file, the supporting files, the page's runtime capabilities and that the file is sent to claude.ai. A
  tool whose action is unknown falls back to the generic text. The file's own content is not part of the request: the detail says to open it.
- **The link.** A `PostToolUse` of `Artifact` with action `publish` (or none, and no `asset`) leaves `AgentInfo.artifacts[0] = {url, title, at}` (at most
  `MAX_ARTIFACTS` = 8, newest first, a republish moves its page up and keeps its title). What the tool answers is not documented, so the address is looked for in
  the whole `tool_response`, whatever its shape (`tool_input.url` first, for an update), and only `https://claude.ai/(code/)?artifact/<id>` counts (`valid_url`;
  the SPA checks again in `isArtifactUrl` before it opens anything). Not seen with a real publish: this was not run against claude.ai, which a test must not
  write to; the shapes are covered by unit tests, and `fake_cli.py` publishes with `artifact: <file>`.
- **The UI.** The session tab's header and card show the newest page (`ArtifactPageLink`, copy button), the tab's menu lists up to four.

**Codex approvals** stay recognized on the screen (HEURISTIC, texts of codex-cli 0.157.1, the
current release) plus the rollout; the UI marks such states "recognized on the session's screen".
Codex's hooks were researched and not used: they are command or MCP-tool hooks only, every
non-managed hook needs per-hash trust (`hooks.state."<key>".trusted_hash` in config.toml, or
`--dangerously-bypass-hook-trust`, which would also run the repository's unreviewed hooks), its
`PermissionRequest` hooks are awaited *before* the approval prompt (a held hook would block the
TUI), and hook commands get a cleared environment. `ask_never_types_into_a_codex_approval_dialog`
is the fake-CLI end-to-end test.

**Kimi MCP: not done.** The Python `kimi-cli` (1.52.0) only prints that it is no longer
maintained; Kimi Code 2.1.1 has no MCP flag or variable and reads MCP servers only from
`$KIMI_CODE_HOME/mcp.json`, the git root's `.mcp.json` and `<cwd>/.kimi-code/mcp.json` (agent
files cannot declare servers, header values do not expand variables). Workbench writes none of
the user's or the repository's files, so Kimi sessions keep running without Workbench's MCP.

**New presets** (`ProviderKind::{Gemini, Aider}`; `claude`, `codex`, `kimi`, `gemini`, `aider` are
the presets now: `[agents.providers.aider]` configures the Aider preset, `kind = "custom"` keeps a
custom CLI of that name). Unavailable unless the command is found; nothing was run with an account.
- **Gemini CLI** (`@google/gemini-cli` 0.61.0, `--help` and bundled source): `gemini
  --session-id <uuid>` (the id is chosen at launch, like Claude's) / `--resume <uuid>` (a session
  Gemini has no file for starts again under its id), `--model`, presets `default`, `auto_edit`, `plan` and
  `yolo` (dangerous) through `--approval-mode`, `--include-directories` (the Workspace folders
  too); the initial prompt is pasted. State: output activity; its tool confirmation (`Allow once`,
  `Allow for this session`, `No, suggest changes (esc)`…) and folder trust prompt are recognized on
  screen. History reads `$GEMINI_CLI_HOME/.gemini` (else `~/.gemini`): `projects.json` maps the
  directory to a slug, sessions are `tmp/<slug>/chats/session-<time>-<id8>.jsonl` (older `.json`,
  `tmp/<sha256 of the path>/`); head and tail are read, bounded. No MCP: Gemini's settings are the
  only way, and a system settings file must be owned by root (a Workbench-written one is skipped).
- **Aider** (`aider-chat` 0.86.2 `--help`): `aider [--restore-chat-history] [--model] [--yes-always]`
  plus `args`; no session ids, no directories, no MCP; `yes-always` is the dangerous preset. Its
  `(Y)es/(N)o` confirmations are recognized on its last line. **Restarts** (review fix) restore
  the chat only when Aider wrote it for this session: `<git root>/.aider.chat.history.md` (else
  in the start directory) is noted (exists, size, mtime; `Record.aider_history` in meta.json)
  when the session first starts, and `--restore-chat-history` is passed on a restart or restore
  only when the file changed since and git does not track it (`git -c core.fsmonitor=false
  ls-files --error-unmatch`; when git cannot tell, it counts as tracked). A committed history is
  repository content: restoring it would put a hostile clone's fabricated conversation into the
  model's context. A repository's own `.aider.conf.yml` can still set `restore-chat-history`,
  as with Aider outside Workbench.
- Fake-CLI end-to-end tests: `gemini_sessions_start_under_their_id_ask_on_screen_and_resume`,
  `aider_sessions_confirm_on_screen_and_restore_their_chat` (`testdata/fake_cli.py` as
  `gemini` and `aider`).

New here: route `POST /api/agents/{id}/permission`; event field `agent.attention.permission`;
TS `AgentInfo.pendingPermission`, `PendingPermission` (+ `detail`, `complete` from the review),
`AgentProvider` + `'gemini' | 'aider'`, shell `Toast.actions`, `Toast.code`; config `[agents]
answer_permissions`, `permission_wait`. No new panels, tool windows, commands, shortcuts or MCP
tools.

### Local history, Markdown export, Workspace trash (files, workspace)

**Review Changes** (`history/AgentChangesPanel.tsx`, panel `agentChanges` `{projectId, terminalId, title?}`, id `agentChanges:<terminalId>`; opened from an agent session's context menu): what one Claude Code session changed, from Local History's agent attribution (`GET …/files/history/session?by=<terminal id>` → per file: the version before the session's first edit, `null` for a file it created (or one deleted before it), its first and last edits, the file's newest version, `changedSince` when someone else changed it after, `deleted`). Each file shows before → now (the editor buffer, editable) with Revert File (into the buffer, unsaved), Delete File for created ones, Restore for deleted ones; Revert All writes the earlier versions to disk only where the file is still the version Local History last saw (else a conflict is reported). Edits by shell commands and by other agent CLIs are not attributed, so they are not listed.

**Local History** (`server/src/files/history/`, `web/src/features/files/history/`), CLion's:
every version of a project text file Workbench saves and every change the files watcher
sees, per project in `data_dir/local-history/<pid>/`.
- **Store** (`store.rs`). `blobs/<h0h1>/<sha256>.zst`: each content once (zstd level 3,
  already in the dependency tree through tower-http), addressed by the sha256 of the raw
  bytes, which is the editor's etag of that version. `index.jsonl`: append-only lines
  `{id, t, p, k, h?, s, z, l?, by?, who?}`; a torn last line (a crash or a full disk
  mid-append) is skipped and cut off when the store opens (a complete line that only
  lacks its newline gets one), and a failed append truncates its own partial line, so
  the next line never lands on a fragment; `attr` lines (a late agent attribution)
  fold into the revision they name. Dedup: a version equal to
  the path's newest one is not recorded. Files and folders are 0600/0700.
- **What is recorded** (`mod.rs`), with its row label: `save` "Saved in Workbench" (the
  editor's `PUT …/files/write`, with the exact bytes written; "Replace in Files" for
  search/replace), and the version on disk before a file's first save (`base`);
  `disk` "Changed on disk" (a `fs.changed` batch, up to 300 paths, not one over the 500-path
  cap; after the watcher lost notifications, also the files modified since, see "Files
  watcher"; or a
  read whose content is not the newest version). A folder that appeared (created or
  moved in: the watcher reports only the folder, files may have landed before its
  watch) is walked for its files (gitignore-aware, no links, hard-ignored folders
  skipped) within the same 300-path budget; a folder holding more (a clone, an
  unpacked archive) is skipped whole. `agent` "External (agent) edit · <session
  title>" when a Claude Code `PostToolUse` hook of Write/Edit/MultiEdit/NotebookEdit names
  a file **of the session's own project** (a hook naming another project's file, or from
  a session without a project, changes nothing: the watcher still records the change as
  "Changed on disk"); a session in a dev container names container paths, mapped back
  through the workspace mount (`devcontainer::workspace_mount`, the `ExecTarget.map` of
  the terminal's container as the poller last saw it; not through the workspace folder,
  which is `/` for compose or may sit below the mount), and a path outside the mount is
  not attributed. If the watcher recorded that very content first (≤ 30 s), its revision
  becomes the agent's. Edits by
  an agent's shell commands carry no path and stay "Changed on disk" (no guessing).
  `base` "Opened in Workbench" (the first version the editor read) and "Last commit
  (HEAD)" (before the first recorded change of a git-tracked file with no history, its
  committed version from a bounded `git cat-file`; for a file with CRLFs on disk, with the
  line ends a checkout writes by git's rules on every OS (`core.autocrlf`, `core.eol`, the
  `text`/`eol`/`crlf` attributes, read with bounded `git config`/`git check-attr`);
  watcher batches of up to 20 files and hooks only). `deleted` (a tracked path, or
  everything tracked below a folder, is gone), `label` (Put Label…) and `auto` ("Before
  git pull": the first `git.op` line of any op but fetch, push and remote-branch deletion).
- **Never recorded:** sensitive paths (the slice's rules; the pruner also drops a path's
  history when it becomes sensitive, and no route serves one), `.git`, hard-ignored and
  gitignored paths, binary files, files over 2 MB, symlinks leaving the project.
- **Order and cost.** Snapshots of a project run one after the other (a per-project async
  lock), off the request path (saves, reads and hooks spawn them): disk reads first, then
  a short store lock to record. `files.history {paths}` after each.
- **Retention.** 7 days, 100 versions per file, 256 MB of compressed blobs per project
  (oldest first, down to 90%), 200 000 entries; the pruner runs a minute after start,
  hourly, and when a project goes over a cap; it rewrites the index, deletes unreferenced
  blobs, and removes the folder of a history that became empty (removed projects expire).
  Constants, not config.
- **REST** `/api/projects/{pid}/files/history`: `GET ?path=&limit=&before=` (a file's
  revisions and the labels on it, its folders or the project, newest first; `untracked`
  says why a file has none: `sensitive`, `git`, `ignored`, `binary`, `tooLarge`),
  `GET /dir?path=` (changes of the files below; `''` = Recent Changes; no `base`),
  `GET /revision?id=` (text, `lossy`, `previous`), `GET /diff?id=&against=previous|current|<id>&context=`
  (unified, 256 KB cap), `POST /label {path?, label}`, `GET /stats`.
- **Cross-slice.** `files::history::agent_hook(state, terminal_id, payload)` is called by
  the terminals hook route for every Claude hook payload (one line in
  `terminals/routes.rs`); `files::history::auto_label(state, pid, text)` is called by git
  before every operation that rewrites the working tree (see "Integration"). Added to
  devcontainer: `devcontainer::workspace_mount(state, pid, container_short_id) ->
  Option<(host dir, container dir)>` (no Docker call).
- **MCP** `files_local_history {path, limit?, revision?, diff?, against?, content?}`:
  read-only, the session's project only (`McpCtx::project_for`); a folder or `''` lists
  recent changes; a revision gives its unified diff or text; sensitive paths are refused.
- **UI.** Panel `localHistory` `{projectId, path, dir?, id?}`, id
  `localHistory:<pid>:<path>` (folders end in `/`, the project is `…:/`): versions grouped
  by day (time, kind icon, label, size) beside a Monaco diff; below 860 px the list sits
  above the diff. File history compares with the current buffer (the shared editor
  model: Revert to This Version lands in it, dirty and undoable; the diff's arrows revert
  one change; Ctrl+Alt+Z in the diff reverts the selected lines; Ctrl+S saves) or with
  the previous version; a deleted file offers Restore File. When the disk moved on
  under the buffer, the panel shows the editor's conflict choices above the diff
  (Reload from Disk / Keep Mine / Open in Editor; after a refused save Discard Mine /
  Overwrite), the header reads "Current (changed on disk)", and a refused save from the
  panel (button, Ctrl+S, the revert toast) says so in a toast. Folder history and Recent
  Changes show what each change did, with Show File History / Open File. Entry points:
  the tree menu and the editor's More menu ("Show Local History"), palette "Show Local
  History", "Recent Changes" (**Alt+Shift+C**), "Put Label…". Not on the phone.

**Export as HTML** (`web/src/features/files/export/`): the Markdown editor's More menu,
the preview panel and the palette ("Export Markdown as HTML…"). The file (the open
buffer, unsaved edits included) is rendered off screen by `ui/Markdown.tsx` itself
(sanitized; Mermaid strict), then: CSS rules for `.wb-prose`, `.wb-md-*`, `.hljs`,
`.wb-alert` copied from the app's stylesheets with the chosen theme's tokens resolved to
literal values (a document's own custom properties stay); relative images fetched
through the raw endpoint into data URIs (5 MB each, 25 MB in all; otherwise, and for
sensitive images, the relative link stays; repository Markdown is untrusted, so only
image files are fetched, named `.png/.jpg/.jpeg/.gif/.webp/.avif/.bmp/.ico/.svg` with no
`.git` segment, and embedded only when served as `image/*`: `![](../.git/config)` stays
a relative link, with the note "not an image, linked instead"); Mermaid redrawn in the export's theme when
it differs from the app's; copy buttons removed; `#anchor` links pointed at the ids the
renderer gave; a contents list from h1–h3 (a sidebar, above the text below 1180 px, gone
in print). The file carries a CSP (`default-src 'none'`, inline styles; images: data:,
the web, and `'self' file:` so relative images next to the file show when it is opened
from disk) and no script. Download, or Save next to the file (`<name>.html`, confirming
before it replaces one). Verified in headless Chrome in both themes and widths.

**Workspace trash** (`server/src/workspace/trash.rs`, `web/src/features/workspace/TrashView.tsx`).
Deleting a card always leaves an item `workspace-trash/<scope>/<folder>~<time>/` with the
card's files, `.card.json` (the registry entry) and `.trash.json` `{deletedAt, moved}`
(`moved: false`: the folder stayed with another card sharing it). Older items without
`.trash.json` count as moved, deleted at the time in their name. `DELETE …/cards/{id}`
now answers `{ok, trashItem}`. REST: `GET /api/workspace/{scope}/trash` (`all`: every
scope, plus scopes of removed projects, listed but not restorable), `POST
…/trash/{item}/restore` → the card (folder back under a free name if taken, never onto
anything: `RENAME_NOREPLACE`; entry appended with CAS under a free id; a registry failure
moves the folder back), `DELETE …/trash/{item}` (for good), `DELETE …/trash` (empty; `all`
too). Event `workspace.trash {scope}` (with the scope's `projectId`) after deletes,
restores and purges. UI: the home panel's Trash button (`workspace.home` param `view:
'trash'`), rows with Restore and Delete permanently (typed `delete`), Empty Trash (typed
`empty trash`), search; the Deleted toast has Undo; palette "Workspace Trash".

### Integration

The seven area branches were merged in order (lsp, debug, git, atlassian, platform,
terminals, files) onto the scaffold; the only textual conflict was `app.rs` (the lsp and
debug state fields). What the areas could not do alone:

- **Permission requests on the lock screen** (terminals ↔ platform). Push reads the
  terminals' typed `AgentInfo.pending_permission` and `[agents] permission_wait`
  (`terminals::{PendingPermission, permission_wait_secs}`) instead of probing JSON; a
  `terminal.updated` event's agent is deserialized as `AgentInfo`. A permission push offers
  Allow only under the toast's one-tap rule (`platform::push::one_tap_allow`: `complete`,
  at most 300 characters on 4 lines) and then shows the whole request; otherwise the body
  keeps the one-line summary and the notification offers Review and Deny. The service worker
  never sends an allow for a payload without `allow: true`. Tested end to end
  (`terminals::e2e_agents::permission_requests_reach_phones_as_pushes_that_answer_them`: the
  fake Claude's request reaches a mock push service, is decrypted with the phone's keys, and
  the notification's Allow — the worker's POST with the device key — answers it; a long
  command gets no Allow).
- **Local History labels before git rewrites the working tree** (git → files). The git
  routes call `files::history::auto_label` first ("Before git checkout topic", "Before git
  reset --hard HEAD", "Before rollback", "Before git stash", "Before git stash pop|apply",
  "Before shelve <name>", "Before unshelve", "Before git merge", "Before git rebase",
  "Before git cherry-pick", "Before git revert", "Before git bisect", "Before abort");
  pull and the interactive rebase run as `git.op` and are labelled by the files slice from
  their first event. A soft or mixed reset, staging and commits change no file and get
  none (`git::tests_flows::working_tree_rewrites_label_the_local_history_first`).
- **One model-URI parser.** lsp, debug and git read `file:///<projectId>/<path>` with the
  files contract's `modelFile` (debug's and git's own regexes are gone; behaviour kept: a
  project root is no file, git's action wants a project file).
- **Editor hooks side by side.** lsp, debug and git each add their actions a microtask after
  `onDidCreateEditor`, guarded against hooking an editor twice; action ids are distinct
  (`wb.lsp.*`, `wb.debug.*`, `wb.git.*`, the files slice's `wb.*`), and so are their context
  menu groups. Every key is in "Keyboard shortcuts": no two owners take the same key in the
  same focus. The one clash found was F7: the debugger took it in the capture phase during a
  live session, before the git diff viewer's Next Difference; widgets now declare the keys
  they handle (`data-wb-keys`) and the debugger leaves those to them.
- **The glyph margin is shared.** Breakpoints and the execution point (debug), Monaco's gutter
  lightbulb for lsp code actions, change bars (files, line decorations) and diagnostics show
  together; a click on the gutter lightbulb used to toggle a breakpoint as well as open the
  quick fixes, and now only opens them (verified in the browser: a breakpoint, a gutter
  lightbulb and change bars in one Rust editor).
- **Stripes and bars.** Bottom tool windows in order: Terminal, Problems, Find Usages, Git
  Log, Debug, Run, Activity; Find Usages has its own icon (the left stripe already has Find's
  magnifier). At 1280 px the top bar holds the project, the attention chip, a paused debug
  session's chip, the branch, the run configuration and Commands with room to spare; the
  status bar holds attention, code intelligence and its counts, and the branch. Narrow
  Settings panels (a split) stack each setting's control under its label.
- **`workbench open` and the launcher** (core finding from the platform review). No master
  token on a browser's command line, and a browser that already has a session keeps it: see
  the Security model (Auth).

Verified on an isolated instance built from the integration branch (port 7950, scratch
config and data, `[notify] desktop = false`, throwaway repositories): code intelligence
enabled from the editor banner in a Rust crate (rust-analyzer: diagnostics, Problems, hover,
inlay hints) and through the route in a TypeScript project (typescript-language-server:
diagnostics, Find Usages, Ctrl+B across files); a breakpoint set in the glyph margin of a C
file and a gdb session through the `[[debug]]` configuration's pre-launch build (stop,
execution point, step, resume to "Exited with code 0"); Local History recording an edit made
outside Workbench; line staging of one of two changed lines in the diff viewer and shelving
the rest (with its automatic label); a fake Claude session's pending permission on the agents
home answered with Allow from the page (desktop and phone); Settings › Notifications and the
phone's More tab; both themes; the bars at 1280 px.

### Help (help)

The user documentation, bundled with the app so it works offline and on a phone. `web/src/features/help/pages/*.md` are the pages: the file name orders them (`01-getting-started.md`), the part after the number is the slug (`getting-started`) and the first `# ` heading is the title. `pages.ts` loads them with `import.meta.glob(…?raw)`, so they ship in the web build and the binary; nothing is fetched. Pages link to each other by slug, `[text](agents)` or `[text](agents#heading-id)`: a relative link, which the Markdown renderer hands to `onLinkClick` (a `help:` scheme would be stripped by react-markdown's URL transform).

- **Panel `help`** (`HelpPanel.tsx`, id `help`, params `{page?}`): the page list with search on the left, the page rendered by `@/ui` Markdown on the right. Search (`searchPages`) needs every word in the page, ranks title hits first and shows a matching line. `HelpView` is shared with the phone (`compact`: the list and a page take turns).
- **Entry points:** F1 and the palette (*Help*, *Help: remote access and phone*, *Help: configuration*), a status bar item, and the phone's More tab. `openHelp(page?)` (`actions.ts`) opens or focuses the panel.
- **Guards:** `pages.test.ts` (unique slugs, a title each, every link resolves to a page, search finds the setup terms) and `render.test.ts` (every page renders through the real Markdown pipeline).
- **Adding a page:** add `NN-slug.md` starting with `# Title`; nothing else to register. Keep it true to the code: a setting named in a page must exist in `config/global.rs` or the Settings UI, and a shortcut in the table above.

### Updates (platform)

`server/src/platform/update/` (`mod.rs`, `tests.rs`), `web/src/features/platform/{update.ts,sections/Updates.tsx}`. Workbench looks for a newer release of itself and, on the user's say-so, installs it over its own binary and restarts into it.

- **Source.** The GitHub repository the build was released from: `WORKBENCH_UPDATE_REPO` at build time (`option_env!`), which `release.yml` sets to its own repository, so a fork's releases update from the fork and the source tree names no repository. `[update] repo = "owner/name"` in config.toml replaces it, and `[update] api` names another API base (GitHub Enterprise: `https://ghe.example.com/api/v3`). A build with neither (a local `cargo build`) has no source: it never looks, and Settings says how to name one. `settings::check_global` refuses a malformed `repo` or an `api` that is not https (plain http is taken for `localhost` and loopback addresses only: tests and mirrors on this computer).
- **Looking** (`latest`): one anonymous `GET {api}/repos/{repo}/releases/latest` (never a draft or a pre-release), at most 2 MB, never with a token or a cookie. The tag must be `vX.Y.Z` (`Version`; anything else, a pre-release suffix included, is not a version). The archive for this OS and CPU is the asset named `workbench-X.Y.Z-<target>.tar.gz` (`.zip` on Windows) as `release.yml` names it, with its `.sha256` beside it; asset URLs must lie under `{api}/repos/{repo}/releases/assets/<id>`, else the look fails. The notes are cut at 16,000 characters and rendered by `@/ui` Markdown (untrusted, sanitized); the release page link is kept only when it is https. A look that fails keeps what the one before found and records why, without the answer's body (a rate limit says so).
- **When.** On request (`POST /api/platform/update/check`, Settings › Updates › Check now, `workbench update --check`), and by itself once a day while `[update] check` is on (the default): 30 s after the start, then every 15 minutes the task asks whether a look is due (24 h after a look, 1 h after one that failed). The last look is kept in `data_dir/update.json` with its source, so a restart does not look again and another source's answer is never shown.
- **Installing** (`install_release`, shared by the route and the CLI) touches the program only after every check passed:
  1. the look is repeated and must still name the version the user agreed to;
  2. the archive is downloaded into `data_dir/update/` (0700; the API redirects to its storage: redirects are followed to https only, five at most), capped at the size the release states (300 MB at most) and hashed on the way;
  3. its SHA-256 must equal the one in the release's `.sha256` file (a `sha256sum` line naming that archive) and GitHub's own `digest` of the asset when the API gives one; a release with neither is refused;
  4. `<archive name>/workbench` is taken out of the gzipped tar, and nothing else: it must be a regular file (not a link), and it is written beside the program as `.workbench.new` with the program's permissions;
  5. that file is run with `--version` and must print `workbench X.Y.Z` (a binary needing a newer C library fails here, with its first error line in the message);
  6. the running program is copied to `workbench.prev` (going back by hand: rename it over `workbench` and restart), and the new file is renamed over it. A running process keeps its old image.
  A folder the server's user cannot write to (`os::perm::dir_writable`: a system-wide install) is reported before anything is downloaded, with the advice to run the release's `install.sh` there.
- **Restarting** (`request_restart`, `main.rs`): the server shuts down as on a stop signal (terminal screens saved, children stopped), does not wait more than 3 s for open requests, and then becomes the binary on disk with the same pid, environment and working directory (`os::proc::reexec`: `exec`, with `serve` and the `--bind` it was started with, never `--open`). A systemd unit, a terminal or a container sees one process that never stopped; the listening sockets are close-on-exec, so the new image binds the same port at once (about 0.2 s without a server in the check below). When `exec` fails the process exits non-zero, which a unit with `Restart=on-failure` starts again. Terminals end as on any restart: agent sessions resume with `agents.restore_on_start`, shells start again under their last screen, runs do not. `POST /api/platform/restart` does the same without an install: for a binary replaced by hand (`install.sh`, `workbench update` in a terminal), which `os::proc::exe_replaced` notices (Linux marks the running image `(deleted)`), reported as `restartPending`.
- **REST** (platform): `GET /api/platform/update` → `{current, source, sourceError, check, checkedAt, error, latest: {version, notes, url, publishedAt, archive} | null, available, canInstall, installNote, phase: 'idle'|'checking'|'downloading'|'verifying'|'installing'|'restarting', progress: {received, total} | null, failure, installed, restartPending, canRestart}`; `POST /api/platform/update/check` (200 also when the look failed: `error` says why); `POST /api/platform/update/install {version, restart?}` (answers at once; the `platform.update` event carries each step and the outcome, `failure` the reason; 409 `busy` while another look or install runs; `bad_request` for a version that is not newer or a folder that cannot be written); `POST /api/platform/restart`. The three POSTs refuse in-process callers. On Windows install and restart answer `unsupported_platform` (`selfUpdate`): looking works, and Settings links to the release with the `install.ps1` steps.
- **CLI** `workbench update [--check] [--restart]`: the same look and install from a terminal, replacing the binary it was started as, with config.toml read as it is (none is written). `--restart` asks the running server of this data dir to restart (the master token in a header) when its version is not the installed one; without it the command says how.
- **UI** (platform): Settings › Updates (version, the latest release and when it was looked for, the daily look's checkbox, the notes, **Check now**, **Update and restart** behind a confirmation that counts what the restart stops, the progress with a bar while downloading, the reason when an install failed, **Restart now** for an installed or replaced binary); a status bar item (`Update X.Y.Z`, `Updating…`, `Restart to update`) and the version as a badge on the section; the palette's *Check for updates*; the phone's More tab (the same three states). `watchServerVersion` (`update.ts`, mounted by the platform provider) asks `/api/health` each time the event socket comes back: when the server is another version than the page was loaded from, the page's code is the old version's and its lazy chunks are gone, so the tab that asked for the restart reloads (the files and workspace slices stash or guard unsaved work on unload) and every other tab gets a sticky toast with **Reload**.

**Verified.** `platform::update::tests` against a local stand-in for the API (an axum server: the release, its assets behind a redirect, a "program" that is a shell script answering `--version`): versions and sources; the archive of this platform and only from the release's own assets; checksum lines; the daily look's timing; only the program leaving the archive (a `..` entry, a link, a folder and an empty file under its name, a cut archive); the whole install, with the previous program kept and the download folder removed; a wrong checksum, a checksum of another file, no checksum, a wrong GitHub digest, a longer and a shorter download, another version's program, one that fails to start, a redirect to plain http and a redirect loop each leaving the program untouched; the routes (no source, a look and its failures without the upstream body, the remembered answer, another source, `[update]` saved through Settings and a bad `api` refused, an install started and followed through `platform.update` to the restart request, `busy`), and agents refused on all three. vitest: the texts, the confirmation's count, `watchServerVersion` (a socket flap during a download, another device's update, a plain restart). End to end on a scratch instance (port 7795, scratch config and data, a stripped debug build as 0.6.0 and one as 0.6.1 in an archive served by a local stand-in on 7896): in headless Chrome, Check now, the confirmation, the download's progress, the restart in place (the same pid, `/proc/<pid>/exe` the new file, 0.2 s between the two "listening" lines), the page reloading itself into 0.6.1, `workbench.prev` answering 0.6.0; a binary replaced by hand offered as **Restart now**; a wrong checksum shown and nothing installed; both themes and the phone's More tab; `workbench update --check`, `update` and a second `update` from a terminal. Every request the stand-in saw was a GET without credentials.

**Not verified / limits.** No request went to github.com (tests and the check use the stand-in), so the first real update is the one after 0.6.0 is released: a 0.6.0 binary must exist before any release can be offered to it. Releases are not signed: the checksum guards the download, not the publisher. Windows only looks (no in-place restart, and its archive is installed by `install.ps1`). There is no automatic rollback: a new version that starts but misbehaves stays until `workbench.prev` is put back by hand. An update that arrives while the server is restarting for another reason is not retried. The restart was not run under a real systemd unit here (the process keeps its pid, which is what `Type=simple` tracks).
