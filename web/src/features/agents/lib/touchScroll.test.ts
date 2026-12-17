// A finger on a phone's terminal: a drag scrolls, a finger held still opens select mode.

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { Terminal } from '@xterm/xterm'
import { attachTouchScroll, LONG_PRESS_MS } from './touchScroll'

type Finger = { clientX: number; clientY: number }

/** A terminal of 10 rows of 20 px, scrolled to the end of 100 rows of history. */
function setup() {
  const el = new EventTarget() as EventTarget & { querySelector: () => { clientHeight: number } }
  el.querySelector = () => ({ clientHeight: 200 })
  const scrolled: number[] = []
  const term = {
    rows: 10,
    buffer: { active: { type: 'normal', viewportY: 100, baseY: 100 } },
    modes: { mouseTrackingMode: 'none' },
    scrollLines: (n: number) => scrolled.push(n),
  } as unknown as Terminal
  const pressed: [number, number][] = []
  const detach = attachTouchScroll(term, el as unknown as HTMLElement, { onLongPress: (x, y) => pressed.push([x, y]) })
  let now = 0
  const fingers = (type: string, touches: Finger[]) => {
    const e = new Event(type, { cancelable: true })
    Object.assign(e, { touches })
    Object.defineProperty(e, 'timeStamp', { value: now })
    el.dispatchEvent(e)
  }
  const touch = (type: string, x?: number, y?: number) => fingers(type, x === undefined || y === undefined ? [] : [{ clientX: x, clientY: y }])
  const wait = (ms: number) => {
    now += ms
    vi.advanceTimersByTime(ms)
  }
  return { touch, fingers, wait, pressed, scrolled, detach }
}

beforeEach(() => {
  vi.useFakeTimers()
  vi.stubGlobal('requestAnimationFrame', (f: FrameRequestCallback) => setTimeout(() => f(performance.now()), 16) as unknown as number)
  vi.stubGlobal('cancelAnimationFrame', (id: number) => clearTimeout(id))
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('a finger on the phone’s terminal', () => {
  it('held still is a long press, where it was put down', () => {
    const f = setup()
    f.touch('touchstart', 50, 120)
    f.wait(LONG_PRESS_MS - 50)
    expect(f.pressed).toEqual([])
    f.touch('touchmove', 53, 124) // a finger is never quite still
    f.wait(60)
    expect(f.pressed).toEqual([[50, 120]])
  })

  it('then neither scrolls nor flings as it moves and lifts', () => {
    const f = setup()
    f.touch('touchstart', 50, 120)
    f.wait(LONG_PRESS_MS + 10)
    for (let i = 1; i <= 5; i++) {
      f.touch('touchmove', 50, 120 - i * 30)
      f.wait(16)
    }
    f.touch('touchend')
    f.wait(500)
    expect(f.scrolled).toEqual([])
  })

  it('that drags scrolls and is no long press', () => {
    const f = setup()
    f.touch('touchstart', 50, 200)
    f.wait(100)
    f.touch('touchmove', 50, 140)
    f.wait(LONG_PRESS_MS)
    expect(f.pressed).toEqual([])
    expect(f.scrolled.reduce((a, b) => a + b, 0)).toBe(3)
  })

  it('lifted early, or joined by a second finger, is no long press', () => {
    const f = setup()
    f.touch('touchstart', 50, 120)
    f.wait(200)
    f.touch('touchend')
    f.wait(LONG_PRESS_MS)
    f.fingers('touchstart', [
      { clientX: 50, clientY: 120 },
      { clientX: 90, clientY: 160 },
    ])
    f.wait(LONG_PRESS_MS * 2)
    expect(f.pressed).toEqual([])
  })

  it('pending when the view goes away presses nothing', () => {
    const f = setup()
    f.touch('touchstart', 50, 120)
    f.detach()
    f.wait(LONG_PRESS_MS * 2)
    expect(f.pressed).toEqual([])
  })
})
