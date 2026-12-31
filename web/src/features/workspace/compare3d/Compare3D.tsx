// The 3D comparison viewer: the models of a test side by side, one pane each, with
// shared shading modes, cameras that can move together, blind names and the
// reference image the models were made from. Loaded lazily (three.js is big). A test
// with more rows of panes than fit scrolls; then the wheel scrolls the panes and
// Ctrl/⌘ + wheel (or a pinch) zooms. A single row always fits.

import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react'
import { ChevronLeft, ChevronRight, Eye, EyeOff, Focus, Image as ImageIcon, Link2, Link2Off, Rotate3d } from 'lucide-react'
import { ErrorBox, IconButton, Loading, Select, Spinner } from '@/ui'
import { SHADING_MODES } from '../logic'
import { assetUrl, initialMode, parseManifest, statsText, type Compare3DManifest, type Compare3DModel, type Compare3DTest } from './manifest'
import { Viewer, type ShadingMode, type ViewerStats } from './viewer'

export { parseManifest }
export type { Compare3DManifest, Compare3DModel, Compare3DTest }

const MODE_INFO: Record<ShadingMode, { label: string; hint: string }> = {
  wire: { label: 'Wireframe', hint: 'The mesh, quads where the export keeps them' },
  solid: { label: 'Clay', hint: 'Untextured: shape and silhouette' },
  normals: { label: 'Normals', hint: 'Geometry normals: smoothing and flipped faces' },
  pbr: { label: 'Textured', hint: 'Authored materials with environment light' },
  albedo: { label: 'Base color', hint: 'Unlit base colour map' },
  normalMap: { label: 'Normal map', hint: 'The map itself; flat blue when none was baked' },
  rough: { label: 'Roughness', hint: 'Map, or the flat material value' },
  metal: { label: 'Metalness', hint: 'Map, or the flat material value' },
}

/** Pixels of panes that must be out of view before the wheel and vertical drags switch to scrolling. */
const SCROLL_MODE_PX = 24

const pageUrl = () => window.location.href
const message = (e: unknown) => (e instanceof Error ? e.message : String(e))

type ManifestState = { status: 'loading' } | { status: 'error'; error: Error } | { status: 'ready'; manifest: Compare3DManifest }

/**
 * The manifest: the one given, or fetched (without cookies: card files are served
 * from capability URLs). A new URL (a renewed grant) refetches but keeps showing the
 * manifest it has meanwhile, so the viewer does not start over.
 */
function useManifest(url: string, given: Compare3DManifest | undefined, attempt: number): ManifestState {
  const [fetched, setFetched] = useState<ManifestState>({ status: 'loading' })
  useEffect(() => {
    if (given) return
    const abort = new AbortController()
    setFetched((s) => (s.status === 'ready' ? s : { status: 'loading' }))
    fetch(url, { credentials: 'omit', signal: abort.signal })
      .then(async (r) => {
        if (!r.ok) throw new Error(`${r.status} ${r.statusText}`.trim())
        return parseManifest(await r.json())
      })
      .then(
        (manifest) => setFetched({ status: 'ready', manifest }),
        (e: unknown) => {
          if (abort.signal.aborted) return
          setFetched((s) => (s.status === 'ready' ? s : { status: 'error', error: new Error(`Could not read the comparison manifest: ${message(e)}`) }))
        },
      )
    return () => abort.abort()
  }, [url, given, attempt])
  return given ? { status: 'ready', manifest: given } : fetched
}

export default function Compare3D({ manifestUrl, manifest }: { manifestUrl: string; manifest?: Compare3DManifest }) {
  const [attempt, setAttempt] = useState(0)
  const state = useManifest(manifestUrl, manifest, attempt)
  if (state.status === 'loading') return <Loading label="Loading comparison…" />
  if (state.status === 'error') return <ErrorBox error={state.error} onRetry={() => setAttempt((n) => n + 1)} />
  // Only a single-model step passes `manifest`: its file name is a name, not a URL.
  return <Comparison manifestUrl={manifestUrl} manifest={state.manifest} rawFiles={!!manifest} />
}

