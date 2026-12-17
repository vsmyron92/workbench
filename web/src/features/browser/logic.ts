// Pure helpers of the browser slice: where a pointer lands on the page, which keys go to the
// page, how a finger scrolls it, and how a page is named.

import type { AgentUse, BrowserTab, CloseReason, FillMenu, OpenedBy } from './types'

// ---------------------------------------------------------------- pointer

/** CDP modifier bits (server/src/browser/keys.rs). */
export const MOD = { alt: 1, ctrl: 2, meta: 4, shift: 8 } as const

export function modifiers(e: { altKey: boolean; ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }): number {
  return (e.altKey ? MOD.alt : 0) | (e.ctrlKey ? MOD.ctrl : 0) | (e.metaKey ? MOD.meta : 0) | (e.shiftKey ? MOD.shift : 0)
}

/** The page point (CSS px of the page's view) under a client point over the drawn picture. */
export function pagePoint(
  clientX: number,
  clientY: number,
  rect: { left: number; top: number; width: number; height: number },
  view: { width: number; height: number },
): { x: number; y: number } {
  const sx = rect.width > 0 ? view.width / rect.width : 1
  const sy = rect.height > 0 ? view.height / rect.height : 1
  const x = Math.min(Math.max((clientX - rect.left) * sx, 0), Math.max(view.width - 1, 0))
  const y = Math.min(Math.max((clientY - rect.top) * sy, 0), Math.max(view.height - 1, 0))
  return { x: Math.round(x * 10) / 10, y: Math.round(y * 10) / 10 }
}

const BUTTONS = ['left', 'middle', 'right', 'back', 'forward'] as const

export function buttonName(button: number): string {
  return BUTTONS[button] ?? 'none'
}

/** A wheel event's deltas in pixels (lines are 40 px, as Chrome counts them; pages are the view). */
export function wheelDelta(e: { deltaX: number; deltaY: number; deltaMode: number }, viewHeight: number): { dx: number; dy: number } {
  const k = e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? Math.max(viewHeight, 100) : 1
  return { dx: e.deltaX * k, dy: e.deltaY * k }
}

/** The size the page should be drawn at for a box of `w`×`h` CSS px (the server keeps 200..3840 × 150..2400). */
export function viewFor(w: number, h: number, dpr: number, mobile: boolean) {
  return {
    width: Math.max(200, Math.min(3840, Math.round(w))),
    height: Math.max(150, Math.min(2400, Math.round(h))),
    // Every frame crosses the network: at most 2 device pixels per CSS pixel.
    dpr: Math.max(1, Math.min(2, Math.round(dpr * 4) / 4)),
    mobile,
  }
}

// ---------------------------------------------------------------- keys

export interface KeyMsg {
  t: 'key'
  type: 'keyDown' | 'rawKeyDown' | 'keyUp'
  key: string
  code: string
  keyCode: number
  text?: string
  modifiers: number
  location: number
  autoRepeat: boolean
}

/** Windows virtual key codes Chrome needs for keys whose `keyCode` a browser may not report. */
const VK: Record<string, number> = {
  Backspace: 8, Tab: 9, Enter: 13, Shift: 16, Control: 17, Alt: 18, Pause: 19, CapsLock: 20, Escape: 27, ' ': 32,
  PageUp: 33, PageDown: 34, End: 35, Home: 36, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40,
  Insert: 45, Delete: 46, Meta: 91, ContextMenu: 93,
}

/** What the page gets for a key pressed while it has the focus, or null when the key is not the page's. */
export type KeyRoute =
  /** Send it to the page (and keep it from Workbench and the browser). */
  | { to: 'page'; msg: KeyMsg }
  /** Leave it alone: the browser makes text of it (`input`), pastes (`paste`), or a Workbench shortcut takes it. */
  | { to: 'local' }
  /** Workbench's browser does it: copy the page's selection, focus the URL bar, reload, go back or forward. */
  | { to: 'command'; command: 'copy' | 'cut' | 'url' | 'reload' | 'back' | 'forward' }

/**
 * Where a key goes. `mac`: this device is a Mac (its shortcuts use ⌘). `swapMeta`: the browser
 * runs on Linux, where ⌘'s shortcuts (⌘A, ⌘Z) are Ctrl's, so ⌘ is sent as Ctrl.
 */
