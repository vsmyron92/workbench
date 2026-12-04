// A plot as a picture: drawn again off screen at twice the size (no cursor, no selection), under a
// heading that says what it is and when, with the legend, so the PNG stands on its own in a report,
// a ticket or a chat. In the theme on screen, or on a light background for documents and print.

import { toast, toastError } from '@/shell/actions'
import { downloadBlob, safeName } from './actions'
import { readTheme, type DrawTheme } from './draw'

export interface PngLegendItem {
  label: string
  /** 1–8: `--plot-N`; 0: the text colour. */
  color: number
  /** How the key is drawn: a line (analog trace), a step (digital), a tick (events, markers), a block (a shaded signal). */
  mark: 'line' | 'step' | 'tick' | 'block'
  /** What it reads, after the name. */
  value?: string
}

export interface PngSpec {
  title: string
  /** What and when: the kind, the window, the centre frequency. */
  subtitle: string
  legend: PngLegendItem[]
  /** The plot's size on screen (CSS pixels). */
  width: number
  height: number
  /** Draw the plot at `dpr` in `theme` (the canvas is `width·dpr` × `height·dpr`). */
  draw: (ctx: CanvasRenderingContext2D, theme: DrawTheme, dpr: number) => void
  /** Lines under the plot: measurements. */
  notes?: string[]
}

export interface PngOptions {
  /** `light`: a light background whatever the theme on screen. */
  background: 'theme' | 'light'
  /** Device pixels per CSS pixel (default 2). */
  scale?: number
}

/** The theme's tokens, or the light theme's, read from an element in the page. */
function themeFor(background: PngOptions['background'], from: Element): DrawTheme {
  if (background === 'theme') return readTheme(from)
  const probe = document.createElement('div')
  probe.setAttribute('data-theme', 'light')
  probe.style.cssText = 'position:fixed;left:-9999px;top:0;width:1px;height:1px;visibility:hidden'
  document.body.appendChild(probe)
  try {
    return readTheme(probe)
  } finally {
    probe.remove()
  }
}

const PAD = 16
const KEY = 14

function legendRows(ctx: CanvasRenderingContext2D, t: DrawTheme, items: PngLegendItem[], width: number): { item: PngLegendItem; x: number; row: number; w: number }[] {
  ctx.font = `12px ${t.ui}`
  const out: { item: PngLegendItem; x: number; row: number; w: number }[] = []
  let x = PAD
  let row = 0
  for (const item of items) {
    const text = item.value ? `${item.label}  ${item.value}` : item.label
    const w = KEY + 6 + ctx.measureText(text).width
    if (x > PAD && x + w > width - PAD) {
      x = PAD
      row++
    }
    out.push({ item, x, row, w })
    x += w + 18
  }
  return out
}

function drawKey(ctx: CanvasRenderingContext2D, t: DrawTheme, item: PngLegendItem, x: number, y: number) {
  const ink = item.color > 0 ? t.series[(item.color - 1) % t.series.length] : t.text
  ctx.fillStyle = ink
  ctx.strokeStyle = ink
  if (item.mark === 'line') {
    ctx.beginPath()
    ctx.roundRect(x, y - 1.5, KEY, 3, 1.5)
    ctx.fill()
  } else if (item.mark === 'block') {
    ctx.beginPath()
    ctx.roundRect(x + 2, y - 5, 10, 10, 2)
    ctx.fill()
  } else if (item.mark === 'step') {
    ctx.lineWidth = 2
    ctx.beginPath()
    ctx.moveTo(x + 1, y + 5)
    ctx.lineTo(x + 1, y - 4)
    ctx.lineTo(x + 11, y - 4)
    ctx.stroke()
  } else {
    ctx.fillRect(x + 6, y - 6, 2, 12)
  }
}

