// Draws an I/Q plot on a canvas from what the server analysed (`POST …/data/iq`): a constellation
// (Q against I, shaded by how many samples fall in each cell), a spectrum (dB against frequency),
// a waterfall (spectra over time, newest at the top) or an eye diagram (the signal folded over two
// symbol periods). No React in here, so the readout under the pointer uses the geometry drawn.
//
// Colour: each signal keeps its chart colour (`--plot-N`). A shaded image is that one hue, fading
// in over the surface and brightening toward the text colour where it is densest; the waterfall
// says what its shades mean on a scale beside it. Axes, grid and reference points are in the
// theme's neutral inks.

import type { DrawTheme } from './draw'
import { dbUnit, formatHz, fromBase64, parseColor, referencePoints, shadeRamp, type Rgb } from './iqmath'
import { axisFormat, formatTimeExact, formatTimeTick, formatValue, niceTicks, timeTicks } from './math'
import type { ConstellationStyle, IqKind, IqResult, Modulation } from './types'

export interface IqDrawSignal {
  /** 1–8: `--plot-N`. */
  color: number
  label: string
  /** Has a Q series (an eye of a complex signal has two panes). */
  complex: boolean
  result: IqResult | undefined
  /** Spectrum: the highest of each column since max hold was turned on. */
  hold?: number[] | null
}

export interface IqModel {
  kind: IqKind
  width: number
  height: number
  dpr: number
  theme: DrawTheme
  signals: IqDrawSignal[]
  /** RF centre frequency, added to every frequency. */
  center: number
  modulation: Modulation
  /** Constellation: dots or vector (density draws the shades the server sent). */
  style: ConstellationStyle
  /** Spectrum: the power axis. */
  dbRange: [number, number]
  /** The values' unit (of the first signal). */
  unit: string
  wall: boolean
  symbolRate: number | null
  /** Shown over the plot while there is nothing to draw. */
  empty: string | null
}

export interface Rect {
  x0: number
  x1: number
  y0: number
  y1: number
}

export interface IqLayout {
  kind: IqKind
  /** Where the data is drawn: one pane, or the eye's I and Q panes. */
  panes: Rect[]
  /** The waterfall's colour scale. */
  bar: Rect | null
}

const PAD = { left: 62, right: 14, top: 20, bottom: 26 }
/** A constellation keeps room right of it for the I axis's title. */
const CONST_RIGHT = 34
const WF = { left: 78, right: 76 }
const EYE_GAP = 18

/** Where an I/Q plot of `kind` draws in a `width` × `height` canvas (the data's size does not change it). */
export function iqLayout(kind: IqKind, width: number, height: number, complex: boolean): IqLayout {
  const top = PAD.top
  const bottom = Math.max(top + 20, height - PAD.bottom)
  if (kind === 'constellation') {
    const room = Math.max(20, width - PAD.left - CONST_RIGHT)
    const side = Math.max(20, Math.min(room, bottom - top))
    const x0 = PAD.left + Math.max(0, (room - side) / 2)
    return { kind, panes: [{ x0, x1: x0 + side, y0: top, y1: top + side }], bar: null }
  }
  if (kind === 'waterfall') {
    const x0 = WF.left
    const x1 = Math.max(x0 + 20, width - WF.right)
    return { kind, panes: [{ x0, x1, y0: top, y1: bottom }], bar: { x0: x1 + 12, x1: x1 + 22, y0: top, y1: bottom } }
  }
  const x0 = PAD.left
  const x1 = Math.max(x0 + 20, width - PAD.right)
  if (kind === 'eye' && complex) {
    const h = Math.max(20, (bottom - top - EYE_GAP) / 2)
    return { kind, panes: [{ x0, x1, y0: top, y1: top + h }, { x0, x1, y0: top + h + EYE_GAP, y1: top + 2 * h + EYE_GAP }], bar: null }
  }
  return { kind, panes: [{ x0, x1, y0: top, y1: bottom }], bar: null }
}