export function routeKey(
  e: Pick<KeyboardEvent, 'type' | 'key' | 'code' | 'keyCode' | 'altKey' | 'ctrlKey' | 'metaKey' | 'shiftKey' | 'location' | 'repeat' | 'isComposing'>,
  mac: boolean,
  swapMeta = false,
): KeyRoute {
  // An input method or a phone keyboard: the text comes as `input` events.
  if (e.isComposing || e.keyCode === 229 || e.key === 'Unidentified' || e.key === 'Process' || e.key === 'Dead') return { to: 'local' }
  const mod = mac ? e.metaKey : e.ctrlKey
  const down = e.type === 'keydown'
  if (down && mod && !e.altKey) {
    const k = e.key.toLowerCase()
    if (k === 'v') return { to: 'local' } // the `paste` event brings the text
    if (k === 'c' && !e.shiftKey) return { to: 'command', command: 'copy' }
    if (k === 'x' && !e.shiftKey) return { to: 'command', command: 'cut' }
    if (k === 'l') return { to: 'command', command: 'url' }
    if (k === 'r') return { to: 'command', command: 'reload' }
    if (mac && k === '[') return { to: 'command', command: 'back' }
    if (mac && k === ']') return { to: 'command', command: 'forward' }
  }
  if (down && e.key === 'F5' && !mod) return { to: 'command', command: 'reload' }
  if (down && e.altKey && !mod && !e.shiftKey && e.key === 'ArrowLeft' && !mac) return { to: 'command', command: 'back' }
  if (down && e.altKey && !mod && !e.shiftKey && e.key === 'ArrowRight' && !mac) return { to: 'command', command: 'forward' }
  const printable = [...e.key].length === 1
  const text = printable && !e.ctrlKey && !e.metaKey ? (e.key === 'Enter' ? '\r' : e.key) : e.key === 'Enter' ? '\r' : undefined
  const keyCode = VK[e.key] ?? (e.keyCode || (printable ? e.key.toUpperCase().charCodeAt(0) : 0))
  const type = !down ? 'keyUp' : text ? 'keyDown' : 'rawKeyDown'
  let mods = modifiers(e)
  if (swapMeta && e.metaKey) mods = (mods & ~MOD.meta) | MOD.ctrl
  return {
    to: 'page',
    msg: {
      t: 'key',
      type,
      key: e.key,
      code: e.code,
      keyCode: Math.min(keyCode, 255),
      ...(down && text ? { text } : {}),
      modifiers: mods,
      location: e.location,
      autoRepeat: e.repeat,
    },
  }
}

/** The keys a phone's on-screen row sends (they have no text). */
export const PHONE_KEYS = [
  { label: 'Esc', key: 'Escape', code: 'Escape' },
  { label: 'Tab', key: 'Tab', code: 'Tab' },
  { label: '↑', key: 'ArrowUp', code: 'ArrowUp' },
  { label: '↓', key: 'ArrowDown', code: 'ArrowDown' },
  { label: '←', key: 'ArrowLeft', code: 'ArrowLeft' },
  { label: '→', key: 'ArrowRight', code: 'ArrowRight' },
  { label: '⌫', key: 'Backspace', code: 'Backspace' },
  { label: '⏎', key: 'Enter', code: 'Enter' },
] as const

/** keyDown and keyUp of a key (`Ctrl+X`: `tapKey('x', 'KeyX', MOD.ctrl)`). */
export function tapKey(key: string, code: string, mods = 0): KeyMsg[] {
  const keyCode = VK[key] ?? ([...key].length === 1 ? key.toUpperCase().charCodeAt(0) : 0)
  const text = key === 'Enter' ? '\r' : undefined
  const base = { t: 'key' as const, key, code, keyCode, modifiers: mods, location: 0, autoRepeat: false }
  return [{ ...base, type: text ? 'keyDown' : 'rawKeyDown', ...(text ? { text } : {}) }, { ...base, type: 'keyUp' }]
}

// ---------------------------------------------------------------- touch

/** Below this a touch that moved is still a tap (CSS px). */
export const TAP_SLOP = 8

/**
 * A finger's scroll velocity from its last moves (px/ms; newest last), over the last 100 ms:
 * what a fling continues with.
 */
export function flingVelocity(samples: { t: number; x: number; y: number }[], now: number): { vx: number; vy: number } {
  const recent = samples.filter((s) => now - s.t <= 100)
  if (recent.length < 2) return { vx: 0, vy: 0 }
  const a = recent[0]
  const b = recent[recent.length - 1]
  const dt = b.t - a.t
  if (dt <= 0) return { vx: 0, vy: 0 }
  return { vx: (b.x - a.x) / dt, vy: (b.y - a.y) / dt }
}

