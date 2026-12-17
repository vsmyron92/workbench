// Types for the platform slice's REST API (server/src/platform). Config types
// mirror config.toml (snake_case keys, as serde writes them).

export type SecretRef =
  | { file: string }
  | { env: string }
  | { keyring: string }
  | { dotenv: { path: string; key: string } }
  | { command: string[] }

/** config/global.rs ProviderConfig. An account is a provider with its own `env` folder. */
export interface ProviderSettings {
  kind?: string | null
  command?: string | null
  args?: string[]
  enabled?: boolean | null
  label?: string | null
  model?: string | null
  effort?: string | null
  permission_mode?: string | null
  /** Accounts to use, in order, when this one is at its usage limit. */
  fallback?: string[]
  /** A folder whose memory this account shares (Claude Code, Codex, Gemini CLI), instead of the default account's. */
  memory_dir?: string | null
  env?: Record<string, string>
  install_hint?: string | null
  /** A model server of your own instead of the vendor's. */
  local?: LocalModelSettings | null
  /** A hosted model API reached with an API key. */
  api?: ApiSettings | null
}

/** config/global.rs ApiConfig. `key` is the name of a `[secrets]` entry, never the key. */
export interface ApiSettings {
  service: string
  url: string
  key: string
  context?: number | null
  /** Claude Code: the model its helper asks (empty: the main model). */
  helper_model?: string | null
  /** Claude Code: the model its sub-agents ask (empty: the main model). */
  subagent_model?: string | null
  /** Ask the service for the account's balance (`GET /user/balance`). Off by default. */
  balance?: boolean
}

/** config/global.rs LocalModelConfig */
export interface LocalModelSettings {
  server: string
  url: string
  /** The model's context window in tokens (Claude Code assumes 200 000 for a model it does not know). */
  context?: number | null
}

/** terminals/usage.rs Window */
export interface UsageWindow {
  name: string
  label: string
  usedPct: number
  /** ms */
  resetsAt: number | null
}

/** One account's entry of GET /api/agents/usage. */
export interface AccountUsage {
  windows: UsageWindow[]
  limited: boolean
  limitedUntil: number | null
  reason: string | null
  updatedAt: number
  /** A hosted service's balance (`api.balance`), when Workbench asked. */
  balance?: {
    available: boolean
    currency: string
    total: string
    granted: string
    toppedUp: string
    fetchedAt: number
  } | null
}

export type FailoverMode = 'off' | 'new' | 'session'

/** GET /api/agents/usage */
export interface UsageInfo {
  usage: Record<string, AccountUsage>
  failover: FailoverMode
}

/** terminals/signin.rs State: what an account's CLI says about its login. `unknown`: it cannot say, or did not answer. */
export type SignInState = 'signedIn' | 'signedOut' | 'unknown'

/** One account's entry of GET /api/agents/signin. Fixed words only: the CLI's own text and the login's email never get here. */
export interface AccountSignIn {
  state: SignInState
  /** How it signs in ("Claude subscription", "API key"…). */
  method?: string
  /** The plan's short name ("max"). */
  plan?: string
  /** When the stored login stops working (ms), when the CLI says (`loginExpiresAt`). */
  expiresAt?: number
  /** ms */
  checkedAt: number
}

/** GET /api/agents/signin: the accounts whose CLI can say whether it is signed in. */
export interface SignInInfo {
  accounts: Record<string, AccountSignIn>
}

/** POST /api/agents/local-models */
export interface LocalModels {
  models: string[]
  error?: string
}

/** config/global.rs GlobalConfig */
export interface GlobalConfig {
  server: {
    bind: string
    allowed_hosts: string[]
    public_url?: string | null
    tls?: { cert: string; key: string } | null
  }
  projects: { roots: string[]; include: string[]; exclude: string[] }
  agents: {
    command: string
    model?: string | null
    effort?: string | null
    permission_mode?: string | null
    remote_control: boolean
    restore_on_start: boolean
    statusline: boolean
    default_provider?: string | null
    /** `off` | `new` (default) | `session`: what an account at its usage limit does. */
    failover?: string | null
    /** `conversation` (default) | `notes`: what a session moved to another account takes along. */
    transfer?: string | null
    /** `[agents.providers.<id>]`: extra accounts of a CLI, other CLIs, tweaks to the presets. */
    providers?: Record<string, ProviderSettings>
  }
  gitlab?: { host: string; token: string } | null
  /** `token` empty: public repositories only, read-only. */
  github?: { host: string; token: string } | null
  atlassian?: { site: string; email: string; token: string } | null
  notify?: { desktop: boolean; command?: string | null }
  /** Web Push: the VAPID contact and extra push service hosts. */
  push?: { subject?: string | null; extra_endpoint_hosts?: string[] }
  /** Updates: the daily look, and the GitHub repository (and API) releases come from. */
  update?: { check?: boolean; repo?: string | null; api?: string | null }
  /**
   * Avatars of agent sessions (server/src/avatar AvatarConfig). Absent, or a key absent: the default.
   * `enabled` (default true): false, no session has an avatar. `sessions` (default `any`): a session
   * has one when the user gave it one, or with `any` whenever it uses one.
   */
  avatar?: { enabled?: boolean | null; sessions?: 'asked' | 'any' | null } | null
  /**
   * Workbench's browser (server/src/browser BrowserConfig). `enabled` (default true); `signins`
   * (default `own`): its own profile, or `chrome`, a copy of a Chrome profile's sign-ins;
   * `chrome_profile` (default the one Chrome used last); `program`, `password_store`: rarely set;
   * `autofill` (default false): fill pages with that profile's saved logins and addresses;
   * `agent_autofill` (default `ask`): whether agents may.
   */
  browser?: {
    enabled?: boolean | null
    signins?: 'own' | 'chrome' | null
    chrome_profile?: string | null
    program?: string | null
    password_store?: string | null
    autofill?: boolean | null
    agent_autofill?: 'ask' | 'always' | 'never' | null
  } | null
  extra_roots: string[]
  secrets: Record<string, SecretRef>
}

