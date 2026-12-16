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
}

/** Why a page went away (`browser.closed`). */
export type CloseReason = 'closed' | 'page' | 'idle' | 'stopped' | 'exited'

export type NavAction = 'back' | 'forward' | 'reload' | 'stop'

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
  running: { version: string; program: string; name: string; signins: 'own' | 'chrome'; profile: string | null; note: string | null; tabs: number } | null
  error: string | null
}