/** The size to ask the server's analysis for: the pane in CSS pixels. */
export function askSize(l: IqLayout): { width: number; height: number } {
  const p = l.panes[0]
  return { width: Math.max(16, Math.round(p.x1 - p.x0)), height: Math.max(16, Math.round(p.y1 - p.y0)) }
}

/** What the axes span, from what the server returned. */
export interface IqScales {
  /** Constellation and eye: half the value axis. */
  range: number
  /** Spectrum and waterfall: the frequencies across (absolute: the centre added). */
  f0: number
  f1: number
  /** Waterfall: the times down (newest at the top) and the shades' dB. */
  t0: number
  t1: number
  shade: [number, number]
  /** Spectrum: the power axis. */
  db: [number, number]
}

export function iqScales(m: Pick<IqModel, 'signals' | 'center' | 'dbRange' | 'kind'>): IqScales {
  const rs = m.signals.map((s) => s.result).filter((r): r is IqResult => !!r && !r.missing && !r.note)
  const range = Math.max(0, ...rs.map((r) => r.range ?? 0)) || 1
  const spec = rs.find((r) => r.df !== undefined && r.f0 !== undefined && (r.db?.length || r.cols))
  let f0 = m.center - 0.5
  let f1 = m.center + 0.5
  if (spec) {
    const cols = spec.db?.length ?? spec.cols ?? 1
    f0 = m.center + spec.f0! - spec.df! / 2
    f1 = m.center + spec.f0! + (cols - 0.5) * spec.df!
  }
  const wf = rs.find((r) => r.image)
  const t0 = wf?.from ?? 0
  const t1 = wf ? wf.from! + wf.rows! * wf.rowDt! : 1
  return { range, f0, f1, t0, t1, shade: [wf?.lo ?? -100, wf?.hi ?? 0], db: m.dbRange }
}

const px = (v: number) => Math.round(v) + 0.5

// ---------------------------------------------------------------- images

const images = new WeakMap<IqResult, Map<string, HTMLCanvasElement>>()

/** Shades (`w` × `h` bytes) as a canvas in one hue: built once per result, colour and theme. */
function imageOf(r: IqResult, key: string, bytes: () => Uint8Array, w: number, h: number, ramp: () => Uint8ClampedArray): HTMLCanvasElement | null {
  if (typeof document === 'undefined' || w <= 0 || h <= 0) return null
  let byKey = images.get(r)
  if (!byKey) images.set(r, (byKey = new Map()))
  const have = byKey.get(key)
  if (have) return have
  const b = bytes()
  if (b.length < w * h) return null
  const c = document.createElement('canvas')
  c.width = w
  c.height = h
  const ctx = c.getContext('2d')
  if (!ctx) return null
  const img = ctx.createImageData(w, h)
  const lut = ramp()
  const px4 = img.data
  for (let k = 0; k < w * h; k++) {
    const v = b[k]
    if (!v) continue
    px4[k * 4] = lut[v * 4]
    px4[k * 4 + 1] = lut[v * 4 + 1]
    px4[k * 4 + 2] = lut[v * 4 + 2]
    px4[k * 4 + 3] = lut[v * 4 + 3]
  }
  ctx.putImageData(img, 0, 0)
  byKey.set(key, c)
  return c
}

function rgbOf(css: string, fallback: Rgb): Rgb {
  return parseColor(css) ?? fallback
}

// ---------------------------------------------------------------- drawing

function frame(ctx: CanvasRenderingContext2D, t: DrawTheme, r: Rect) {
  ctx.fillStyle = t.surface
  ctx.fillRect(r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0)
}

function border(ctx: CanvasRenderingContext2D, t: DrawTheme, r: Rect) {
  ctx.strokeStyle = t.grid
  ctx.lineWidth = 1
  ctx.strokeRect(px(r.x0), px(r.y0), Math.round(r.x1 - r.x0) - 1, Math.round(r.y1 - r.y0) - 1)
}

