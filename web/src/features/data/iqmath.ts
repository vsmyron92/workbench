// What the I/Q plots compute in the page: the ideal constellation points (as the server measures
// against them), pairing I and Q series by their names, colours for shaded images, a dB range that
// does not jump with every update, and max hold. No React and no canvas, so it is tested as it is.

import { formatValue } from './math'
import type { IqKind, IqOpts, Modulation, Signal } from './types'

export const DEFAULT_IQ: IqOpts = { fft: 0, window: '', center: 0, rate: null, symbolRate: null, modulation: '', dbMin: null, dbMax: null, scale: null, style: '', points: 0 }

export const FFT_SIZES = [64, 128, 256, 512, 1024, 2048, 4096, 8192, 16384] as const
export const DEFAULT_FFT = 1024
export const WINDOWS = [
  ['hann', 'Hann'],
  ['hamming', 'Hamming'],
  ['blackman', 'Blackman-Harris'],
  ['flattop', 'Flat top'],
  ['rect', 'Rectangular'],
] as const
export const MODULATIONS: [Modulation, string][] = [
  ['', 'No reference'],
  ['bpsk', 'BPSK'],
  ['qpsk', 'QPSK'],
  ['8psk', '8PSK'],
  ['16qam', '16-QAM'],
  ['64qam', '64-QAM'],
]
export const KIND_LABEL: Record<IqKind, string> = { constellation: 'Constellation', spectrum: 'Spectrum', waterfall: 'Waterfall', eye: 'Eye diagram' }
export const MAX_SIGNALS = 4

/** The ideal points of a modulation at unit mean power (as `ideal` in server/src/data/iq.rs). */
export function idealPoints(m: Modulation): [number, number][] {
  const square = (levels: number[]): [number, number][] => {
    const pts = levels.flatMap((a) => levels.map((b) => [a, b] as [number, number]))
    const p = Math.sqrt(pts.reduce((s, [a, b]) => s + a * a + b * b, 0) / pts.length)
    return pts.map(([a, b]) => [a / p, b / p])
  }
  const h = Math.SQRT1_2
  switch (m) {
    case 'bpsk':
      return [
        [1, 0],
        [-1, 0],
      ]
    case 'qpsk':
      return [
        [h, h],
        [-h, h],
        [-h, -h],
        [h, -h],
      ]
    case '8psk':
      return Array.from({ length: 8 }, (_, k) => [Math.cos((k * Math.PI) / 4), Math.sin((k * Math.PI) / 4)])
    case '16qam':
      return square([-3, -1, 1, 3])
    case '64qam':
      return square([-7, -5, -3, -1, 1, 3, 5, 7])
    default:
      return []
  }
}

/** Where the ideal points fall among the samples: at the measured power, turned by the measured phase. */
export function referencePoints(m: Modulation, scale: number, phaseDeg: number): [number, number][] {
  const a = (phaseDeg * Math.PI) / 180
  const c = Math.cos(a)
  const s = Math.sin(a)
  return idealPoints(m).map(([x, y]) => [(x * c - y * s) * scale, (x * s + y * c) * scale])
}

// ---------------------------------------------------------------- pairing series

const SUFFIX = /^(.*?)[\s._:/-]*(i|q|in[\s._-]?phase|quadrature|re|im|real|imag)$/i

function partOf(name: string): { stem: string; part: 'i' | 'q' } | null {
  const m = SUFFIX.exec(name.trim())
  if (!m) return null
  const word = m[2].toLowerCase()
  const part = word === 'i' || word === 're' || word === 'real' || word.startsWith('in') ? 'i' : 'q'
  // `I` alone is a stem of nothing: fine, it pairs with `Q` alone.
  return { stem: m[1].toLowerCase(), part }
}

/**
 * I and Q series paired by their names (`rx I`/`rx Q`, `ch1_re`/`ch1_im`, `I`/`Q`), in the order
 * given; a series with no partner is a real signal. Two names that do not say which is which are
 * taken in the order given.
 */
