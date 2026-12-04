import { describe, expect, it } from 'vitest'
import { dbUnit, formatHz, formatRate, holdMax, idealPoints, isIqRecording, pairIq, parseColor, parseSi, referencePoints, shadeRamp, steadyDbRange } from './iqmath'

describe('reference constellations', () => {
  it('are at unit mean power, as the server measures against them', () => {
    for (const m of ['bpsk', 'qpsk', '8psk', '16qam', '64qam'] as const) {
      const pts = idealPoints(m)
      const p = pts.reduce((s, [a, b]) => s + a * a + b * b, 0) / pts.length
      expect(p).toBeCloseTo(1, 12)
    }
    expect(idealPoints('16qam')).toHaveLength(16)
    expect(idealPoints('64qam')).toHaveLength(64)
    expect(idealPoints('')).toEqual([])
  })

  it('are put where the samples are: scaled and turned by what was measured', () => {
    const [p] = referencePoints('bpsk', 2, 90)
    expect(p[0]).toBeCloseTo(0, 12)
    expect(p[1]).toBeCloseTo(2, 12)
    const q = referencePoints('qpsk', 1, 45)
    expect(q[0][0]).toBeCloseTo(0, 12)
    expect(q[0][1]).toBeCloseTo(1, 12)
  })
})

describe('pairing I and Q series by name', () => {
  it('finds partners whatever the order and spelling', () => {
    expect(pairIq(['rx Q', 'rx I'])).toEqual([{ i: 'rx I', q: 'rx Q' }])
    expect(pairIq(['ch1_re', 'ch2_im', 'ch1_im', 'ch2_re'])).toEqual([
      { i: 'ch1_re', q: 'ch1_im' },
      { i: 'ch2_re', q: 'ch2_im' },
    ])
    expect(pairIq(['I', 'Q'])).toEqual([{ i: 'I', q: 'Q' }])
    expect(pairIq(['adc.inphase', 'adc.quadrature'])).toEqual([{ i: 'adc.inphase', q: 'adc.quadrature' }])
  })

  it('takes two names that say nothing in the order given, and a lone one as a real signal', () => {
    expect(pairIq(['a', 'b'])).toEqual([{ i: 'a', q: 'b' }])
    expect(pairIq(['probe'])).toEqual([{ i: 'probe', q: '' }])
    expect(pairIq(['rx I', 'rx Q', 'probe'])).toEqual([
      { i: 'rx I', q: 'rx Q' },
      { i: 'probe', q: '' },
    ])
    // Words that merely end in i or q are not parts.
    expect(pairIq(['wifi', 'pressure', 'x'])).toEqual([
      { i: 'wifi', q: '' },
      { i: 'pressure', q: '' },
      { i: 'x', q: '' },
    ])
  })
})

describe('colours', () => {
  it('reads hex and rgb()', () => {
    expect(parseColor('#3987e5')).toEqual([0x39, 0x87, 0xe5])
    expect(parseColor('#fff')).toEqual([255, 255, 255])
    expect(parseColor('rgb(1, 2, 3)')).toEqual([1, 2, 3])
    expect(parseColor('rgba(10 20 30 / 50%)')).toEqual([10, 20, 30])
  })

  it('shades one hue with lightness moving one way, in a dark theme and a light one', () => {
    const lum = (lut: Uint8ClampedArray, v: number, base: [number, number, number]) => {
      const a = lut[v * 4 + 3] / 255
      const c = [0, 1, 2].map((k) => lut[v * 4 + k] * a + base[k] * (1 - a))
      return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    }
    const hue: [number, number, number] = [57, 135, 229]
    for (const [surface, text, dir] of [
      [[35, 36, 40], [223, 225, 229], 1],
      [[255, 255, 255], [30, 31, 34], -1],
    ] as [[number, number, number], [number, number, number], number][]) {
      for (const opaque of [false, true]) {
        const lut = shadeRamp(hue, surface, text, opaque)
        expect(lut[3]).toBe(0) // 0: nothing there
        let prev = lum(lut, 1, surface)
        for (let v = 2; v < 256; v++) {
          const l = lum(lut, v, surface)
          expect((l - prev) * dir).toBeGreaterThanOrEqual(-1e-9)
          prev = l
        }
      }
    }
  })
})

describe('spectra', () => {
  it('keeps the dB axis while what is drawn still fits, and moves it when it does not', () => {
    const a = steadyDbRange(null, -92, -12)
    expect(a).toEqual([-100, 0])
    expect(steadyDbRange(a, -90, -20)).toBe(a)
    expect(steadyDbRange(a, -110, -20)).toEqual([-120, -10])
    // Far too wide for what is left: narrowed.
    expect(steadyDbRange([-200, 50], -90, -60)).toEqual([-100, -50])
    expect(steadyDbRange(null, -50, -45)).toEqual([-60, -30])
    // Never narrower than 20 dB.
    expect(steadyDbRange(null, -41, -40)).toEqual([-50, -30])
  })

  it('holds the highest of each bin, and starts over when the shape changes', () => {
    expect(holdMax(null, [1, 2])).toEqual([1, 2])
    expect(holdMax([3, 1], [1, 2])).toEqual([3, 2])
    expect(holdMax([3, 1, 0], [1, 2])).toEqual([1, 2])
  })

  it('formats frequencies finely enough to tell bins apart', () => {
    expect(formatHz(915e6)).toBe('915 MHz')
    expect(formatHz(915.0125e6, 100)).toBe('915.0125 MHz')
    expect(formatHz(-25e3)).toBe('-25 kHz')
    expect(formatRate(2.4e6, 'S/s')).toBe('2.4 MS/s')
    expect(formatRate(250e3, 'Bd')).toBe('250 kBd')
    expect(dbUnit('')).toBe('dBFS')
    expect(dbUnit('mV')).toBe('dBmV')
    expect(dbUnit('A')).toBe('dB')
  })
})

describe('numbers people type', () => {
  it('reads prefixes and units', () => {
    expect(parseSi('915M')).toBe(915e6)
    expect(parseSi('915 MHz')).toBe(915e6)
    expect(parseSi('915mhz')).toBe(915e6)
    expect(parseSi('2.4e6')).toBe(2.4e6)
    expect(parseSi('250 kBd')).toBe(250e3)
    expect(parseSi('1,000,000 S/s')).toBe(1e6)
    expect(parseSi('.5k')).toBe(500)
    expect(parseSi('5m', false)).toBe(0.005)
    expect(parseSi('fast')).toBeNull()
    expect(parseSi('')).toBeNull()
  })

  it('knows an SDR recording by its name', () => {
    expect(isIqRecording('cap/rx.cfile')).toEqual({ sigmf: false, knownType: true })
    expect(isIqRecording('cap/rx.sigmf-meta')).toEqual({ sigmf: true, knownType: true })
    expect(isIqRecording('cap/rx.raw')).toEqual({ sigmf: false, knownType: false })
    expect(isIqRecording('cap/power.csv')).toBeNull()
  })
})