/** Vertical gridlines and their labels below `r`, for values `lo`–`hi` across it. */
function xAxis(ctx: CanvasRenderingContext2D, t: DrawTheme, r: Rect, lo: number, hi: number, ticks: number[], label: (v: number) => string, grid = true) {
  const xOf = (v: number) => r.x0 + ((v - lo) / (hi - lo)) * (r.x1 - r.x0)
  ctx.lineWidth = 1
  ctx.strokeStyle = t.grid
  ctx.font = `11px ${t.mono}`
  ctx.fillStyle = t.muted
  ctx.textBaseline = 'top'
  ctx.textAlign = 'center'
  let lastRight = -Infinity
  for (const v of ticks) {
    const x = xOf(v)
    if (x < r.x0 - 0.5 || x > r.x1 + 0.5) continue
    if (grid) {
      ctx.beginPath()
      ctx.moveTo(px(x), r.y0)
      ctx.lineTo(px(x), r.y1)
      ctx.stroke()
    }
    const text = label(v)
    const w = ctx.measureText(text).width
    // Kept on the canvas at the ends; a label that would touch the one before is left out.
    const at = Math.max(Math.min(x, r.x1 + 2 - w / 2), r.x0 - 40 + w / 2)
    if (at - w / 2 < lastRight + 8) continue
    ctx.fillText(text, at, r.y1 + 5)
    lastRight = at + w / 2
  }
}

/** Horizontal gridlines and their labels left of `r`, for values `lo` (bottom) to `hi` (top). */
function yAxis(ctx: CanvasRenderingContext2D, t: DrawTheme, r: Rect, lo: number, hi: number, ticks: number[], label: (v: number) => string) {
  const yOf = (v: number) => r.y1 - ((v - lo) / (hi - lo)) * (r.y1 - r.y0)
  ctx.lineWidth = 1
  ctx.strokeStyle = t.grid
  ctx.font = `11px ${t.mono}`
  ctx.fillStyle = t.muted
  ctx.textBaseline = 'middle'
  ctx.textAlign = 'right'
  for (const v of ticks) {
    const y = yOf(v)
    if (y < r.y0 - 0.5 || y > r.y1 + 0.5) continue
    ctx.beginPath()
    ctx.moveTo(r.x0, px(y))
    ctx.lineTo(r.x1, px(y))
    ctx.stroke()
    ctx.fillText(label(v), r.x0 - 6, Math.min(Math.max(y, r.y0 + 5), r.y1 - 5))
  }
}

/** A short axis title in a corner: the unit of the numbers beside it. */
function corner(ctx: CanvasRenderingContext2D, t: DrawTheme, text: string, x: number, y: number, align: CanvasTextAlign, baseline: CanvasTextBaseline = 'top') {
  if (!text) return
  ctx.font = `11px ${t.ui}`
  ctx.fillStyle = t.subtle
  ctx.textAlign = align
  ctx.textBaseline = baseline
  ctx.fillText(text, x, y)
}

function freqTicks(ctx: CanvasRenderingContext2D, t: DrawTheme, r: Rect, s: IqScales) {
  const tk = niceTicks(s.f0, s.f1, Math.max(2, Math.floor((r.x1 - r.x0) / 96)))
  const f = axisFormat(tk.ticks, tk.step, 'Hz')
  xAxis(ctx, t, r, s.f0, s.f1, tk.ticks, f.label)
  corner(ctx, t, f.unit, r.x0 - 6, r.y1 + 5, 'right')
}

/** Round values for an axis `size` pixels long, as many as fit with room for their labels. */
function valueTicks(size: number, lo: number, hi: number, unit: string, per = 44) {
  const tk = niceTicks(lo, hi, Math.max(2, Math.floor(size / per)))
  return { ticks: tk.ticks, ...axisFormat(tk.ticks, tk.step, unit) }
}

