// Pure parts of the 3D comparison (unit-tested in manifest.test.ts): the manifest
// format and its validation, where its files are, and the text around the panes.

import { manifestMode, type ShadingModeId } from '../logic'

export interface Compare3DModel {
  /** The .glb/.gltf, relative to the manifest. */
  file: string
  label: string
  /** An image shown before the name, relative to the manifest. */
  logo?: string
  note?: string
  /** CSS colour of the name. */
  accent?: string
  /** Degrees about the vertical axis, applied before the model is measured. */
  rotationY?: number
  /** The cover name shown while names are hidden (blind comparisons). */
  alias?: string
}

export interface Compare3DTest {
  id: string
  name: string
  kind?: 'lowpoly' | 'highpoly'
  defaultMode?: ShadingModeId
  note?: string
  /** The reference image the models were made from, relative to the manifest. */
  input?: string
  models: Compare3DModel[]
}

export interface Compare3DManifest {
  title?: string
  tests: Compare3DTest[]
}

type Json = Record<string, unknown>

const isObject = (v: unknown): v is Json => typeof v === 'object' && v !== null && !Array.isArray(v)
const text = (v: unknown): string | undefined => (typeof v === 'string' && v !== '' ? v : undefined)

/** Copies the optional fields that have the right type; a manifest is untrusted JSON. */
function optional<T extends object>(out: T, fields: Partial<T>): T {
  for (const [k, v] of Object.entries(fields)) if (v !== undefined) (out as Json)[k] = v
  return out
}

function parseModel(v: unknown): Compare3DModel | null {
  if (!isObject(v) || typeof v.file !== 'string') return null
  return optional<Compare3DModel>(
    { file: v.file, label: String(v.label ?? v.file) },
    {
      logo: text(v.logo),
      note: text(v.note),
      accent: text(v.accent),
      rotationY: typeof v.rotationY === 'number' && Number.isFinite(v.rotationY) ? v.rotationY : undefined,
      alias: text(v.alias),
    },
  )
}

function parseTest(v: unknown, index: number): Compare3DTest | null {
  if (!isObject(v) || !Array.isArray(v.models)) return null
  const models = v.models.map(parseModel).filter((m): m is Compare3DModel => m !== null)
  if (!models.length) return null
  return optional<Compare3DTest>(
    { id: String(v.id ?? index), name: String(v.name ?? `Test ${index + 1}`), models },
    {
      kind: v.kind === 'lowpoly' || v.kind === 'highpoly' ? v.kind : undefined,
      defaultMode: manifestMode(v.defaultMode),
      note: text(v.note),
      input: text(v.input),
    },
  )
}

/** Validates a comparison manifest; throws with a message fit for the user. */
export function parseManifest(v: unknown): Compare3DManifest {
  if (!isObject(v) || !Array.isArray(v.tests) || !v.tests.length) throw new Error('The manifest has no tests')
  const tests = v.tests.map(parseTest).filter((t): t is Compare3DTest => t !== null)
  if (!tests.length) throw new Error('No test in the manifest lists a model file')
  return typeof v.title === 'string' ? { title: v.title, tests } : { tests }
}

/** The mode a test opens in: its own, else wireframe for low-poly work, else textured. */
export function initialMode(test: Pick<Compare3DTest, 'defaultMode' | 'kind'>): ShadingModeId {
  return test.defaultMode ?? (test.kind === 'lowpoly' ? 'wire' : 'pbr')
}

/**
 * The URL of a file the manifest names, resolved against the manifest's own URL, or
 * null when it would leave this origin (card files are served from `/view/<grant>/…`
 * here; a manifest does not get to make the app load things from elsewhere). `raw`
 * takes `ref` as a file path rather than a URL reference, so `#` or `%` in a name
 * stay part of it.
 */
export function assetUrl(ref: string, manifestUrl: string, pageUrl: string, raw = false): string | null {
  try {
    const base = new URL(manifestUrl, pageUrl)
    const url = new URL(raw ? ref.split('/').map(encodeURIComponent).join('/') : ref, base)
    return url.origin === base.origin ? url.pathname + url.search : null
  } catch {
    return null
  }
}

export interface ModelNumbers {
  triangles: number
  vertices: number
  meshes: number
  /** Largest texture edge in pixels; 0 when untextured. */
  textureSize: number
}

const count = (n: number) => n.toLocaleString('en-US')

/** "12,480 tris · 6,302 verts · 3 meshes · 2K tex" */
export function statsText(s: ModelNumbers): string {
  const tex = !s.textureSize ? 'untextured' : s.textureSize % 1024 === 0 ? `${s.textureSize / 1024}K tex` : `${s.textureSize}px tex`
  return [`${count(s.triangles)} tris`, `${count(s.vertices)} verts`, `${count(s.meshes)} ${s.meshes === 1 ? 'mesh' : 'meshes'}`, tex].join(' · ')
}