/** GET /api/settings */
/** GET /api/browser (server/src/browser/mod.rs `status`): Settings › Browser. */
export interface BrowserStatus {
  available: boolean
  unsupported: string | null
  enabled: boolean
  signins: 'own' | 'chrome' | null
  chromeProfile: string | null
  passwordStore: string | null
  program: string | null
  browsers: { name: string; program: string; userData: string | null }[]
  profileSource: string | null
  profiles: { dir: string; name: string; signedIn: boolean }[]
  autofill: boolean
  agentAutofill: 'ask' | 'always' | 'never'
  running: { version: string; program: string; name: string; signins: 'own' | 'chrome'; profile: string | null; note: string | null; tabs: number } | null
  error: string | null
}

/** GET /api/browser/autofill: Settings › Browser › Fill in from Chrome. */
export interface AutofillSummary {
  enabled: boolean
  profile?: string
  logins?: number
  addresses?: number
  /** One saved password was decrypted to see that they can be. */
  readable?: boolean | null
  error?: string | null
}

export interface SettingsInfo {
  config: GlobalConfig
  hash: string
  paths: { configDir: string; configFile: string; dataDir: string; projectsDir: string }
  version: string
  bind: string
  startedAt: number
  restartRequired: string[]
  tlsActive: boolean
  notifySend: boolean
  mcpEndpoint: string
}

/** settings.rs ApplyResult */
export interface ApplyResult {
  ok: boolean
  hash: string
  restartRequired: string[]
  warnings: string[]
  projects: number
}

/** settings.rs Diagnostic (POST /api/settings/validate) */
export interface Diagnostic {
  ok: boolean
  message?: string
  line?: number
  column?: number
  endLine?: number
  endColumn?: number
  warnings: string[]
}

export interface RawConfig {
  text: string
  hash: string
  path: string
  exists: boolean
}

/** settings.rs SecretRow (secrets.rs SecretStatus + usage) */
export interface SecretRow {
  name: string
  source: 'file' | 'env' | 'keyring' | 'dotenv' | 'command'
  location: string
  resolved: boolean
  error?: string
  warnings: string[]
  projectId?: string
  scope: 'global' | 'project'
  usedBy: string[]
  fixable: boolean
  mode?: string
}

export interface MissingSecret {
  name: string
  projectId: string | null
  usedBy: string[]
}

export interface SecretsInfo {
  secrets: SecretRow[]
  missing: MissingSecret[]
}

/** GET /api/settings/projects/{pid} */
export interface ProjectSettings {
  projectId: string
  name: string
  root: string
  repoPath: string
  overlayPath: string
  detectedToml: string
  repoHash: string
  repoFile: string | null
  overlayHash: string
  overlayFile: string | null
  mergedToml: string
  warnings: string[]
}

export interface LayerSaveResult {
  ok: boolean
  hash: string
  warnings: string[]
  projectWarnings: string[]
}

/** auth.rs DeviceInfo */
export interface DeviceInfo {
  id: string
  name: string
  createdAt: number
  lastSeenAt: number
  remote: boolean
  userAgent: string
  current: boolean
}

export interface RemoteAddress {
  interface: string
  address: string
  family: 4 | 6
  kind: 'lan' | 'tailscale' | 'virtual'
  url: string
  listening: boolean
  hostAllowed: boolean
}