export function drawIq(ctx: CanvasRenderingContext2D, m: IqModel): IqLayout {
  const t = m.theme
  const complex = m.signals.some((s) => s.complex)
  const l = iqLayout(m.kind, m.width, m.height, complex)
  const s = iqScales(m)
  ctx.setTransform(m.dpr, 0, 0, m.dpr, 0, 0)
  ctx.clearRect(0, 0, m.width, m.height)
  l.panes.forEach((p) => frame(ctx, t, p))
  const surface = rgbOf(t.surface, [35, 36, 40])
  const text = rgbOf(t.text, [223, 225, 229])
  const hueOf = (c: number): Rgb => rgbOf(t.series[(Math.max(1, c) - 1) % t.series.length] ?? t.accent, [57, 135, 229])
  const themeKey = `${t.surface}|${t.text}`

  if (m.kind === 'constellation') drawConstellation(ctx, m, l.panes[0], s, { surface, text, hueOf, themeKey })
  else if (m.kind === 'spectrum') drawSpectrum(ctx, m, l.panes[0], s)
  else if (m.kind === 'waterfall') drawWaterfall(ctx, m, l, s, { surface, text, hueOf, themeKey })
  else drawEye(ctx, m, l, s, { surface, text, hueOf, themeKey })

  l.panes.forEach((p) => border(ctx, t, p))
  if (m.empty) {
    const p = l.panes[0]
    const last = l.panes[l.panes.length - 1]
    ctx.font = `13px ${t.ui}`
    ctx.fillStyle = t.muted
    ctx.textAlign = 'center'
    ctx.textBaseline = 'middle'
    ctx.fillText(m.empty, (p.x0 + p.x1) / 2, (p.y0 + last.y1) / 2, p.x1 - p.x0 - 16)
  }
  return l
}

interface Inks {
  surface: Rgb
  text: Rgb
  hueOf: (color: number) => Rgb
  themeKey: string
}