export function pairIq(names: string[]): Pick<Signal, 'i' | 'q'>[] {
  const parts = names.map((n) => ({ n, p: partOf(n) }))
  const used = new Set<string>()
  const out: Pick<Signal, 'i' | 'q'>[] = []
  for (const { n, p } of parts) {
    if (used.has(n)) continue
    if (p) {
      const mate = parts.find((o) => !used.has(o.n) && o.n !== n && o.p && o.p.stem === p.stem && o.p.part !== p.part)
      if (mate) {
        used.add(n)
        used.add(mate.n)
        out.push(p.part === 'i' ? { i: n, q: mate.n } : { i: mate.n, q: n })
        continue
      }
    }
    used.add(n)
    out.push({ i: n, q: '' })
  }
  // Two series whose names say nothing: the first is I, the second Q.
  if (names.length === 2 && out.length === 2 && out.every((s) => !s.q)) return [{ i: names[0], q: names[1] }]
  return out
}

export const signalLabel = (s: Pick<Signal, 'i' | 'q'>) => (s.q ? `${s.i} / ${s.q}` : s.i)

// ---------------------------------------------------------------- colours

export type Rgb = [number, number, number]

let probe: CanvasRenderingContext2D | null | undefined

/** A CSS colour as red, green and blue (hex and rgb() directly; anything else through a canvas). */
export function parseColor(css: string): Rgb | null {
  const s = css.trim()
  let m = /^#([0-9a-f]{3,8})$/i.exec(s)
  if (m) {
    let h = m[1]
    if (h.length === 3 || h.length === 4) h = h.slice(0, 3).split('').map((c) => c + c).join('')
    if (h.length >= 6) return [parseInt(h.slice(0, 2), 16), parseInt(h.slice(2, 4), 16), parseInt(h.slice(4, 6), 16)]
    return null
  }
  m = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)/i.exec(s)
  if (m) return [Number(m[1]), Number(m[2]), Number(m[3])]
  if (typeof document === 'undefined') return null
  if (probe === undefined) probe = document.createElement('canvas').getContext('2d', { willReadFrequently: true })
  if (!probe) return null
  probe.clearRect(0, 0, 1, 1)
  probe.fillStyle = '#000'
  probe.fillStyle = s
  probe.fillRect(0, 0, 1, 1)
  const d = probe.getImageData(0, 0, 1, 1).data
  return [d[0], d[1], d[2]]
}

const mix = (a: Rgb, b: Rgb, t: number): Rgb => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]

/**
 * 256 colours (RGBA) for shades 0–255 of one hue: 0 is empty (transparent); then the hue fades in
 * over the surface and, at the top, brightens toward the text colour. One hue, and lightness only
 * ever moves one way, in a dark theme and a light one.
 */
export function shadeRamp(hue: Rgb, surface: Rgb, text: Rgb, opaque: boolean): Uint8ClampedArray {
  const out = new Uint8ClampedArray(256 * 4)
  const KNEE = 0.72
  for (let v = 1; v < 256; v++) {
    const t = (v - 1) / 254
    let c: Rgb
    let a = 1
    if (t <= KNEE) {
      const u = t / KNEE
      if (opaque) c = mix(surface, hue, 0.08 + 0.92 * u)
      else {
        c = hue
        a = 0.16 + 0.84 * u
      }
    } else c = mix(hue, text, ((t - KNEE) / (1 - KNEE)) * 0.7)
    out.set([c[0], c[1], c[2], Math.round(a * 255)], v * 4)
  }
  return out
}

/** Base64 to bytes. */
export function fromBase64(s: string | undefined): Uint8Array {
  if (!s) return new Uint8Array(0)
  const bin = atob(s)
  const out = new Uint8Array(bin.length)
  for (let k = 0; k < bin.length; k++) out[k] = bin.charCodeAt(k)
  return out
}

// ---------------------------------------------------------------- spectra

