// Where in time a plot looks, shared by every kind of plot: following the newest samples over a
// span, or a fixed window; the browser's own, or the one the project's linked plots share. A time
// plot draws its window; an I/Q plot (constellation, spectrum, waterfall, eye) analyses it.

import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Button } from '@/ui'
import { isWall } from './math'
import { savePlot, setLinked, useLinked, type LinkedView } from './store'
import type { PlotConfig, SeriesInfo } from './types'

/** Where in time the plot looks. */
export type View = { follow: true; span: number } | { follow: false; t0: number; t1: number }

export const FALLBACK_SPAN = 10

export interface Extent {
  oldest: number | null
  newest: number | null
}

export function extentOf(names: string[], infos: Map<string, SeriesInfo>): Extent {
  let oldest = Infinity
  let newest = -Infinity
  for (const n of names) {
    const i = infos.get(n)
    if (!i) continue
    if (i.tStart !== null) oldest = Math.min(oldest, i.tStart)
    if (i.tEnd !== null) newest = Math.max(newest, i.tEnd)
  }
  return { oldest: Number.isFinite(oldest) ? oldest : null, newest: Number.isFinite(newest) ? newest : null }
}

/** The window a view shows, given what the series hold. */
export function rangeOf(v: View, ext: Extent): [number, number] {
  if (!v.follow) return [v.t0, v.t1]
  const end = ext.newest ?? Date.now() / 1000
  if (v.span > 0) return [end - v.span, end]
  const start = ext.oldest ?? end - FALLBACK_SPAN
  const w = Math.max(end - start, 1e-9)
  return [start, end + w * 0.02]
}

/** A fixed window from `a` to `b`, kept where the data can still be seen and wider than a double can tell apart. */
export function clampWindow(a: number, b: number, ext: Extent): View {
  // Never narrower than what a double can tell apart at these times: a few tens of microseconds on a
  // clock (Unix seconds), a nanosecond on an instrument's own time.
  const width = Math.max(b - a, 1e-9, Math.abs(b) * 5e-14)
  const lo = ext.oldest ?? a
  const hi = ext.newest ?? b
  // Not so far out that the data is out of sight.
  const span = Math.max(hi - lo, 1e-6)
  const cap = Math.max(span * 50, 1)
  const w = Math.min(width, cap)
  let s = a
  if (s + w < lo - w) s = lo - w
  if (s > hi + w) s = hi + w
  return { follow: false, t0: s, t1: s + w }
}

export interface TimeWindow {
  ext: Extent
  effective: View
  t0: number
  t1: number
  /** The times are a clock (Unix seconds) rather than an instrument's own. */
  wall: boolean
  /** Look at `v` (and tell the linked plots, when this one is linked). */
  commit: (v: View) => void
  fixedWindow: (a: number, b: number) => View
  follow: () => void
  fit: () => void
  /** Change the span followed (saved with the plot). */
  setSpan: (span: number) => void
}