function drawConstellation(ctx: CanvasRenderingContext2D, m: IqModel, r: Rect, s: IqScales, inks: Inks) {
  const t = m.theme
  const R = s.range
  // Square cells: the same ticks both ways, as many as the labels across leave room for.
  const vt = valueTicks(r.x1 - r.x0, -R, R, m.unit, 64)
  yAxis(ctx, t, r, -R, R, vt.ticks, vt.label)
  xAxis(ctx, t, r, -R, R, vt.ticks, vt.label)
  // The axes through zero, a step stronger than the grid.
  const cx = (r.x0 + r.x1) / 2
  const cy = (r.y0 + r.y1) / 2
  ctx.strokeStyle = t.axis
  ctx.beginPath()
  ctx.moveTo(px(cx), r.y0)
  ctx.lineTo(px(cx), r.y1)
  ctx.moveTo(r.x0, px(cy))
  ctx.lineTo(r.x1, px(cy))
  ctx.stroke()
  corner(ctx, t, `Q${vt.unit ? ` [${vt.unit}]` : ''}`, r.x0 - 6, 4, 'right')
  corner(ctx, t, `I${vt.unit ? ` [${vt.unit}]` : ''}`, r.x1 + 6, r.y1 - 2, 'left', 'bottom')

  const toX = (v: number) => cx + (v / R) * ((r.x1 - r.x0) / 2)
  const toY = (v: number) => cy - (v / R) * ((r.y1 - r.y0) / 2)
  ctx.save()
  ctx.beginPath()
  ctx.rect(r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0)
  ctx.clip()
  for (const sg of m.signals) {
    const res = sg.result
    if (!res || res.missing || res.note) continue
    const css = t.series[(Math.max(1, sg.color) - 1) % t.series.length]
    if (res.density && res.grid && res.range) {
      const g = res.grid
      const img = imageOf(res, `c${sg.color}|${inks.themeKey}`, () => fromBase64(res.density), g, g, () => shadeRamp(inks.hueOf(sg.color), inks.surface, inks.text, false))
      if (img) {
        // This signal's own extent, on the axes the plot shares.
        const a = toX(-res.range)
        const b = toX(res.range)
        ctx.imageSmoothingEnabled = g < (r.x1 - r.x0) * m.dpr * 0.6
        ctx.drawImage(img, a, toY(res.range), b - a, b - a)
      }
    } else if (res.dotsI && res.dotsQ && res.dotsUnit) {
      const u = res.dotsUnit
      const n = Math.min(res.dotsI.length, res.dotsQ.length)
      ctx.fillStyle = css
      ctx.strokeStyle = css
      // Vector: the newest points joined in time order, so the paths between symbols show.
      if (m.style === 'vector') {
        ctx.globalAlpha = 0.45
        ctx.lineWidth = 1
        ctx.beginPath()
        for (let k = 0; k < n; k++) {
          const x = toX(res.dotsI[k] * u)
          const y = toY(res.dotsQ[k] * u)
          if (k === 0) ctx.moveTo(x, y)
          else ctx.lineTo(x, y)
        }
        ctx.stroke()
      }
      ctx.globalAlpha = n > 5000 ? 0.35 : n > 1000 ? 0.55 : 0.8
      const d = n > 5000 ? 1.5 : 2.5
      for (let k = 0; k < n; k++) ctx.fillRect(toX(res.dotsI[k] * u) - d / 2, toY(res.dotsQ[k] * u) - d / 2, d, d)
      ctx.globalAlpha = 1
    }
  }
  // Where the symbols should be: crosses in the text colour, ringed with the surface so they read over any shade.
  if (m.modulation) {
    for (const sg of m.signals) {
      const st = sg.result?.stats
      if (!st?.refScale || st.refPhaseDeg === undefined) continue
      for (const [i, q] of referencePoints(m.modulation, st.refScale, st.refPhaseDeg)) {
        const x = toX(i)
        const y = toY(q)
        for (const [w, ink] of [
          [3.5, t.surface],
          [1.5, t.text],
        ] as const) {
          ctx.lineWidth = w
          ctx.strokeStyle = ink
          ctx.beginPath()
          ctx.moveTo(x - 5, y)
          ctx.lineTo(x + 5, y)
          ctx.moveTo(x, y - 5)
          ctx.lineTo(x, y + 5)
          ctx.stroke()
        }
      }
    }
  }
  ctx.restore()
}