/** The picture of `spec`, as a PNG. */
export async function renderPng(spec: PngSpec, opts: PngOptions, from: Element): Promise<Blob> {
  const t = themeFor(opts.background, from)
  const s = opts.scale ?? 2
  const width = Math.max(320, Math.round(spec.width))
  const measure = document.createElement('canvas').getContext('2d')!
  const rows = legendRows(measure, t, spec.legend, width)
  const legendH = rows.length ? (Math.max(...rows.map((r) => r.row)) + 1) * 20 : 0
  const headH = PAD + 20 + (spec.subtitle ? 18 : 0) + (legendH ? 8 + legendH : 0) + 8
  const notesH = spec.notes?.length ? 8 + spec.notes.length * 16 : 0
  const height = headH + Math.round(spec.height) + notesH + PAD

  // The plot, at the scale asked for.
  const plot = document.createElement('canvas')
  plot.width = Math.round(spec.width * s)
  plot.height = Math.round(spec.height * s)
  const pctx = plot.getContext('2d')
  if (!pctx) throw new Error('This browser cannot draw the picture')
  spec.draw(pctx, t, s)

  const out = document.createElement('canvas')
  out.width = Math.round(width * s)
  out.height = Math.round(height * s)
  const ctx = out.getContext('2d')!
  ctx.scale(s, s)
  ctx.fillStyle = t.surface
  ctx.fillRect(0, 0, width, height)
  ctx.textBaseline = 'top'
  ctx.textAlign = 'left'
  ctx.fillStyle = t.text
  ctx.font = `600 15px ${t.ui}`
  ctx.fillText(spec.title, PAD, PAD, width - 2 * PAD)
  let y = PAD + 20
  if (spec.subtitle) {
    ctx.font = `12px ${t.ui}`
    ctx.fillStyle = t.muted
    ctx.fillText(spec.subtitle, PAD, y, width - 2 * PAD)
    y += 18
  }
  if (legendH) {
    y += 8
    ctx.font = `12px ${t.ui}`
    ctx.textBaseline = 'middle'
    for (const r of rows) {
      const cy = y + r.row * 20 + 8
      drawKey(ctx, t, r.item, r.x, cy)
      ctx.fillStyle = t.text
      ctx.fillText(r.item.label, r.x + KEY + 6, cy)
      if (r.item.value) {
        const w = ctx.measureText(`${r.item.label}  `).width
        ctx.fillStyle = t.muted
        ctx.fillText(r.item.value, r.x + KEY + 6 + w, cy)
      }
    }
    y += legendH
  }
  y = headH
  ctx.drawImage(plot, 0, y, spec.width, spec.height)
  if (spec.notes?.length) {
    ctx.font = `11px ${t.mono}`
    ctx.fillStyle = t.muted
    ctx.textBaseline = 'top'
    spec.notes.forEach((line, k) => ctx.fillText(line, PAD, y + spec.height + 8 + k * 16, width - 2 * PAD))
  }
  return await new Promise<Blob>((resolve, reject) => out.toBlob((b) => (b ? resolve(b) : reject(new Error('The picture could not be made'))), 'image/png'))
}

/** Save `spec` as a PNG: the browser's download. */
export async function savePng(spec: PngSpec, opts: PngOptions, from: Element): Promise<void> {
  try {
    const blob = await renderPng(spec, opts, from)
    downloadBlob(blob, `${safeName(spec.title)}${opts.background === 'light' ? '-light' : ''}.png`)
  } catch (e) {
    toastError(e)
  }
}

/** Copy `spec` as a PNG; where the clipboard takes no pictures (plain HTTP), it is saved instead. */
export async function copyPng(spec: PngSpec, opts: PngOptions, from: Element): Promise<void> {
  try {
    const blob = await renderPng(spec, opts, from)
    if (window.isSecureContext && navigator.clipboard?.write && typeof ClipboardItem !== 'undefined') {
      await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })])
      toast('success', 'Picture copied', { timeout: 2000 })
      return
    }
    downloadBlob(blob, `${safeName(spec.title)}.png`)
    toast('info', 'This connection cannot copy pictures (it needs HTTPS or localhost): saved as a file instead', { timeout: 4000 })
  } catch (e) {
    toastError(e)
  }
}