/** GET /api/platform/remote */
export interface RemoteInfo {
  bind: string
  configuredBind: string
  port: number
  loopbackOnly: boolean
  exposed: boolean
  addresses: RemoteAddress[]
  allowedHosts: string[]
  publicUrl: string | null
  tls: { configured: boolean; active: boolean; cert?: string; key?: string; certExists?: boolean; keyExists?: boolean }
  devices: DeviceInfo[]
  remoteDevices: number
  restartRequired: string[]
  requestHost: string
  secure: boolean
}

export interface PairCandidate {
  url: string
  kind: 'public' | 'request' | 'tailscale' | 'lan' | 'loopback'
  label: string
  reachable: boolean
  hostAllowed: boolean
}

/** POST /api/platform/pair */
export interface PairResult {
  code: string
  url: string
  expiresAt: number
  ttlMs: number
  qrSvg: string
  baseUrl: string
  candidates: PairCandidate[]
  warning: string | null
}

/** activity.rs McpCallRecord (event `mcp.call`) */
export interface McpCall {
  id: number
  at: number
  terminalId: string | null
  projectId: string | null
  session: string | null
  tool: string
  ok: boolean
  mutating: boolean
  ms: number
  summary: string
  error: string | null
}

/** activity.rs ActivityRecord (event `platform.activity`) */
export interface ActivityEvent {
  id: number
  at: number
  kind: 'attention' | 'env' | 'deploy' | 'pipeline' | 'notify' | string
  level: 'info' | 'success' | 'warning' | 'error'
  projectId: string | null
  terminalId: string | null
  title: string
  message: string
}

export interface ActivityFeed {
  calls: McpCall[]
  events: ActivityEvent[]
}

export interface ToolSummary {
  name: string
  description: string
  mutating: boolean
}

export interface ClaudeMcpServer {
  name: string
  scope: 'user' | 'local' | 'project' | 'plugin' | 'managed'
  source: string
  plugin?: string
  transport: string
  endpoint?: string
  command?: string
  args: number
  envNames: string[]
  headerNames: string[]
  status: 'enabled' | 'disabled' | 'needs-approval' | 'denied'
  reason?: string
}

/** GET /api/platform/mcp-servers */
export interface McpOverview {
  servers: ClaudeMcpServer[]
  files: { path: string; status: 'read' | 'missing' | 'error'; error?: string }[]
  accountConnectorsUsed: boolean
  workbench: { name: string; endpoint: string; note: string; tools: ToolSummary[] }
  notes: string[]
}

export interface NotifyOutcome {
  desktop: 'sent' | 'disabled' | 'unavailable' | 'rate-limited'
  command: 'ran' | 'none' | 'rate-limited'
  push?: 'queued' | 'none' | 'off' | 'full' | 'rate-limited' | 'n/a'
}

/** push/mod.rs Topics: what a device wants pushed. */
export interface PushTopics {
  attention: boolean
  done: boolean
  env: boolean
  deploy: boolean
  pipeline: boolean
  notify: boolean
}

/** push/mod.rs SubInfo */
export interface PushSubscriptionInfo {
  id: string
  sessionId: string
  device: string
  /** "Google (FCM)", "Apple", "Mozilla", "Microsoft (WNS)" or the host. */
  service: string
  createdAt: number
  topics: PushTopics
  quietWhenActive: boolean
  lastOkAt: number | null
  lastError: string | null
  lastErrorAt: number | null
  current: boolean
  endpointHash: string
}

/** GET /api/push */
export interface PushInfo {
  publicKey: string
  subscriptions: PushSubscriptionInfo[]
  sessionId: string | null
}

/** update/mod.rs ReleaseInfo */
export interface ReleaseInfo {
  version: string
  /** Markdown. */
  notes: string
  url: string | null
  publishedAt: number | null
  /** The release has an archive for the server's OS and CPU. */
  archive: boolean
}

export type UpdatePhase = 'idle' | 'checking' | 'downloading' | 'verifying' | 'installing' | 'restarting'

/** GET /api/platform/update and the `platform.update` event (update/mod.rs Status). */
export interface UpdateStatus {
  current: string
  /** `owner/name` of the GitHub repository releases come from; null: this build has none. */
  source: string | null
  sourceError: string | null
  /** Looking once a day is on. */
  check: boolean
  checkedAt: number | null
  /** Why the last look failed. */
  error: string | null
  latest: ReleaseInfo | null
  available: boolean
  canInstall: boolean
  /** Why this Workbench cannot install `latest` by itself. */
  installNote: string | null
  phase: UpdatePhase
  progress: { received: number; total: number } | null
  /** Why the last install failed. */
  failure: string | null
  /** The version installed over the running one; a restart runs it. */
  installed: string | null
  restartPending: boolean
  canRestart: boolean
}

/** POST /api/push/test */
export interface PushDelivery {
  subscriptionId: string
  device: string
  outcome: 'sent' | 'gone' | 'failed' | 'skipped' | 'superseded'
  status?: number
  error?: string
}