/** The window of `plot`, over the series `names`. */
export function useTimeWindow(projectId: string, plot: PlotConfig | undefined, names: string[], infos: Map<string, SeriesInfo>): TimeWindow {
  const ext = useMemo(() => extentOf(names, infos), [names, infos])

  // The view: this browser's own, or the one linked plots share.
  const [own, setOwn] = useState<View | null>(null)
  const linked = useLinked((s) => s.views[projectId] ?? null)
  const effective: View = useMemo(() => {
    if (plot?.linked && linked) return linked.kind === 'follow' ? { follow: true, span: linked.span } : { follow: false, t0: linked.t0, t1: linked.t1 }
    return own ?? { follow: true, span: plot?.span ?? FALLBACK_SPAN }
  }, [own, linked, plot?.linked, plot?.span])
  // A plot that does not follow starts where its data is, once there is some, and stays there.
  useEffect(() => {
    if (own === null && plot && !plot.follow && ext.oldest !== null && ext.newest !== null) {
      const w = Math.max(ext.newest - ext.oldest, 1e-6)
      setOwn({ follow: false, t0: ext.oldest - w * 0.02, t1: ext.newest + w * 0.02 })
    }
  }, [own, plot, ext.oldest, ext.newest])
  const [t0, t1] = useMemo(() => rangeOf(effective, ext), [effective, ext])
  // A clock when the series in view say so (the server decides: `SeriesInfo.wall`), else by the times themselves.
  const wall = names.some((n) => infos.get(n)?.wall) || isWall(t1)

  const commit = useCallback(
    (v: View) => {
      setOwn(v)
      if (plot?.linked) setLinked(projectId, v.follow ? { kind: 'follow', span: v.span } : ({ kind: 'fixed', t0: v.t0, t1: v.t1 } satisfies LinkedView))
    },
    [plot?.linked, projectId],
  )
  const extRef = useRef(ext)
  extRef.current = ext
  const fixedWindow = useCallback((a: number, b: number) => clampWindow(a, b, extRef.current), [])
  const follow = useCallback(() => commit({ follow: true, span: plot?.span ?? FALLBACK_SPAN }), [commit, plot?.span])
  const fit = useCallback(() => {
    if (ext.oldest === null || ext.newest === null) return
    const w = Math.max(ext.newest - ext.oldest, 1e-6)
    commit({ follow: false, t0: ext.oldest - w * 0.02, t1: ext.newest + w * 0.02 })
  }, [commit, ext.oldest, ext.newest])
  const setSpan = useCallback(
    (span: number) => {
      if (plot) void savePlot(projectId, { ...plot, span })
      if (effective.follow) commit({ follow: true, span })
      else if (span > 0) commit(fixedWindow(t1 - span, t1))
      else fit()
    },
    [plot, projectId, effective.follow, commit, fixedWindow, t1, fit],
  )
  return { ext, effective, t0, t1, wall, commit, fixedWindow, follow, fit, setSpan }
}

/** The capture's extent with the window on it: drag to move the window, Live to follow again. */
export function OverviewBar({ ext, t0, t1, following, onMove, onFollow }: { ext: Extent; t0: number; t1: number; following: boolean; onMove: (t0: number) => void; onFollow: () => void }) {
  const ref = useRef<HTMLDivElement>(null)
  if (ext.oldest === null || ext.newest === null || ext.newest <= ext.oldest) return <div className="wb-data-scroll off" aria-hidden />
  const lo = Math.min(ext.oldest, t0)
  const hi = Math.max(ext.newest, t1)
  const total = hi - lo
  const size = Math.min(1, Math.max(0.03, (t1 - t0) / total))
  const start = Math.min(1 - size, Math.max(0, (t0 - lo) / total))
  const at = (clientX: number) => {
    const r = ref.current!.getBoundingClientRect()
    return lo + ((clientX - r.left) / r.width) * total
  }
  return (
    <div className="wb-data-scroll">
      <div
        ref={ref}
        className="bar"
        role="scrollbar"
        aria-orientation="horizontal"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(start * 100)}
        aria-label="Position in the capture"
        onPointerDown={(e) => {
          e.currentTarget.setPointerCapture(e.pointerId)
          const centre = at(e.clientX)
          onMove(centre - (t1 - t0) / 2)
        }}
        onPointerMove={(e) => {
          if (e.buttons & 1) onMove(at(e.clientX) - (t1 - t0) / 2)
        }}
      >
        <div className="thumb" style={{ left: `${start * 100}%`, width: `${size * 100}%` }} />
      </div>
      <Button size="small" variant="ghost" className={following ? 'live on' : 'live'} onClick={onFollow} title="Follow the newest samples (End)">
        Live
      </Button>
    </div>
  )
}

/** The theme as it is now: a change of theme redraws. */
export function useThemeRev(): number {
  const [themeRev, setThemeRev] = useState(0)
  useEffect(() => {
    const mo = new MutationObserver(() => setThemeRev((n) => n + 1))
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'class'] })
    return () => mo.disconnect()
  }, [])
  return themeRev
}

/** An element's size, kept current. */
export function useSize(el: HTMLElement | null): { w: number; h: number } {
  const [size, setSize] = useState({ w: 0, h: 0 })
  useEffect(() => {
    if (!el) return
    const update = () => setSize({ w: el.clientWidth, h: el.clientHeight })
    update()
    const ro = new ResizeObserver(update)
    ro.observe(el)
    return () => ro.disconnect()
  }, [el])
  return size
}