function drawSpectrum(ctx: CanvasRenderingContext2D, m: IqModel, r: Rect, s: IqScales) {
  const t = m.theme
  const [lo, hi] = s.db
  const dt = niceTicks(lo, hi, Math.max(2, Math.floor((r.y1 - r.y0) / 40)))
  yAxis(ctx, t, r, lo, hi, dt.ticks, (v) => String(Math.round(v)))
  freqTicks(ctx, t, r, s)
  corner(ctx, t, dbUnit(m.unit), r.x0 - 6, 4, 'right')
  const xOf = (f: number) => r.x0 + ((f - s.f0) / (s.f1 - s.f0)) * (r.x1 - r.x0)
  const yOf = (d: number) => r.y1 - ((d - lo) / (hi - lo)) * (r.y1 - r.y0)
  ctx.save()
  ctx.beginPath()
  ctx.rect(r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0)
  ctx.clip()
  const shown = m.signals.filter((sg) => sg.result?.db?.length)
  for (const sg of shown) {
    const res = sg.result!
    const css = t.series[(Math.max(1, sg.color) - 1) % t.series.length]
    const f0 = m.center + res.f0!
    const df = res.df!
    const path = (vals: number[]) => {
      ctx.beginPath()
      vals.forEach((v, k) => {
        const x = xOf(f0 + k * df)
        const y = yOf(Math.max(v, lo - 10))
        if (k === 0) ctx.moveTo(x, y)
        else ctx.lineTo(x, y)
      })
    }
    if (sg.hold && sg.hold.length === res.db!.length) {
      ctx.globalAlpha = 0.5
      ctx.strokeStyle = css
      ctx.lineWidth = 1
      ctx.setLineDash([3, 2])
      path(sg.hold)
      ctx.stroke()
      ctx.setLineDash([])
      ctx.globalAlpha = 1
    }
    // One signal: a faint fill under it, as receivers draw a spectrum. Several: lines only.
    if (shown.length === 1) {
      path(res.db!)
      ctx.lineTo(xOf(f0 + (res.db!.length - 1) * df), r.y1)
      ctx.lineTo(xOf(f0), r.y1)
      ctx.closePath()
      ctx.globalAlpha = 0.14
      ctx.fillStyle = css
      ctx.fill()
      ctx.globalAlpha = 1
    }
    ctx.strokeStyle = css
    ctx.lineWidth = 1.5
    ctx.lineJoin = 'round'
    path(res.db!)
    ctx.stroke()
    // The peak: a small mark above it in the signal's colour (the legend says where and how high).
    const st = res.stats
    if (st?.peakHz !== undefined && st.peakDb !== undefined) {
      const x = xOf(m.center + st.peakHz)
      const y = Math.max(r.y0 + 8, yOf(st.peakDb) - 4)
      ctx.fillStyle = css
      ctx.strokeStyle = t.surface
      ctx.lineWidth = 2
      ctx.beginPath()
      ctx.moveTo(x, y)
      ctx.lineTo(x - 5, y - 7)
      ctx.lineTo(x + 5, y - 7)
      ctx.closePath()
      ctx.stroke()
      ctx.fill()
    }
  }
  ctx.restore()
}

function drawWaterfall(ctx: CanvasRenderingContext2D, m: IqModel, l: IqLayout, s: IqScales, inks: Inks) {
  const t = m.theme
  const r = l.panes[0]
  freqTicks(ctx, t, r, s)
  // Time runs down the plot, the newest at the top.
  const tk = timeTicks(s.t0, s.t1, Math.max(2, Math.floor((r.y1 - r.y0) / 48)))
  const yOf = (time: number) => r.y0 + ((s.t1 - time) / (s.t1 - s.t0)) * (r.y1 - r.y0)
  ctx.font = `11px ${t.mono}`
  ctx.fillStyle = t.muted
  ctx.textAlign = 'right'
  ctx.textBaseline = 'middle'
  for (const v of tk.ticks) {
    const y = yOf(v)
    if (y < r.y0 - 0.5 || y > r.y1 + 0.5) continue
    ctx.fillText(formatTimeTick(v, tk.step, m.wall), r.x0 - 6, Math.min(Math.max(y, r.y0 + 5), r.y1 - 5))
    ctx.strokeStyle = t.grid
    ctx.beginPath()
    ctx.moveTo(r.x0 - 3, px(y))
    ctx.lineTo(r.x0, px(y))
    ctx.stroke()
  }
  const sg = m.signals.find((x) => x.result?.image)
  const res = sg?.result
  if (sg && res?.image && res.rows && res.cols) {
    const rows = res.rows
    const cols = res.cols
    const ramp = () => shadeRamp(inks.hueOf(sg.color), inks.surface, inks.text, true)
    // Row 0 is the oldest: flipped so the newest is at the top.
    const img = imageOf(
      res,
      `w${sg.color}|${inks.themeKey}`,
      () => {
        const b = fromBase64(res.image)
        const out = new Uint8Array(b.length)
        for (let k = 0; k < rows; k++) out.set(b.subarray(k * cols, (k + 1) * cols), (rows - 1 - k) * cols)
        return out
      },
      cols,
      rows,
      ramp,
    )
    if (img) {
      ctx.imageSmoothingEnabled = false
      ctx.drawImage(img, r.x0, r.y0, r.x1 - r.x0, r.y1 - r.y0)
    }
    // The scale: what a shade means.
    const bar = l.bar!
    const lut = ramp()
    const steps = Math.max(2, Math.round(bar.y1 - bar.y0))
    for (let k = 0; k < steps; k++) {
      const v = Math.round(1 + (254 * (steps - 1 - k)) / (steps - 1))
      ctx.fillStyle = `rgb(${lut[v * 4]},${lut[v * 4 + 1]},${lut[v * 4 + 2]})`
      ctx.fillRect(bar.x0, bar.y0 + k, bar.x1 - bar.x0, 1.5)
    }
    ctx.strokeStyle = t.grid
    ctx.lineWidth = 1
    ctx.strokeRect(px(bar.x0), px(bar.y0), Math.round(bar.x1 - bar.x0) - 1, Math.round(bar.y1 - bar.y0) - 1)
    const [lo, hi] = s.shade
    const st = niceTicks(lo, hi, Math.max(2, Math.floor((bar.y1 - bar.y0) / 40)))
    ctx.font = `11px ${t.mono}`
    ctx.fillStyle = t.muted
    ctx.textAlign = 'left'
    ctx.textBaseline = 'middle'
    for (const v of st.ticks) {
      if (v < lo || v > hi) continue
      const y = bar.y1 - ((v - lo) / (hi - lo)) * (bar.y1 - bar.y0)
      ctx.fillText(String(Math.round(v)), bar.x1 + 5, Math.min(Math.max(y, bar.y0 + 5), bar.y1 - 5))
    }
    corner(ctx, t, dbUnit(m.unit), bar.x0, 4, 'left')
  }
}

