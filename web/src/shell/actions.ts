// Imperative shell actions any feature can call: open/close/focus panels, show
// tool windows, toasts and dialogs.

import type { DockviewApi, DockviewGroupPanel } from 'dockview-react'
import { create } from 'zustand'
import { api as http, ApiError } from '@/api/client'
import { useUi } from '@/state/store'
import type { Side } from './types'

// ---------------------------------------------------------------- panels

let dockApi: DockviewApi | null = null
/** Opens requested before the desktop dock exists (startup), replayed once it does. */
const pending: OpenPanelOptions[] = []
const MAX_PENDING = 20

/** Set by the phone shell: shows a panel as a mobile tab when some tab can. */
type MobileRouter = (panel: { kind: string; id: string; title?: string; params: Record<string, unknown> }) => boolean
let mobileRouter: MobileRouter | null = null

export function setDockApi(api: DockviewApi | null) {
  dockApi = api
  if (api) pending.splice(0).forEach((o) => openPanel(o))
}

/** The phone layout is mounted: `openPanel` goes to its tabs instead of a dock. */
export function setMobileRouter(router: MobileRouter | null) {
  mobileRouter = router
  if (router) {
    pending.length = 0
    columnPending.length = 0
  }
}

/**
 * Panel kinds the agents column shows (desktop): agent sessions and terminals live in a
 * column of their own, left of the workspace area, not in the dock.
 */
const COLUMN_KINDS = new Set(['terminal', 'agents.home'])

export function isColumnKind(kind: string): boolean {
  return COLUMN_KINDS.has(kind)
}

/** What the column does for `openPanel`, `closePanel`, `focusPanel` and `isPanelOpen`. */
export interface ColumnHost {
  /** Show the panel as a tab of the column; `focus: false` adds it without selecting it. */
  open: (panel: { kind: string; id: string; title?: string; params: Record<string, unknown>; focus: boolean }) => void
  /** Remove the tab (the terminal itself is not stopped). */
  close: (id: string) => void
  isOpen: (id: string) => boolean
}

let columnHost: ColumnHost | null = null
/** Column panels requested before the column is mounted (startup), replayed once it is. */
const columnPending: Parameters<ColumnHost['open']>[0][] = []

/** The agents column is mounted (desktop): its panels go there. */
export function setColumnHost(host: ColumnHost | null) {
  columnHost = host
  if (host) columnPending.splice(0).forEach((p) => host.open(p))
}

export function isMobileShell() {
  return mobileRouter !== null
}

export function getDockApi() {
  return dockApi
}

export interface OpenPanelOptions {
  /** Panel kind registered by a feature (see docs/ARCHITECTURE.md#panels). */
  kind: string
  /** Stable id; reopening the same id focuses the existing tab. Default: kind + params. */
  id?: string
  title?: string
  params?: Record<string, unknown>
  /**
   * 'auto' (default): the group used last (terminals and the agents home go to the
   * agents column whatever this says). 'active': the active group.
   * 'right' | 'below': split the active group.
   */
  position?: 'auto' | 'active' | 'right' | 'below'
  /** Focus the panel (default true). */
  focus?: boolean
}

function defaultId(kind: string, params?: Record<string, unknown>) {
  return params && Object.keys(params).length ? `${kind}:${JSON.stringify(params)}` : kind
}

let lastGroup: string | null = null

export function noteActiveGroup(g: DockviewGroupPanel | undefined) {
  if (g?.panels.length) lastGroup = g.id
}

/**
 * Open (or focus) a panel. Returns the panel id. On a phone, a mobile tab that can
 * show the panel is selected instead; panels no tab shows are not opened there.
 */
