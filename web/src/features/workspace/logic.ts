// Pure helpers of the Workspace feature (unit-tested in logic.test.ts): card lists,
// paths and links inside a card, labels, the agent prompt and 3D manifest bits.

import type { ViewerKind, WorkspaceCard, WorkspaceStep } from './api'
import type { Compare3DManifest } from './compare3d/manifest'

/** The scope of cards that belong to no project. */
export const HOME = 'home'
/** The Sandbox scope: throwaway cards, not tied to a project (server `store::SANDBOX`). */
export const SANDBOX = 'wb-sandbox'
/** The home panel's view of every scope at once. */
export const ALL = 'all'

/** Home and the Sandbox belong to no project. */
export function isProjectless(scope: string): boolean {
  return scope === HOME || scope === SANDBOX
}

/** The scope the tool window and the phone list show. */
export function listedScope(listScope: 'project' | 'home' | 'sandbox', projectId: string | null): string {
  if (listScope === 'sandbox') return SANDBOX
  return listScope === 'home' || !projectId ? HOME : projectId
}

export function cardPanelId(scope: string, cardId: string): string {
  return `card:${scope}:${cardId}`
}

// ---------------------------------------------------------------- lists

export function matchesQuery(card: WorkspaceCard, query: string): boolean {
  const q = query.trim().toLowerCase()
  if (!q) return true
  const fields = [card.title, card.description, card.category, card.id, card.scopeName]
  return fields.some((f) => f !== undefined && f !== null && f.toLowerCase().includes(q))
}

/** Cards matching the query. Archived ones only show up while searching or when asked for. */
export function visibleCards(cards: WorkspaceCard[], query: string, showArchived: boolean): WorkspaceCard[] {
  const searching = query.trim() !== ''
  return cards.filter((c) => matchesQuery(c, query) && (!c.archived || searching || showArchived))
}

export interface CardGroup {
  key: string
  label: string
  cards: WorkspaceCard[]
}

/** Most recently touched first; on a tie active cards lead, then the title decides. */
export function byFreshness(a: WorkspaceCard, b: WorkspaceCard): number {
  if (a.touchedAt !== b.touchedAt) return b.touchedAt - a.touchedAt
  const activeA = a.status === 'active' ? 0 : 1
  const activeB = b.status === 'active' ? 0 : 1
  if (activeA !== activeB) return activeA - activeB
  return a.title.localeCompare(b.title)
}

/**
 * Pinned cards apart, the rest by category (the category with the freshest card
 * first), or as one list by date when `flat`.
 */
export function groupCards(cards: WorkspaceCard[], flat: boolean): { pinned: WorkspaceCard[]; groups: CardGroup[] } {
  const pinned = cards.filter((c) => c.pinned).sort(byFreshness)
  const rest = cards.filter((c) => !c.pinned).sort(byFreshness)
  if (flat) return { pinned, groups: rest.length ? [{ key: '__date', label: 'By date', cards: rest }] : [] }
  // `rest` is sorted, so a category's first appearance is its freshest card.
  const byKey = new Map<string, CardGroup>()
  for (const card of rest) {
    const key = card.category || 'other'
    let group = byKey.get(key)
    if (!group) {
      group = { key, label: categoryLabel(key), cards: [] }
      byKey.set(key, group)
    }
    group.cards.push(card)
  }
  return { pinned, groups: [...byKey.values()] }
}

export function categoryLabel(category: string): string {
  return category === '' ? 'other' : category.replace(/[-_]+/g, ' ')
}

// ---------------------------------------------------------------- steps and paths

const validStep = (i: number | undefined, count: number): i is number => i !== undefined && Number.isInteger(i) && i >= 0 && i < count

/** The step to show: the one asked for, else the card's preferred one, else the last. */
export function resolveStep(count: number, requested?: number, preferred?: number): number {
  if (validStep(requested, count)) return requested
  if (validStep(preferred, count)) return preferred
  return count - 1
}

/** A card file's URL under its grant: each path segment encoded, `?v=` to bust caches. */
export function fileUrl(base: string, path: string, version?: number | string | null): string {
  const segments = path
    .split('/')
    .filter((s) => s !== '' && s !== '.')
    .map(encodeURIComponent)
  return `${base}${segments.join('/')}${version ? `?v=${version}` : ''}`
}