function drawEye(ctx: CanvasRenderingContext2D, m: IqModel, l: IqLayout, s: IqScales, inks: Inks) {
  const t = m.theme
  const R = s.range
  const sr = m.symbolRate
  // Two symbol periods across; times from the first symbol's centre (a quarter of the way in).
  const ticks = [0, 0.25, 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2]
  const label = (u: number) => (sr ? formatValue((u - 0.5) / sr, 's', 3) : `${u - 0.5} T`)
  l.panes.forEach((r, pi) => {
    const vt = valueTicks(r.y1 - r.y0, -R, R, m.unit)
    yAxis(ctx, t, r, -R, R, vt.ticks, vt.label)
    xAxis(
      ctx,
      t,
      r,
      0,
      2,
      ticks,
      (u) => (pi === l.panes.length - 1 && u % 0.5 === 0 ? label(u) : ''),
      true,
    )
    // The symbol centres, a step stronger.
    ctx.strokeStyle = t.axis
    for (const u of [0.5, 1.5]) {
      const x = r.x0 + (u / 2) * (r.x1 - r.x0)
      ctx.beginPath()
      ctx.moveTo(px(x), r.y0)
      ctx.lineTo(px(x), r.y1)
      ctx.stroke()
    }
    if (vt.unit) corner(ctx, t, `[${vt.unit}]`, r.x0 - 6, r.y0 - 16, 'right')
    for (const sg of m.signals) {
      const res = sg.result
      if (!res?.w || !res.h || !res.range) continue
      const data = pi === 0 ? res.eyeI : res.eyeQ
      if (!data) continue
      const img = imageOf(res, `e${pi}|${sg.color}|${inks.themeKey}`, () => fromBase64(data), res.w, res.h, () => shadeRamp(inks.hueOf(sg.color), inks.surface, inks.text, false))
      if (!img) continue
      // This signal's value range, on the axis the plot shares.
      const yOf = (v: number) => (r.y0 + r.y1) / 2 - (v / R) * ((r.y1 - r.y0) / 2)
      ctx.imageSmoothingEnabled = true
      ctx.drawImage(img, r.x0, yOf(res.range), r.x1 - r.x0, yOf(-res.range) - yOf(res.range))
    }
    // Which pane is which: a tag in its corner, on the surface so it reads over the trace.
    if (l.panes.length > 1) {
      const name = pi === 0 ? 'I' : 'Q'
      ctx.font = `600 11px ${t.ui}`
      const w = ctx.measureText(name).width + 10
      ctx.fillStyle = t.surface
      ctx.fillRect(r.x0 + 1, r.y0 + 1, w, 16)
      ctx.fillStyle = t.text
      ctx.textAlign = 'center'
      ctx.textBaseline = 'middle'
      ctx.fillText(name, r.x0 + 1 + w / 2, r.y0 + 9)
    }
  })
}