/** One frame of a fling: the distance to scroll and the velocity left (friction per ms). */
export function flingStep(v: number, dtMs: number, friction = 0.0035): { d: number; v: number } {
  const next = v * Math.exp(-friction * dtMs)
  return { d: ((v + next) / 2) * dtMs, v: Math.abs(next) < 0.02 ? 0 : next }
}

// ---------------------------------------------------------------- naming

/** "github.com/owner/repo" for the URL bar when it is not being edited. */
export function shortUrl(url: string): string {
  try {
    const u = new URL(url)
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return url
    const path = u.pathname === '/' ? '' : u.pathname
    return `${u.host}${path}${u.search}${u.hash}`
  } catch {
    return url
  }
}

export function hostOf(url: string): string {
  try {
    return new URL(url).host || url
  } catch {
    return url
  }
}

/** The tab's name: its title, else its host, else "New page". */
export function tabTitle(t: Pick<BrowserTab, 'title' | 'url'> | null | undefined): string {
  if (!t) return 'Web page'
  const title = t.title.trim()
  if (title && title !== t.url && title !== shortUrl(t.url)) return title
  if (!t.url || t.url === 'about:blank') return 'New page'
  return hostOf(t.url)
}

/** Whether the URL is safe to hand to the system browser. */
export function isWebUrl(url: string): boolean {
  return /^https?:\/\//i.test(url)
}

export function openedByText(o: OpenedBy): string | null {
  if (o.kind === 'agent') return `Opened by ${o.title || 'an agent'}`
  if (o.kind === 'page') return 'Opened by a page'
  return null
}

/** "Claude · clicked e12" while an agent used the page in the last minute; null after. */
export function agentChip(a: AgentUse | null, now: number, windowMs = 60_000): string | null {
  if (!a || now - a.at > windowMs) return null
  return `${a.title || 'Agent'} · ${a.action}`
}

/** What the panel says about a page that went away, and whether it opens it again by itself. */
export function afterClose(reason: CloseReason | null, reopened: number): { close: boolean; reopen: boolean; message: string } {
  switch (reason) {
    case 'closed':
    case 'page':
      return { close: true, reopen: false, message: 'The page was closed.' }
    case 'exited':
      // Once by itself: a browser that keeps exiting is not started over and over.
      return { close: false, reopen: reopened < 1, message: 'The browser stopped.' }
    case 'idle':
      return { close: false, reopen: true, message: 'The page was put away while nobody used it.' }
    case 'stopped':
      return { close: false, reopen: true, message: 'The browser was restarted.' }
    default:
      // The server forgot it (a restart): open it again.
      return { close: false, reopen: reopened < 3, message: 'The page is no longer open.' }
  }
}

/** Order for the phone's list: this project's pages first, then the newest. */
export function sortTabs(tabs: BrowserTab[], projectId: string | null): BrowserTab[] {
  return tabs.slice().sort((a, b) => Number(b.projectId === projectId) - Number(a.projectId === projectId) || b.createdAt - a.createdAt)
}

// ---------------------------------------------------------------- filling from Chrome

export type FillEntry =
  | { kind: 'login'; id: string; label: string }
  | { kind: 'address'; id: string; label: string }
  | { kind: 'note'; label: string }
  | { kind: 'search'; label: string }
  | { kind: 'settings'; label: string }
  | 'separator'

/** The entries of a page's key menu: the logins saved for its site, the addresses, a search of
 * every login, the settings. */
export function fillEntries(menu: FillMenu): FillEntry[] {
  const out: FillEntry[] = []
  if (menu.error) out.push({ kind: 'note', label: menu.error })
  const logins = menu.logins ?? []
  const site = menu.site || 'this site'
  if (logins.length) for (const l of logins) out.push({ kind: 'login', id: l.id, label: l.username || '(no username)' })
  else if (!menu.error) out.push({ kind: 'note', label: `No login saved for ${site}` })
  const addresses = menu.addresses ?? []
  if (addresses.length) {
    out.push('separator')
    for (const a of addresses) out.push({ kind: 'address', id: a.id, label: a.label })
  }
  out.push('separator')
  if ((menu.allLogins ?? 0) > logins.length) out.push({ kind: 'search', label: 'Other saved logins…' })
  out.push({ kind: 'settings', label: 'Fill-in settings…' })
  return out
}
