// The pages of Workbench's browser, kept current by the server's `browser.tabs` events (the
// whole list, a few times a second at most) and `browser.closed` (why one went away).

import { create } from 'zustand'
import { api } from '@/api/client'
import { subscribe } from '@/api/events'
import type { BrowserTab, CloseReason, FillMenu, NavAction, SavedLogin } from './types'

interface BrowserStore {
  tabs: BrowserTab[]
  /** The first list has arrived: a page missing from it is gone. */
  loaded: boolean
  /** Why each page that went away did (by id). */
  closed: Record<string, CloseReason>
  /** Phone: the page shown in the Web tab. */
  mobileTab: string | null
  setMobileTab: (id: string | null) => void
}

export const useBrowser = create<BrowserStore>()((set) => ({
  tabs: [],
  loaded: false,
  closed: {},
  mobileTab: null,
  setMobileTab: (id) => set({ mobileTab: id }),
}))

export function useTab(id: string | null | undefined): BrowserTab | null {
  return useBrowser((s) => (id ? (s.tabs.find((t) => t.id === id) ?? null) : null))
}

function setTabs(tabs: BrowserTab[]) {
  useBrowser.setState({ tabs, loaded: true })
}

/** A page the server answered with: shown at once, before the next `browser.tabs`. */
export function upsertTab(tab: BrowserTab) {
  useBrowser.setState((s) => ({ tabs: s.tabs.some((t) => t.id === tab.id) ? s.tabs.map((t) => (t.id === tab.id ? tab : t)) : [...s.tabs, tab] }))
}

export async function loadTabs(): Promise<void> {
  try {
    setTabs(await api.get<BrowserTab[]>('/api/browser/tabs'))
  } catch {
    /* an older server, or the feature is off: no pages */
    useBrowser.setState({ loaded: true })
  }
}

let installed = false

export function installBrowserEvents(): () => void {
  if (installed) return () => {}
  installed = true
  void loadTabs()
  const offs = [
    subscribe('browser.tabs', (ev) => {
      const tabs = (ev.data as { tabs?: BrowserTab[] } | null)?.tabs
      if (Array.isArray(tabs)) setTabs(tabs)
    }),
    subscribe('browser.closed', (ev) => {
      const d = ev.data as { id?: string; reason?: CloseReason } | null
      if (!d?.id) return
      useBrowser.setState((s) => ({ closed: { ...s.closed, [d.id!]: d.reason ?? 'closed' }, tabs: s.tabs.filter((t) => t.id !== d.id) }))
    }),
    // Missed events (the socket was down): ask for the list again.
    subscribe('resync', () => void loadTabs()),
  ]
  return () => {
    installed = false
    offs.forEach((off) => off())
  }
}

// ---------------------------------------------------------------- requests

export async function openTab(url: string, projectId: string | null): Promise<BrowserTab> {
  const tab = await api.post<BrowserTab>('/api/browser/tabs', { url, projectId })
  upsertTab(tab)
  return tab
}

export async function closeTab(id: string): Promise<void> {
  useBrowser.setState((s) => ({ tabs: s.tabs.filter((t) => t.id !== id), closed: { ...s.closed, [id]: 'closed' } }))
  try {
    await api.del(`/api/browser/tabs/${encodeURIComponent(id)}`)
  } catch {
    /* gone already */
  }
}

export async function navigate(id: string, to: { url: string } | { action: NavAction }): Promise<BrowserTab> {
  const tab = await api.post<BrowserTab>(`/api/browser/tabs/${encodeURIComponent(id)}/navigate`, to)
  upsertTab(tab)
  return tab
}

// ---------------------------------------------------------------- filling from Chrome

/** What the page's key menu offers (ids and labels: never a password). */
export function getFillMenu(tabId: string): Promise<FillMenu> {
  return api.get<FillMenu>(`/api/browser/tabs/${encodeURIComponent(tabId)}/fill`)
}

/** Every saved login whose site or username holds `q` (at most 50). */
export async function searchLogins(q: string): Promise<SavedLogin[]> {
  return (await api.get<{ logins: SavedLogin[] }>(`/api/browser/logins?q=${encodeURIComponent(q)}`)).logins
}

export interface FillBody {
  login?: string
  address?: string
  /** The page's origin the choice was made for: nothing is filled if it is elsewhere now. */
  origin?: string | null
  /** Answers an agent's request. */
  ask?: string
  deny?: boolean
}

/** Fill a saved login or address into the page (the server decrypts and fills it). */
export function fillPage(tabId: string, body: FillBody): Promise<{ ok?: boolean; message?: string | null }> {
  return api.post(`/api/browser/tabs/${encodeURIComponent(tabId)}/fill`, body)
}