// ---------------------------------------------------------------- under the pointer

/** What the pointer at (`x`, `y`) points at: lines for the tip, or null outside the data. */
export function iqReadout(m: Omit<IqModel, 'theme'>, l: IqLayout, x: number, y: number): string[] | null {
  const pi = l.panes.findIndex((p) => x >= p.x0 && x <= p.x1 && y >= p.y0 && y <= p.y1)
  if (pi < 0) return null
  const r = l.panes[pi]
  const s = iqScales(m)
  const fx = (x - r.x0) / (r.x1 - r.x0)
  const fy = (r.y1 - y) / (r.y1 - r.y0)
  const unit = m.unit
  if (m.kind === 'constellation') {
    const i = (fx * 2 - 1) * s.range
    const q = (fy * 2 - 1) * s.range
    const mag = Math.hypot(i, q)
    const ang = (Math.atan2(q, i) * 180) / Math.PI
    return [`I ${formatValue(i, unit, 3)}   Q ${formatValue(q, unit, 3)}`, `|${formatValue(mag, unit, 3)}|  ∠ ${ang.toFixed(1)}°`]
  }
  const f = s.f0 + fx * (s.f1 - s.f0)
  if (m.kind === 'spectrum') {
    const lines = [formatHz(f, (s.f1 - s.f0) / Math.max(1, r.x1 - r.x0))]
    for (const sg of m.signals) {
      const res = sg.result
      if (!res?.db?.length) continue
      const k = Math.round((f - m.center - res.f0!) / res.df!)
      if (k < 0 || k >= res.db.length) continue
      lines.push(`${m.signals.length > 1 ? `${sg.label}: ` : ''}${res.db[k].toFixed(1)} ${dbUnit(unit)}`)
    }
    return lines
  }
  if (m.kind === 'waterfall') {
    const time = s.t1 - ((y - r.y0) / (r.y1 - r.y0)) * (s.t1 - s.t0)
    const lines = [formatHz(f, (s.f1 - s.f0) / Math.max(1, r.x1 - r.x0)), formatTimeExact(time, m.wall)]
    const res = m.signals.find((sg) => sg.result?.image)?.result
    if (res?.rows && res.cols) {
      const row = res.rows - 1 - Math.min(res.rows - 1, Math.floor(((y - r.y0) / (r.y1 - r.y0)) * res.rows))
      const col = Math.min(res.cols - 1, Math.floor(fx * res.cols))
      const v = fromBase64Cached(res)[row * res.cols + col]
      if (v) lines.push(`${(s.shade[0] + ((v - 1) / 254) * (s.shade[1] - s.shade[0])).toFixed(1)} ${dbUnit(unit)}`)
      else lines.push('no samples')
    }
    return lines
  }
  // Eye
  const u = fx * 2
  const v = (fy * 2 - 1) * s.range
  const dt = m.symbolRate ? formatValue((u - 0.5) / m.symbolRate, 's', 3) : `${(u - 0.5).toFixed(2)} T`
  return [`${l.panes.length > 1 ? (pi === 0 ? 'I ' : 'Q ') : ''}${formatValue(v, unit, 3)}`, `${dt} from a symbol centre`]
}

const decoded = new WeakMap<IqResult, Uint8Array>()
function fromBase64Cached(r: IqResult): Uint8Array {
  let b = decoded.get(r)
  if (!b) decoded.set(r, (b = fromBase64(r.image)))
  return b
}