export function openPanel(o: OpenPanelOptions): string {
  const id = o.id ?? defaultId(o.kind, o.params)
  const api = dockApi
  if (mobileRouter) {
    if (!mobileRouter({ kind: o.kind, id, title: o.title, params: o.params ?? {} }) && o.focus !== false) {
      toast('info', `${o.title ?? o.kind} opens on the desktop`)
    }
    return id
  }
  if (COLUMN_KINDS.has(o.kind)) {
    const panel = { kind: o.kind, id, title: o.title, params: o.params ?? {}, focus: o.focus !== false }
    if (columnHost) columnHost.open(panel)
    else {
      if (columnPending.length >= MAX_PENDING) columnPending.shift()
      columnPending.push(panel)
    }
    return id
  }
  // A panel of the dock needs the workspace window to be seen.
  if (o.focus !== false) useUi.getState().setWorkOpen(true)
  if (!api) {
    if (pending.length >= MAX_PENDING) pending.shift()
    pending.push({ ...o, id })
    return id
  }
  const existing = api.getPanel(id)
  if (existing) {
    if (o.params) existing.api.updateParameters(o.params)
    if (o.title) existing.api.setTitle(o.title)
    if (o.focus !== false) existing.api.setActive()
    return id
  }
  const base = { id, component: o.kind, title: o.title ?? o.kind, params: o.params ?? {}, inactive: o.focus === false }
  const pos = o.position ?? 'auto'
  if (pos === 'right' || pos === 'below') {
    const ref = api.activePanel
    api.addPanel(ref ? { ...base, position: { referencePanel: ref.id, direction: pos } } : base)
  } else if (pos === 'active' || api.groups.length === 0) {
    api.addPanel(base)
  } else {
    const g = api.groups.find((x) => x.id === lastGroup) ?? api.activeGroup ?? api.groups[0]
    api.addPanel({ ...base, position: { referenceGroup: g } })
    lastGroup = g.id
  }
  return id
}

export function closePanel(id: string) {
  columnHost?.close(id)
  const p = dockApi?.getPanel(id)
  if (p) dockApi!.removePanel(p)
}

/** A panel of the dock that a person (or `closePanel`) closed. */
export interface ClosedPanel {
  id: string
  kind: string
  params: Record<string, unknown>
}

const closedListeners = new Map<string, Set<(p: ClosedPanel) => void>>()

/**
 * Call `fn` when a dock panel of `kind` is closed: its tab's ×, Close Others, `closePanel`.
 * Not when the dock is cleared to show another project's layout, nor when the page unloads:
 * those panels come back with the layout. For what a panel owns on the server (a page of
 * Workbench's browser).
 */
export function onPanelClosed(kind: string, fn: (p: ClosedPanel) => void): () => void {
  let set = closedListeners.get(kind)
  if (!set) closedListeners.set(kind, (set = new Set()))
  set.add(fn)
  return () => set!.delete(fn)
}

/** The dock lost a panel for good (shell/Dock.tsx). */
export function notePanelClosed(p: ClosedPanel) {
  closedListeners.get(p.kind)?.forEach((fn) => {
    try {
      fn(p)
    } catch (e) {
      console.error(`panel close listener of ${p.kind} failed`, e)
    }
  })
}

export function focusPanel(id: string): boolean {
  const p = dockApi?.getPanel(id)
  p?.api.setActive()
  return !!p
}

export function isPanelOpen(id: string): boolean {
  return !!dockApi?.getPanel(id) || !!columnHost?.isOpen(id)
}

// ---------------------------------------------------------------- tool windows

/** Show a tool window by id (looked up in the feature registry for its side). */
export function showToolWindow(id: string, side?: Side) {
  const s = side ?? toolWindowSides.get(id)
  if (s) useUi.getState().showToolWindow(s, id)
}

export const toolWindowSides = new Map<string, Side>()

// ---------------------------------------------------------------- toasts

export type ToastLevel = 'info' | 'success' | 'warning' | 'error'

export interface ToastAction {
  label: string
  run: () => void
  variant?: 'primary' | 'danger'
}

export interface Toast {
  id: number
  level: ToastLevel
  message: string
  detail?: string
  /** Text shown whole in monospace on its own lines (e.g. the command a request runs). */
  code?: string
  action?: { label: string; run: () => void }
  /** Several buttons in a row (after `action`), e.g. Allow / Deny. */
  actions?: ToastAction[]
  /** ms; 0 = sticky */
  timeout: number
}