export function dirOf(path: string): string {
  const slash = path.lastIndexOf('/')
  return slash < 0 ? '' : path.slice(0, slash)
}

export function basename(path: string): string {
  const trimmed = path.replace(/\/+$/, '')
  return trimmed.slice(trimmed.lastIndexOf('/') + 1)
}

// ---------------------------------------------------------------- links

const SCHEME = /^[a-z][a-z0-9+.-]*:/i

/** Applies path segments to a stack of folders; null when `..` climbs above the start. */
function walk(stack: string[], segments: string[]): string[] | null {
  for (const s of segments) {
    if (s === '' || s === '.') continue
    if (s === '..') {
      if (!stack.length) return null
      stack.pop()
    } else {
      stack.push(s)
    }
  }
  return stack
}

/**
 * A reference in the card file at `fromPath` (a link or an image) as a path in the
 * card folder, or null when it points elsewhere: another site, an absolute path, a
 * fragment of the same page, or above the card folder.
 */
export function resolveRelative(fromPath: string, ref: string): string | null {
  if (!ref || ref.startsWith('#') || ref.startsWith('/') || SCHEME.test(ref)) return null
  let path = ref
  const cut = path.search(/[?#]/)
  if (cut >= 0) path = path.slice(0, cut)
  try {
    path = decodeURIComponent(path)
  } catch {
    // Not valid percent-encoding: take the text as it is.
  }
  const start = walk([], dirOf(fromPath).split('/'))
  const stack = start && walk(start, path.split('/'))
  return stack ? stack.join('/') : null
}

/** Points at another site: a scheme (`https:`, `mailto:`…) or protocol-relative `//host`. */
export function isExternalRef(ref: string): boolean {
  const r = ref.trim()
  return r.startsWith('//') || SCHEME.test(r)
}

/**
 * Where a link in a repository card's file goes in its project: cards from a
 * project's own workspace/workspace.json live in `workspace/<folder>/`, and `/…`
 * links start at the project root. Null for other cards, and for links that leave
 * the project or the page.
 */
export function repoLinkPath(card: Pick<WorkspaceCard, 'origin' | 'folder'>, fromPath: string, ref: string): string | null {
  if (card.origin !== 'repo') return null
  if (!ref || ref.startsWith('#') || isExternalRef(ref)) return null
  const resolved = ref.startsWith('/') ? resolveRelative('', ref.replace(/^\/+/, '')) : resolveRelative(`workspace/${card.folder}/${fromPath}`, ref)
  return resolved || null
}

/** A heading's anchor as GitHub makes it: "Get started!" → "get-started". */
export function headingSlug(text: string): string {
  return text
    .trim()
    .toLowerCase()
    .replace(/[^\p{L}\p{M}\p{N}\s_-]/gu, '')
    .replace(/\s/g, '-')
}

/** Where this page is served from: `location`, or a stand-in in tests. */
export interface Here {
  origin: string
  hostname: string
  port: string
  protocol: string
}

const effectivePort = (u: { port: string; protocol: string }) => u.port || (u.protocol === 'https:' ? '443' : '80')

function isLoopbackHost(host: string): boolean {
  return (
    host === 'localhost' ||
    host.endsWith('.localhost') ||
    host === '0.0.0.0' ||
    host === '[::1]' ||
    host === '[::]' ||
    /^127\.\d+\.\d+\.\d+$/.test(host) ||
    // ::ffff:127.x.y.z, as the URL parser writes it.
    /^\[::ffff:7f[0-9a-f]{2}:[0-9a-f]{1,4}\]$/.test(host)
  )
}

/**
 * Validates a link a framed report asked us to open (`workbench:open-link`): an
 * absolute http(s) URL that is not Workbench itself. Opening Workbench, even under
 * another loopback name on the same port, would run the app with a URL the report
 * chose (a `#wbk=` for instance). Returns the normalised URL, or null.
 */
export function externalLinkTarget(href: unknown, here: Here): string | null {
  if (typeof href !== 'string' || href.length > 8192) return null
  let url: URL
  try {
    url = new URL(href)
  } catch {
    return null
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') return null
  if (url.origin === here.origin) return null
  if (effectivePort(url) === effectivePort(here)) {
    const host = url.hostname.toLowerCase()
    if (host === here.hostname.toLowerCase() || isLoopbackHost(host)) return null
  }
  return url.href
}

// ---------------------------------------------------------------- labels

const IMAGE_EXT = /\.(png|jpe?g|gif|webp|avif|svg|bmp|ico)$/i
const VIDEO_EXT = /\.(mp4|webm|mov|m4v|ogv)$/i

export function isImageName(name: string): boolean {
  return IMAGE_EXT.test(name)
}

export function isVideoName(name: string): boolean {
  return VIDEO_EXT.test(name)
}

export function kindLabel(kind: ViewerKind): string {
  switch (kind) {
    case 'html':
      return 'Report'
    case 'markdown':
      return 'Document'
    case 'compare3d':
      return '3D'
    case 'pdf':
      return 'PDF'
    default:
      return kind.charAt(0).toUpperCase() + kind.slice(1)
  }
}

const DAY_MS = 86_400_000

function localMidnight(ms: number): number {
  const d = new Date(ms)
  d.setHours(0, 0, 0, 0)
  return d.getTime()
}

/** "just now", "5 min ago", "today", "yesterday", "6 d ago", then the date. */
export function relativeDay(ms: number, now = Date.now()): string {
  if (!ms) return ''
  // Rounded: a day across a daylight saving change is 23 or 25 hours long.
  const days = Math.round((localMidnight(now) - localMidnight(ms)) / DAY_MS)
  if (days <= 0) {
    const minutes = Math.floor((now - ms) / 60_000)
    if (minutes < 1) return 'just now'
    if (minutes < 60) return `${minutes} min ago`
    return 'today'
  }
  if (days === 1) return 'yesterday'
  if (days < 30) return `${days} d ago`
  return new Date(ms).toLocaleDateString()
}

export function statusTone(status: string): 'success' | 'accent' | 'muted' {
  if (status === 'active') return 'success'
  if (status === 'done') return 'accent'
  return 'muted'
}

export function thumbUrl(card: Pick<WorkspaceCard, 'base' | 'thumb'>): string | null {
  return card.thumb ? fileUrl(card.base, card.thumb) : null
}

/** Changes when the step's file does (for `fileUrl`'s `version`). */
export function stepVersion(step?: Pick<WorkspaceStep, 'mtime'>): number | undefined {
  return step?.mtime ?? undefined
}

// ---------------------------------------------------------------- 3D

export const SHADING_MODES = ['wire', 'solid', 'normals', 'pbr', 'albedo', 'normalMap', 'rough', 'metal'] as const
export type ShadingModeId = (typeof SHADING_MODES)[number]

/**
 * A manifest's `defaultMode` as one of ours. Some manifest writers say `quads`: our
 * wireframe already draws quads wherever the file encodes them.
 */
export function manifestMode(v: unknown): ShadingModeId | undefined {
  if (v === 'quads') return 'wire'
  return typeof v === 'string' && (SHADING_MODES as readonly string[]).includes(v) ? (v as ShadingModeId) : undefined
}

/** A lone .glb/.gltf step as a comparison of one; the model sits next to the manifest URL. */
export function singleModelManifest(path: string, name: string): Compare3DManifest {
  return { title: name, tests: [{ id: 'model', name, kind: 'highpoly', models: [{ file: basename(path), label: name }] }] }
}

// ---------------------------------------------------------------- agent prompt

/** What "Ask agent about this card" pastes into a session; the user finishes the question. */
export function askPrompt(card: WorkspaceCard, step?: WorkspaceStep): string {
  const lines: string[] = [`About the Workspace card "${card.title}" (cardId ${card.id}, scope ${card.scope}).`]
  if (card.description.trim()) lines.push(`Description: ${card.description.trim()}`)
  lines.push(`Card folder: ${card.folderPath}`)
  if (card.steps.length) {
    lines.push('Steps:')
    for (const s of card.steps) lines.push(`${s.index}. ${s.name} (${s.path})`)
  } else {
    lines.push('The card has no steps yet.')
  }
  if (step) lines.push(`I am looking at step ${step.index}, "${step.name}" (${step.path}).`)
  if (card.editable) {
    lines.push(
      'To change the card, use the workspace_* MCP tools: workspace_write_file for its files, workspace_add_step to add a step, workspace_update_card for the title, description or status.',
    )
  } else {
    lines.push("This card comes from the repository's workspace/workspace.json: edit its files in the project itself.")
  }
  lines.push('Question: ')
  return lines.filter((l) => l !== '').join('\n')
}