function Comparison({ manifestUrl, manifest, rawFiles }: { manifestUrl: string; manifest: Compare3DManifest; rawFiles: boolean }) {
  const tests = manifest.tests
  const [picked, setPicked] = useState(0)
  const testIndex = Math.min(picked, tests.length - 1)
  const test = tests[testIndex]
  const models = test.models

  // The mode each test was left in, while the viewer is open.
  const [modes, setModes] = useState<Record<number, ShadingMode>>({})
  const mode = modes[testIndex] ?? initialMode(test)
  const [locked, setLocked] = useState(true)
  const [spin, setSpin] = useState(false)
  const [inputOpen, setInputOpen] = useState(false)
  const anyAlias = useMemo(() => tests.some((t) => t.models.some((m) => !!m.alias)), [tests])
  const [redacted, setRedacted] = useState(anyAlias)

  const inputUrl = test.input ? assetUrl(test.input, manifestUrl, pageUrl()) : null
  const showInput = inputOpen && !!inputUrl

  const setMode = useCallback((m: ShadingMode) => setModes((s) => ({ ...s, [testIndex]: m })), [testIndex])
  const go = (i: number) => {
    setPicked(((i % tests.length) + tests.length) % tests.length)
    setInputOpen(false)
  }

  // Viewers of the panes on screen, for camera sync and re-framing.
  const viewers = useRef(new Map<string, Viewer>())
  // Read by the viewers' callbacks; set together with the state so a move right after the toggle obeys it.
  const lockedRef = useRef(locked)
  const toggleLock = () => {
    lockedRef.current = !locked
    setLocked(!locked)
  }
  const attach = useCallback((slot: string, viewer: Viewer) => {
    const all = viewers.current
    all.set(slot, viewer)
    // Only the user's own moves come here, and applyCamera does not report back.
    viewer.onCameraChange = (s) => {
      if (!lockedRef.current) return
      for (const [other, v] of all) if (other !== slot) v.applyCamera(s)
    }
    return () => {
      if (all.get(slot) === viewer) all.delete(slot)
    }
  }, [])
  const reframe = () => {
    for (const v of viewers.current.values()) v.frame()
  }

  // A narrow bar scrolls the modes sideways: keep the chosen one in sight.
  const segRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const seg = segRef.current
    const button = seg?.querySelector<HTMLElement>('button.active')
    if (!seg || !button) return
    const left = button.offsetLeft
    const right = left + button.offsetWidth
    if (left < seg.scrollLeft) seg.scrollLeft = left
    else if (right > seg.scrollLeft + seg.clientWidth) seg.scrollLeft = right - seg.clientWidth
  }, [mode])

  // One row of panes always fits: its stages may shrink below their usual minimum, so a short viewer
  // keeps the wheel for zooming. Two or more rows keep that minimum, and when they do not fit (see
  // .c3d-panes) they scroll; then the wheel and a vertical swipe move them instead of the camera.
  // Rows are counted from the rendered columns (phones show one column). Re-measured when the
  // viewer or a pane resizes (a pane grows when its stats line wraps) and when the test changes,
  // before the browser paints, so a test never flashes in the other layout first.
  const panesRef = useRef<HTMLDivElement>(null)
  const [oneRow, setOneRow] = useState(true)
  const [scrolls, setScrolls] = useState(false)
  useLayoutEffect(() => {
    const panes = panesRef.current
    if (!panes) return
    const measure = () => {
      const style = getComputedStyle(panes)
      const columns = style.gridTemplateColumns.split(' ').filter(Boolean).length || 1
      const single = panes.children.length <= columns
      setOneRow(single)
      // A few hidden pixels (or only the end padding) are not worth taking the wheel and the
      // vertical drag from every model: they stay reachable with the scrollbar or over a header.
      const hidden = panes.scrollHeight - (parseFloat(style.paddingBottom) || 0) - panes.clientHeight
      setScrolls(!single && hidden > SCROLL_MODE_PX)
    }
    const ro = new ResizeObserver(measure)
    ro.observe(panes)
    for (const pane of Array.from(panes.children)) ro.observe(pane)
    measure()
    return () => ro.disconnect()
  }, [testIndex, manifest])

  // Grabbing a model stops the spin. A touch the browser takes over as a scroll ends in
  // pointercancel: that was no grab, so the spin it paused comes back.
  const pausedSpin = useRef(false)
  const grab = () => {
    if (spin) pausedSpin.current = true
    setSpin(false)
  }
  const endGrab = (cancelled: boolean) => {
    if (cancelled && pausedSpin.current) setSpin(true)
    pausedSpin.current = false
  }

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return
    const tag = (e.target as HTMLElement).tagName
    if (tag === 'SELECT' || tag === 'INPUT') return
    const digit = /^[1-9]$/.test(e.key) ? Number(e.key) : 0
    if (digit >= 1 && digit <= SHADING_MODES.length) setMode(SHADING_MODES[digit - 1])
    else if (e.key === 'ArrowLeft' && tests.length > 1) go(testIndex - 1)
    else if (e.key === 'ArrowRight' && tests.length > 1) go(testIndex + 1)
    else if (e.key.toLowerCase() === 's' && models.length > 1) toggleLock()
    else if (e.key.toLowerCase() === 'r') reframe()
    else if (e.key === ' ') setSpin((v) => !v)
    else if (e.key.toLowerCase() === 'i' && inputUrl) setInputOpen((v) => !v)
    else return
    e.preventDefault()
  }

  return (
    <div className="c3d" tabIndex={0} onKeyDown={onKeyDown} aria-label="3D comparison">
      <div className="c3d-bar">
        {tests.length > 1 ? (
          <div className="wb-row">
            <IconButton icon={ChevronLeft} size="small" label="Previous test (←)" onClick={() => go(testIndex - 1)} />
            <Select value={testIndex} title={test.note} onChange={(e) => go(Number(e.target.value))}>
              {tests.map((t, i) => (
                <option key={i} value={i}>
                  {t.name}
                </option>
              ))}
            </Select>
            <IconButton icon={ChevronRight} size="small" label="Next test (→)" onClick={() => go(testIndex + 1)} />
            <span className="wb-small wb-subtle">
              {testIndex + 1}/{tests.length}
            </span>
          </div>
        ) : (
          <span className="c3d-title wb-ellipsis" title={test.note}>
            {manifest.title ?? test.name}
          </span>
        )}
        <div className="ws-seg small" role="group" aria-label="Shading" ref={segRef}>
          {SHADING_MODES.map((m, i) => (
            <button
              key={m}
              type="button"
              className={m === mode ? 'active' : undefined}
              aria-pressed={m === mode}
              title={`${MODE_INFO[m].hint} (${i + 1})`}
              onClick={() => setMode(m)}
            >
              {MODE_INFO[m].label}
            </button>
          ))}
        </div>
        <span className="spacer" />
        {models.length > 1 && (
          <IconButton icon={locked ? Link2 : Link2Off} size="small" label="Lock cameras together (S)" active={locked} onClick={toggleLock} />
        )}
        <IconButton icon={Rotate3d} size="small" label="Spin (Space)" active={spin} onClick={() => setSpin((v) => !v)} />
        <IconButton icon={Focus} size="small" label="Re-frame (R)" onClick={reframe} />
        {inputUrl && <IconButton icon={ImageIcon} size="small" label="Reference image (I)" active={showInput} onClick={() => setInputOpen((v) => !v)} />}
      </div>
      {tests.length > 1 && test.note && <div className="c3d-note wb-small wb-muted">{test.note}</div>}
      <div className="c3d-body">
        <div
          className="c3d-panes"
          ref={panesRef}
          data-one-row={oneRow || undefined}
          data-scrolls={scrolls || undefined}
          style={{ gridTemplateColumns: `repeat(${Math.min(models.length, 3)}, minmax(0, 1fr))` }}
        >
          {models.map((model, i) => (
            <Pane
              key={`${testIndex}:${i}:${model.file}`}
              slot={`${testIndex}:${i}`}
              model={model}
              url={assetUrl(model.file, manifestUrl, pageUrl(), rawFiles)}
              logo={model.logo ? assetUrl(model.logo, manifestUrl, pageUrl()) : null}
              mode={mode}
              spin={spin}
              redacted={redacted}
              onToggleRedacted={() => setRedacted((v) => !v)}
              onGrab={grab}
              onGrabEnd={endGrab}
              attach={attach}
            />
          ))}
        </div>
        {/* Laid over the panes, not in the flow: a row of its own would add to the overflow it explains. */}
        {scrolls && <div className="c3d-hint wb-small">Wheel or swipe to scroll · Ctrl + wheel or pinch to zoom</div>}
        {showInput && (
          <div className="c3d-input" title="Close" onClick={() => setInputOpen(false)}>
            <img src={inputUrl} alt="Reference image" draggable={false} />
            <span className="wb-small">Reference image · click to close</span>
          </div>
        )}
      </div>
    </div>
  )
}