/** A dB range around what is drawn: kept while it still fits, so the axis does not jump with every update. */
export function steadyDbRange(prev: [number, number] | null, lo: number, hi: number): [number, number] {
  if (!Number.isFinite(lo) || !Number.isFinite(hi)) return prev ?? [-100, 0]
  // (+ 0: no −0 on the axis.)
  const want: [number, number] = [Math.floor((lo - 6) / 10) * 10 + 0, Math.ceil((hi + 6) / 10) * 10 + 0]
  if (want[1] - want[0] < 20) want[0] = want[1] - 20
  if (!prev) return want
  const fits = lo - 3 >= prev[0] && hi + 3 <= prev[1]
  const tooWide = prev[1] - prev[0] > (want[1] - want[0]) * 1.6
  return fits && !tooWide ? prev : want
}

/** The higher of each bin of `held` and `next` (a new shape starts over). */
export function holdMax(held: number[] | null | undefined, next: number[]): number[] {
  if (!held || held.length !== next.length) return next.slice()
  return next.map((v, k) => (v > held[k] ? v : held[k]))
}

/** A frequency with its prefix, to a precision that tells neighbouring bins apart. */
export function formatHz(hz: number, resolution = 0): string {
  if (!Number.isFinite(hz)) return '—'
  const a = Math.abs(hz)
  // Enough digits for the resolution at this magnitude: 915.0125 MHz with 100 Hz bins.
  const digits = resolution > 0 && a > 0 ? Math.min(12, Math.max(4, Math.ceil(Math.log10(a / resolution)) + 1)) : 6
  return formatValue(hz, 'Hz', digits)
}

/** The unit of a power axis: dBFS for unitless samples (full scale 1), dBV and dBmV for volts. */
export function dbUnit(unit: string): string {
  const u = unit.trim()
  if (!u) return 'dBFS'
  if (/^[mµuμn]?V$/.test(u)) return `dB${u.replace('u', 'µ').replace('μ', 'µ')}`
  return 'dB'
}

export function db(x: number | undefined, digits = 1): string {
  return x === undefined || !Number.isFinite(x) ? '—' : `${x.toFixed(digits)} dB`
}

// ---------------------------------------------------------------- numbers people type

const SI: Record<string, number> = { '': 1, p: 1e-12, n: 1e-9, u: 1e-6, µ: 1e-6, μ: 1e-6, m: 1e-3, k: 1e3, K: 1e3, M: 1e6, G: 1e9, T: 1e12 }

/**
 * "915M", "2.4e6", "915 MHz", "250 kBd", "1,000,000" as a number; null when it is not one. `large`:
 * the value is a frequency or a rate, so a lower-case m (915mhz) is mega, as nobody means millihertz.
 */
export function parseSi(text: string, large = true): number | null {
  const s = text
    .trim()
    .replace(/,/g, '')
    .replace(/\s*(hz|bd|baud|sps|s\/s|sym\/s|samples?\/s|symbols?\/s)$/i, '')
  const m = /^([-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)\s*([pnuµμmkKMGT]?)$/.exec(s)
  if (!m) return null
  const prefix = large && m[2] === 'm' ? 'M' : m[2]
  const v = Number(m[1]) * SI[prefix]
  return Number.isFinite(v) ? v : null
}

/** A rate with its prefix: 2.4 MS/s, 250 kBd, 915 MHz. */
export function formatRate(v: number | null | undefined, unit: 'Hz' | 'Bd' | 'S/s'): string {
  if (v === null || v === undefined || !Number.isFinite(v)) return '—'
  return formatValue(v, 'Hz', 6).replace(/Hz$/, unit)
}

/** A file a SDR or GNU Radio writes: binary samples with no times (SigMF carries its own description). */
export function isIqRecording(path: string): { sigmf: boolean; knownType: boolean } | null {
  const p = path.trim().toLowerCase()
  if (p.endsWith('.sigmf-data') || p.endsWith('.sigmf-meta')) return { sigmf: true, knownType: true }
  if (/\.(cfile|cf32|fc32|cf64|fc64|cs16|ci16|sc16|cs8|ci8|sc8|cu8)$/.test(p)) return { sigmf: false, knownType: true }
  if (/\.(iq|raw|bin|dat8|complex)$/.test(p)) return { sigmf: false, knownType: false }
  return null
}
