import { describe, expect, it } from 'vitest'
import type { DrawTheme } from './draw'
import { askSize, drawIq, iqLayout, iqReadout, iqScales, type IqModel } from './iqdraw'
import type { IqResult } from './types'

const theme: DrawTheme = { surface: '#232428', panel: '#panel', grid: '#grid', gridMinor: '#gridm', axis: '#axis', text: '#dfe1e5', muted: '#muted', subtle: '#subtle', accent: '#accent', accentBg: '#accentbg', ui: 'ui', mono: 'mono', series: ['#3987e5', '#d95926', '#s3', '#s4', '#s5', '#s6', '#s7', '#s8'] }

function recorder() {
  const calls: { fn: string; args: unknown[]; strokeStyle: unknown; fillStyle: unknown }[] = []
  const state: Record<string, unknown> = {}
  const ctx = new Proxy(
    {},
    {
      get(_t, prop: string) {
        if (prop === 'measureText') return (s: string) => ({ width: s.length * 6 })
        if (prop in state) return state[prop]
        return (...args: unknown[]) => void calls.push({ fn: prop, args, strokeStyle: state.strokeStyle, fillStyle: state.fillStyle })
      },
      set(_t, prop: string, value) {
        state[prop] = value
        return true
      },
    },
  ) as unknown as CanvasRenderingContext2D
  return { ctx, calls }
}

const spectrum: IqResult = { i: 'I', q: 'Q', unit: '', n: 4096, used: 4096, rate: 8000, fft: 256, f0: -4000, df: 31.25, db: Array.from({ length: 256 }, (_, k) => (k === 160 ? -3 : -80)), stats: { peakHz: 1000, peakDb: -3, floorDb: -80, snrDb: 77, powerDb: -3 } }

function model(over: Partial<IqModel>): IqModel {
  return { kind: 'spectrum', width: 600, height: 300, dpr: 1, theme, signals: [{ color: 1, label: 'I / Q', complex: true, result: spectrum }], center: 100e6, modulation: '', style: 'density', dbRange: [-100, 0], unit: '', wall: false, symbolRate: null, empty: null, ...over }
}

describe('I/Q plot layout', () => {
  it('keeps a constellation square, in the middle', () => {
    const l = iqLayout('constellation', 800, 400, true)
    const p = l.panes[0]
    expect(p.x1 - p.x0).toBe(p.y1 - p.y0)
    expect(askSize(l).width).toBe(askSize(l).height)
    expect(p.x0).toBeGreaterThan(62)
  })

  it('gives a complex eye two panes and a real one one; a waterfall its scale', () => {
    expect(iqLayout('eye', 600, 400, true).panes).toHaveLength(2)
    expect(iqLayout('eye', 600, 400, false).panes).toHaveLength(1)
    const w = iqLayout('waterfall', 600, 400, true)
    expect(w.bar!.x0).toBeGreaterThan(w.panes[0].x1)
    expect(w.bar!.x1).toBeLessThan(600)
  })

  it('spans the frequencies the columns cover, the centre added', () => {
    const s = iqScales(model({}))
    expect(s.f0).toBeCloseTo(100e6 - 4000 - 31.25 / 2, 6)
    expect(s.f1).toBeCloseTo(100e6 - 4000 + 255.5 * 31.25, 6)
  })
})

describe('drawing', () => {
  it('draws each spectrum in its own colour, with a mark on the peak', () => {
    const { ctx, calls } = recorder()
    drawIq(ctx, model({}))
    const strokes = calls.filter((c) => c.fn === 'stroke' && c.strokeStyle === '#3987e5')
    expect(strokes.length).toBeGreaterThan(0)
    const fills = calls.filter((c) => c.fn === 'fill' && c.fillStyle === '#3987e5')
    expect(fills.length).toBe(2) // the area under the trace, and the peak mark
    expect(calls.some((c) => c.fn === 'fillText' && c.args[0] === 'dBFS')).toBe(true)
  })

  it('says why there is nothing to draw', () => {
    const { ctx, calls } = recorder()
    drawIq(ctx, model({ signals: [], empty: 'Waiting for rx I…' }))
    expect(calls.some((c) => c.fn === 'fillText' && c.args[0] === 'Waiting for rx I…')).toBe(true)
  })
})

describe('the readout under the pointer', () => {
  it('reads I and Q, magnitude and angle on a constellation', () => {
    const m = model({ kind: 'constellation', unit: 'V', signals: [{ color: 1, label: 'I / Q', complex: true, result: { i: 'I', q: 'Q', unit: 'V', n: 10, range: 2 } }] })
    const l = iqLayout('constellation', m.width, m.height, true)
    const p = l.panes[0]
    // The top-right corner: I = 2, Q = 2.
    const lines = iqReadout(m, l, p.x1, p.y0)!
    expect(lines[0]).toBe('I 2 V   Q 2 V')
    expect(lines[1]).toContain('45.0°')
    expect(iqReadout(m, l, 1, 1)).toBeNull()
  })

  it('reads the frequency and the level of each spectrum', () => {
    const m = model({})
    const l = iqLayout('spectrum', m.width, m.height, true)
    const s = iqScales(m)
    const p = l.panes[0]
    const x = p.x0 + ((100e6 + 1000 - s.f0) / (s.f1 - s.f0)) * (p.x1 - p.x0)
    const lines = iqReadout(m, l, x, (p.y0 + p.y1) / 2)!
    expect(lines[0]).toMatch(/^100\.00\d* MHz$/)
    expect(lines[1]).toBe('-3.0 dBFS')
  })
})
