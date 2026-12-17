// xterm 6 does not scroll on a touch drag (verified in emulated mobile Chrome), so do it
// ourselves: the normal buffer scrolls its history; an alternate-buffer program with
// mouse tracking (a full-screen TUI) gets SGR wheel reports instead.
//
// Phones fire touchmove faster than they paint, and xterm scrolls in whole lines, so the
// drag is collected and applied once per animation frame; a release with speed keeps
// scrolling and slows down (a fling), as native scrolling does.
//
// A finger held still is a long press (`onLongPress`): the phone's select mode, since
// xterm selects with a mouse only.

import type { Terminal } from '@xterm/xterm'

/** Velocity decay per 16 ms frame of a fling. */
const FRICTION = 0.95
/** Below this speed (px/ms) a release is a stop, and a fling ends. */
const MIN_SPEED = 0.05
/** Only the last part of the drag decides the release speed. */
const SAMPLE_MS = 100
/** How long a finger stays still for a long press, and how far it may wander (px). */
export const LONG_PRESS_MS = 500
const LONG_PRESS_SLOP = 10

export interface TouchOptions {
  /** A finger held still on the terminal, at these client coordinates. */
  onLongPress?: (x: number, y: number) => void
}

export function attachTouchScroll(term: Terminal, el: HTMLElement, opts: TouchOptions = {}): () => void {
  let lastY: number | null = null
  let press: ReturnType<typeof setTimeout> | null = null // the long-press timer
  let pressAt: { x: number; y: number } | null = null
  let acc = 0 // pixels not yet turned into lines
  let frame = 0
  let samples: { t: number; y: number }[] = []
  let speed = 0 // px/ms, positive = towards newer output
  let flingAt = 0

  const lineHeight = () => (el.querySelector('.xterm-screen')?.clientHeight ?? 0) / term.rows || 16
  const passesToProgram = () => term.buffer.active.type === 'alternate' && term.modes.mouseTrackingMode !== 'none'
  const atEdge = (dir: number) => {
    if (passesToProgram()) return false
    const b = term.buffer.active
    return dir < 0 ? b.viewportY <= 0 : b.viewportY >= b.baseY
  }

  /** Turn the collected pixels into whole lines. */
  const apply = () => {
    const h = lineHeight()
    const lines = Math.trunc(acc / h)
    if (lines === 0) return
    acc -= lines * h
    if (passesToProgram()) {
      const btn = lines < 0 ? 64 : 65 // wheel up / down
      term.input(`\x1b[<${btn};1;1M`.repeat(Math.abs(lines)), false)
    } else {
      term.scrollLines(lines)
    }
  }

  const schedule = (fn: FrameRequestCallback) => {
    if (!frame) frame = requestAnimationFrame(fn)
  }
  const cancel = () => {
    if (frame) cancelAnimationFrame(frame)
    frame = 0
    speed = 0
  }
  const unpress = () => {
    if (press) clearTimeout(press)
    press = null
    pressAt = null
  }

  const dragFrame: FrameRequestCallback = () => {
    frame = 0
    apply()
  }
  const flingFrame: FrameRequestCallback = (now) => {
    frame = 0
    const dt = Math.min(now - flingAt, 50)
    flingAt = now
    acc += speed * dt
    apply()
    speed *= Math.pow(FRICTION, dt / 16)
    if (Math.abs(speed) < MIN_SPEED || atEdge(Math.sign(speed))) {
      speed = 0
      acc = 0
      return
    }
    schedule(flingFrame)
  }

  const onStart = (e: TouchEvent) => {
    cancel() // a touch stops a fling
    unpress()
    if (e.touches.length === 1) {
      const { clientX: x, clientY: y } = e.touches[0]
      lastY = y
      acc = 0
      samples = [{ t: e.timeStamp, y }]
      if (opts.onLongPress) {
        pressAt = { x, y }
        press = setTimeout(() => {
          press = null
          pressAt = null
          lastY = null // the rest of this touch neither scrolls nor flings
          opts.onLongPress?.(x, y)
        }, LONG_PRESS_MS)
      }
    } else {
      lastY = null
    }
  }
  const onMove = (e: TouchEvent) => {
    if (pressAt && e.touches.length === 1) {
      const t = e.touches[0]
      if (Math.hypot(t.clientX - pressAt.x, t.clientY - pressAt.y) > LONG_PRESS_SLOP) unpress()
    }
    if (lastY === null || e.touches.length !== 1) return
    const y = e.touches[0].clientY
    acc += lastY - y
    lastY = y
    samples.push({ t: e.timeStamp, y })
    while (samples.length > 2 && e.timeStamp - samples[0].t > SAMPLE_MS) samples.shift()
    schedule(dragFrame)
    e.preventDefault() // no page rubber-banding
  }
  const onEnd = (e: TouchEvent) => {
    unpress()
    if (lastY === null) return
    lastY = null
    const first = samples[0]
    const last = samples[samples.length - 1]
    samples = []
    // A finger held still before lifting is not a fling.
    const held = e.timeStamp - last.t > 50
    const dt = last.t - first.t
    const v = dt > 0 && !held ? (first.y - last.y) / dt : 0
    if (Math.abs(v) < MIN_SPEED * 4) return
    if (frame) cancelAnimationFrame(frame)
    frame = 0
    speed = v
    flingAt = performance.now()
    schedule(flingFrame)
  }

  el.addEventListener('touchstart', onStart, { passive: true })
  el.addEventListener('touchmove', onMove, { passive: false })
  el.addEventListener('touchend', onEnd)
  el.addEventListener('touchcancel', onEnd)
  return () => {
    cancel()
    unpress()
    el.removeEventListener('touchstart', onStart)
    el.removeEventListener('touchmove', onMove)
    el.removeEventListener('touchend', onEnd)
    el.removeEventListener('touchcancel', onEnd)
  }
}
