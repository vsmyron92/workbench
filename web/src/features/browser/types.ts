// Wire types of the browser slice (server/src/browser/tab.rs `TabInfo`, routes.rs's socket).

export type OpenedBy = { kind: 'user' } | { kind: 'agent'; terminalId: string; title: string | null } | { kind: 'page'; opener: string | null }

export interface AgentUse {
  terminalId: string
  title: string | null
  /** "read", "clicked e12", "opened"… */
  action: string
  at: number
}

export interface PageDialog {
  /** alert, confirm, prompt, beforeunload */
  kind: string
  message: string
  defaultPrompt: string
}

/** A page of Workbench's browser. */
export interface BrowserTab {
  id: string
  projectId: string | null
  url: string
  title: string
  loading: boolean
  canGoBack: boolean
  canGoForward: boolean
  openedBy: OpenedBy
  createdAt: number
  agent: AgentUse | null
  dialog: PageDialog | null
  crashed: boolean
  /** Chrome's reason the last load failed (net::ERR_…). */
  error: string | null
  /** Devices drawing the page now. */
  viewers: number
  /** An agent's request to fill the page from the user's Chrome, waiting for the user. */
  ask: FillAsk | null
}

/** An agent asks to fill a saved login or address of the user's Chrome into the page
 * (`agent_autofill = "ask"`); the user allows it and chooses which one. */
export interface FillAsk {
  id: string
  terminalId: string | null
  /** The session's title. */
  agent: string | null
  kind: 'login' | 'address'
  site: string
  choices: { id: string; label: string }[]
}

/** A login saved in the user's Chrome: never its password. */
export interface SavedLogin {
  id: string
  username: string
  realm: string
  site: string
}

/** An address saved in the user's Chrome: its label only. */
export interface SavedAddress {
  id: string
  label: string
}

/** GET /api/browser/tabs/{id}/fill: what the page's key menu offers. */
export interface FillMenu {
  /** Filling from Chrome is on. */
  enabled: boolean
  error?: string | null
  profile?: string
  site?: string
  origin?: string | null
  /** The logins saved for the page's site. */
  logins?: SavedLogin[]
  addresses?: SavedAddress[]
  /** How many logins are saved in all. */
  allLogins?: number
}

/** Why a page went away (`browser.closed`). */
export type CloseReason = 'closed' | 'page' | 'idle' | 'stopped' | 'exited'

export type NavAction = 'back' | 'forward' | 'reload' | 'stop'

/** `[browser] agent_autofill`. */
export type AgentFill = 'ask' | 'always' | 'never'

export interface BrowserProfile {
  dir: string
  name: string
  signedIn: boolean
}

/** GET /api/browser: Settings › Browser. */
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
  profiles: BrowserProfile[]
  autofill: boolean
  agentAutofill: AgentFill
  running: { version: string; program: string; name: string; signins: 'own' | 'chrome'; profile: string | null; note: string | null; tabs: number } | null
  error: string | null
}