type PaneState = { status: 'loading' } | { status: 'ready' } | { status: 'error'; message: string }

function Pane({
  slot,
  model,
  url,
  logo,
  mode,
  spin,
  redacted,
  onToggleRedacted,
  onGrab,
  onGrabEnd,
  attach,
}: {
  slot: string
  model: Compare3DModel
  /** Null when the manifest points off this origin. */
  url: string | null
  logo: string | null
  mode: ShadingMode
  spin: boolean
  redacted: boolean
  onToggleRedacted: () => void
  onGrab: () => void
  /** The grab ended; `cancelled` when the browser took the touch over (a scroll). */
  onGrabEnd: (cancelled: boolean) => void
  /** Joins the camera lock and re-framing; returns how to leave. */
  attach: (slot: string, viewer: Viewer) => () => void
}) {
  const hostRef = useRef<HTMLDivElement>(null)
  const viewerRef = useRef<Viewer | null>(null)
  const [state, setState] = useState<PaneState>({ status: 'loading' })
  const [stats, setStats] = useState<ViewerStats | null>(null)

  // The creation effect reads the mode and spin of the moment; later changes go
  // through their own effects below.
  const modeRef = useRef(mode)
  const spinRef = useRef(spin)
  useEffect(() => {
    modeRef.current = mode
    spinRef.current = spin
  }, [mode, spin])

  const rotationY = model.rotationY ?? 0
  useEffect(() => {
    const host = hostRef.current
    if (!host) return
    setState({ status: 'loading' })
    setStats(null)
    if (!url) {
      setState({ status: 'error', message: 'The manifest points to another site: only files served with the card can be shown.' })
      return
    }
    let viewer: Viewer
    try {
      viewer = new Viewer(host)
    } catch (e) {
      setState({ status: 'error', message: `WebGL is not available here (${message(e)}).` })
      return
    }
    let live = true
    viewerRef.current = viewer
    viewer.setMode(modeRef.current)
    viewer.setAutoRotate(spinRef.current)
    viewer.onStats = (s) => {
      if (live) setStats(s)
    }
    const detach = attach(slot, viewer)
    viewer.load(url, rotationY).then(
      () => {
        if (live) setState({ status: 'ready' })
      },
      (e: unknown) => {
        if (live) setState({ status: 'error', message: message(e) })
      },
    )
    return () => {
      live = false
      detach()
      viewerRef.current = null
      viewer.dispose()
    }
  }, [url, rotationY, slot, attach])

  useEffect(() => {
    viewerRef.current?.setMode(mode)
  }, [mode])
  useEffect(() => {
    viewerRef.current?.setAutoRotate(spin)
  }, [spin])

  // Input that must reach the panes, not the camera. Each listener runs in the capture phase on the
  // canvas's host, before the orbit controls (on the canvas, and on the document while it holds
  // pointer capture) see the event.
  // - While the panes scroll, a plain wheel scrolls them. Ctrl/⌘ + wheel (a trackpad pinch sends
  //   ctrlKey) still reaches the controls and zooms.
  // - While they scroll, a one-finger touch moving mostly up or down is about to become the browser's
  //   scroll (touch-action: pan-y). Its first moves would otherwise tilt the camera (and, synced,
  //   every pane's) before the browser cancels the pointer. Held back until the touch shows its
  //   direction; a sideways drag then turns the model from where the finger came down, and a second
  //   finger frees both so a pinch zooms.
  // - A middle-button press keeps its drag for the controls' dolly instead of the browser's
  //   autoscroll, which the scrolling panes would otherwise start.
  useEffect(() => {
    const host = hostRef.current
    if (!host) return
    const scrolling = () => !!host.closest('.c3d-panes')?.hasAttribute('data-scrolls')
    const onWheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey && scrolling()) e.stopPropagation()
    }
    const touches = new Map<number, { x: number; y: number; free: boolean }>()
    const onDown = (e: PointerEvent) => {
      if (e.pointerType !== 'touch') return
      touches.set(e.pointerId, { x: e.clientX, y: e.clientY, free: false })
      if (touches.size > 1) for (const t of touches.values()) t.free = true
    }
    const onMove = (e: PointerEvent) => {
      const t = touches.get(e.pointerId)
      if (!t || t.free) return
      if (!scrolling() || Math.abs(e.clientX - t.x) > Math.abs(e.clientY - t.y)) t.free = true
      else e.stopPropagation()
    }
    const onEnd = (e: PointerEvent) => {
      touches.delete(e.pointerId)
    }
    const onMouseDown = (e: MouseEvent) => {
      if (e.button === 1) e.preventDefault()
    }
    host.addEventListener('wheel', onWheel, { capture: true, passive: true })
    host.addEventListener('pointerdown', onDown, { capture: true })
    host.addEventListener('pointermove', onMove, { capture: true })
    host.addEventListener('pointerup', onEnd, { capture: true })
    host.addEventListener('pointercancel', onEnd, { capture: true })
    host.addEventListener('mousedown', onMouseDown)
    return () => {
      host.removeEventListener('wheel', onWheel, { capture: true })
      host.removeEventListener('pointerdown', onDown, { capture: true })
      host.removeEventListener('pointermove', onMove, { capture: true })
      host.removeEventListener('pointerup', onEnd, { capture: true })
      host.removeEventListener('pointercancel', onEnd, { capture: true })
      host.removeEventListener('mousedown', onMouseDown)
    }
  }, [])

  const hidden = redacted && !!model.alias
  const accent = !hidden && model.accent && isCssColor(model.accent) ? model.accent : undefined
  return (
    <div className="c3d-pane">
      <div className="c3d-pane-head">
        {/* A logo would give a hidden name away. */}
        {logo && !hidden && <img className="c3d-pane-logo" src={logo} alt="" draggable={false} />}
        <span className={hidden ? 'c3d-pane-name redacted' : 'c3d-pane-name'} style={accent ? { color: accent } : undefined}>
          {hidden ? model.alias : model.label}
        </span>
        {model.alias && <IconButton icon={redacted ? Eye : EyeOff} size="small" label={redacted ? 'Reveal names' : 'Hide names'} onClick={onToggleRedacted} />}
        {model.note && (
          <span className="c3d-pane-sub wb-ellipsis" title={model.note}>
            {model.note}
          </span>
        )}
        {stats && <span className="c3d-pane-stats">{statsText(stats)}</span>}
      </div>
      <div className="c3d-stage">
        <div className="c3d-canvas" ref={hostRef} onPointerDown={onGrab} onPointerUp={() => onGrabEnd(false)} onPointerCancel={() => onGrabEnd(true)} />
        {state.status === 'loading' && (
          <div className="ws-overlay" role="status">
            <Spinner size={18} />
            <span>Loading model…</span>
          </div>
        )}
        {state.status === 'error' && (
          <div className="ws-overlay error" role="alert">
            <span>Could not load {model.file}</span>
            <span className="wb-small wb-muted wb-error-message">{state.message}</span>
          </div>
        )}
      </div>
    </div>
  )
}

/** The manifest's accent is untrusted: use it only when the browser takes it as a colour. */
function isCssColor(value: string): boolean {
  return typeof CSS !== 'undefined' && typeof CSS.supports === 'function' ? CSS.supports('color', value) : false
}