interface ToastState {
  toasts: Toast[]
  push: (t: Omit<Toast, 'id'>) => number
  dismiss: (id: number) => void
}

let toastSeq = 1
export const useToasts = create<ToastState>()((set) => ({
  toasts: [],
  push: (t) => {
    const id = toastSeq++
    set((s) => ({ toasts: [...s.toasts.slice(-4), { ...t, id }] }))
    if (t.timeout > 0) window.setTimeout(() => set((s) => ({ toasts: s.toasts.filter((x) => x.id !== id) })), t.timeout)
    return id
  },
  dismiss: (id) => set((s) => ({ toasts: s.toasts.filter((x) => x.id !== id) })),
}))

export function toast(
  level: ToastLevel,
  message: string,
  opts: { detail?: string; code?: string; action?: Toast['action']; actions?: ToastAction[]; timeout?: number } = {},
) {
  return useToasts.getState().push({
    level,
    message,
    detail: opts.detail,
    code: opts.code,
    action: opts.action,
    actions: opts.actions,
    timeout: opts.timeout ?? (level === 'error' ? 9000 : 4500),
  })
}

/** Remove a toast before its time (e.g. what it asked about was settled elsewhere). */
export function dismissToast(id: number) {
  useToasts.getState().dismiss(id)
}

/** Toast an error from a failed request. */
export function toastError(e: unknown, prefix?: string) {
  const msg = e instanceof Error ? e.message : String(e)
  toast('error', prefix ? `${prefix}: ${msg}` : msg)
}

// ---------------------------------------------------------------- dialogs

export interface ConfirmOptions {
  title: string
  message?: string
  confirmLabel?: string
  danger?: boolean
  /** Require typing this text to enable the confirm button (deploys to production). */
  typed?: string
}

export interface PromptOptions {
  title: string
  label?: string
  initial?: string
  placeholder?: string
  multiline?: boolean
  confirmLabel?: string
  /** Offer a folder browser that fills the field (a directory on the Workbench computer). */
  browse?: boolean
}

type Dialog =
  | { kind: 'confirm'; opts: ConfirmOptions; resolve: (v: boolean) => void }
  | { kind: 'prompt'; opts: PromptOptions; resolve: (v: string | null) => void }

export const useDialogs = create<{ current: Dialog | null; set: (d: Dialog | null) => void }>()((set) => ({
  current: null,
  set: (d) => set({ current: d }),
}))

export function confirmDialog(opts: ConfirmOptions): Promise<boolean> {
  return new Promise((resolve) => useDialogs.getState().set({ kind: 'confirm', opts, resolve }))
}

export function promptDialog(opts: PromptOptions): Promise<string | null> {
  return new Promise((resolve) => useDialogs.getState().set({ kind: 'prompt', opts, resolve }))
}

// ---------------------------------------------------------------- common actions

/** Open Settings, at a section when given (`projects`, `agents`, `integrations`, `secrets`, `raw`…). */
export function openSettings(section?: string) {
  openPanel({ kind: 'settings', id: 'settings', title: 'Settings', params: section ? { section } : {} })
}

/** Ask for a directory and add it as a project (project switcher, palette, first-run banner). A missing directory is created after a confirmation. */
export async function addProjectInteractive() {
  const path = await promptDialog({
    title: 'Add project',
    label: 'Directory (absolute or ~/…). A new one is created.',
    placeholder: '~/workspace/my-app',
    browse: true,
  })
  if (!path) return
  try {
    let r: { id: string | null }
    try {
      r = await http.post<{ id: string | null }>('/api/projects', { path })
    } catch (e) {
      if (!(e instanceof ApiError) || e.code !== 'not_found') throw e
      const ok = await confirmDialog({ title: 'Create directory?', message: `${path} does not exist. Create it and add it as a project?`, confirmLabel: 'Create' })
      if (!ok) return
      r = await http.post<{ id: string | null }>('/api/projects', { path, create: true })
    }
    if (r.id) useUi.getState().setProject(r.id)
    toast('success', 'Project added')
  } catch (e) {
    toastError(e)
  }
}
