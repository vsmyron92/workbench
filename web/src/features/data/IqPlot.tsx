// The `data.plot` panel for I/Q and RF plots: a constellation, a spectrum, a waterfall or an eye
// diagram of the signals' samples in the window in view, live while a capture or an SDR fills them.
//
// The window works as a time plot's does (following the newest samples over a span, or fixed;
// linked plots share it), so a constellation linked to a time plot shows the stretch zoomed to
// there. The analysis is the server's, at the size of the plot (`POST …/data/iq`): the page holds
// one picture's worth, never the capture. Measurements (power, EVM, the spectrum's peak, floor,
// SNR and bandwidth) sit under the plot; an agent reads the same ones with `data_query`.

import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent } from 'react'
import { ArrowUpToLine, ChartLine, ChevronsRight, Ellipsis, EyeOff, ImageDown, Link2, Link2Off, Maximize2, Pause, Plus, Ruler, X } from 'lucide-react'
import { confirmDialog, promptDialog, toastError } from '@/shell/actions'
import type { PanelProps } from '@/shell/types'
import { Button, copyText, EmptyState, IconButton, Loading, Select, showMenuAt, type MenuEntry } from '@/ui'
import { addSeriesTo, exportSeries } from './actions'
import { dataApi } from './api'
import { readTheme, type DrawTheme } from './draw'
import { askSize, drawIq, iqLayout, iqReadout, type IqModel } from './iqdraw'
import { db, dbUnit, DEFAULT_FFT, DEFAULT_IQ, FFT_SIZES, formatHz, formatRate, holdMax, KIND_LABEL, MAX_SIGNALS, MODULATIONS, pairIq, parseSi, signalLabel, steadyDbRange, WINDOWS } from './iqmath'
import { formatDuration, formatTimeExact, SPANS, spanLabel } from './math'
import { copyPng, savePng, type PngSpec } from './png'
import { savePlot, useChangeTick, useProjectData } from './store'
import { OverviewBar, useSize, useThemeRev, useTimeWindow } from './timeWindow'
import { IQ_KINDS, type ConstellationStyle, type IqKind, type IqOpts, type IqResult, type IqWindow, type Modulation, type PlotConfig, type PlotParams, type Signal } from './types'

const MIN_FETCH_GAP_MS = 100

const keyOf = (s: Pick<Signal, 'i' | 'q'>) => `${s.i}\u0000${s.q}`

/** What the legend says of a signal. */
function readout(kind: IqKind, r: IqResult | undefined, center: number): string {
  if (!r) return '…'
  if (r.missing?.length) return 'waiting'
  if (r.note) return '—'
  const st = r.stats
  switch (kind) {
    case 'constellation':
      if (st?.evmPct !== undefined) return `EVM ${st.evmPct.toFixed(st.evmPct < 10 ? 2 : 1)} %`
      return st?.powerDb !== undefined ? `${st.powerDb.toFixed(1)} ${dbUnit(r.unit)}` : '—'
    case 'spectrum':
      return st?.peakHz !== undefined && st.peakDb !== undefined ? `${formatHz(center + st.peakHz, r.binHz)}  ${st.peakDb.toFixed(1)} ${dbUnit(r.unit)}` : '—'
    case 'waterfall':
      return r.fft ? `FFT ${r.fft}` : '—'
    case 'eye':
      return r.sps ? `${r.sps.toFixed(1)} samples/symbol` : '—'
  }
}

/** The measurement table's columns for a kind: heading, and the cell of a result. */
function columns(kind: IqKind, center: number): [string, (r: IqResult) => string][] {
  const u = (r: IqResult) => dbUnit(r.unit)
  if (kind === 'spectrum')
    return [
      ['Peak', (r) => (r.stats?.peakHz !== undefined ? formatHz(center + r.stats.peakHz, r.binHz) : '—')],
      ['Level', (r) => (r.stats?.peakDb !== undefined ? `${r.stats.peakDb.toFixed(1)} ${u(r)}` : '—')],
      ['Floor / bin', (r) => (r.stats?.floorDb !== undefined ? `${r.stats.floorDb.toFixed(1)} ${u(r)}` : '—')],
      ['SNR', (r) => db(r.stats?.snrDb)],
      ['Channel power', (r) => (r.stats?.powerDb !== undefined ? `${r.stats.powerDb.toFixed(1)} ${u(r)}` : '—')],
      ['99 % bandwidth', (r) => (r.stats?.obwHz !== undefined ? formatHz(r.stats.obwHz) : '—')],
      ['RBW', (r) => (r.rbw ? formatHz(r.rbw) : '—')],
    ]
  if (kind === 'waterfall')
    return [
      ['FFT', (r) => (r.fft ? String(r.fft) : '—')],
      ['Bin', (r) => (r.df ? formatHz(r.df) : '—')],
      ['Row', (r) => (r.rowDt ? formatDuration(r.rowDt) : '—')],
      ['Shades', (r) => (r.lo !== undefined && r.hi !== undefined ? `${Math.round(r.lo)} to ${Math.round(r.hi)} ${u(r)}` : '—')],
    ]
  return [
    ['Power', (r) => (r.stats?.powerDb !== undefined ? `${r.stats.powerDb.toFixed(1)} ${u(r)}` : '—')],
    ['PAPR', (r) => db(r.stats?.paprDb)],
    ['DC', (r) => (r.stats?.dcDb !== undefined && r.stats.dcDb > -200 ? `${r.stats.dcDb.toFixed(1)} dBc` : '—')],
    ['I/Q gain', (r) => db(r.stats?.gainImbalanceDb, 2)],
    ['Quadrature', (r) => (r.stats?.quadratureDeg !== undefined ? `${r.stats.quadratureDeg.toFixed(2)}°` : '—')],
    ['EVM', (r) => (r.stats?.evmPct !== undefined ? `${r.stats.evmPct.toFixed(2)} %` : '—')],
    ['MER', (r) => (r.stats?.merDb !== undefined ? `${Math.min(r.stats.merDb, 99.9).toFixed(1)} dB` : '—')],
    ['Symbols', (r) => (r.stats?.symbols !== undefined ? String(r.stats.symbols) : '—')],
  ]
}

export function IqPlot({ params, setTitle, close, visible }: PanelProps<PlotParams>) {
  const { projectId, plotId } = params
  const data = useProjectData(projectId)
  const plot = data.plots.find((p) => p.id === plotId)
  const infos = useMemo(() => new Map(data.series.map((s) => [s.name, s])), [data.series])

  useEffect(() => {
    if (plot) setTitle(plot.title)
  }, [plot, setTitle])

  const kind: IqKind = plot?.kind && plot.kind !== 'time' ? plot.kind : 'constellation'
  const opts: IqOpts = useMemo(() => ({ ...DEFAULT_IQ, ...plot?.iq }), [plot?.iq])
  const signals = useMemo(() => plot?.signals ?? [], [plot?.signals])
  const shown = useMemo(() => signals.filter((s) => !s.hidden), [signals])
  const names = useMemo(() => [...new Set(signals.flatMap((s) => (s.q ? [s.i, s.q] : [s.i])))], [signals])
  const tw = useTimeWindow(projectId, plot, names, infos)
  const { t0, t1, ext, effective } = tw

  const [region, setRegion] = useState<HTMLDivElement | null>(null)
  const size = useSize(region)
  const themeRev = useThemeRev()
  const complex = shown.some((s) => !!s.q)
  const layout = useMemo(() => iqLayout(kind, size.w, size.h, complex), [kind, size.w, size.h, complex])
  const ask = askSize(layout)

  // ------------------------------------------------------------ the analysis, from the server

  const [resp, setResp] = useState<{ key: string; kind: IqKind; results: IqResult[] } | null>(null)
  const [hold, setHold] = useState(false)
  const [holds, setHolds] = useState<Record<string, number[]> | null>(null)
  const tick = useChangeTick(projectId, names)
  const shapeKey = JSON.stringify([kind, shown.map((s) => [s.i, s.q]), opts, ask.width, ask.height])
  const holdKey = JSON.stringify([kind, opts.fft, opts.window, opts.center, opts.rate, ask.width, hold])
  const current = useRef({ shapeKey, holdKey, hold })
  current.current = { shapeKey, holdKey, hold }
  // Max hold starts over when what a column means changes.
  useEffect(() => setHolds(null), [holdKey])

  type Req = { key: string; holdKey: string; body: Parameters<typeof dataApi.iq>[1] }
  const wanted = useRef<Req | null>(null)
  const busy = useRef(false)
  const lastStart = useRef(0)
  const alive = useRef(true)
  useEffect(() => {
    alive.current = true
    return () => {
      alive.current = false
    }
  }, [])
  const pump = useCallback(() => {
    if (busy.current || !wanted.current || !alive.current) return
    const wait = Math.max(0, MIN_FETCH_GAP_MS - (performance.now() - lastStart.current))
    busy.current = true
    window.setTimeout(() => {
      const req = wanted.current
      wanted.current = null
      if (!req || !alive.current) {
        busy.current = false
        return
      }
      lastStart.current = performance.now()
      dataApi
        .iq(projectId, req.body)
        .then((r) => {
          if (!alive.current) return
          setResp({ key: req.key, kind: r.kind, results: r.results })
          const cur = current.current
          if (cur.hold && r.kind === 'spectrum' && req.holdKey === cur.holdKey) {
            setHolds((prev) => {
              const next: Record<string, number[]> = { ...prev }
              for (const res of r.results) if (res.db) next[keyOf(res)] = holdMax(prev?.[keyOf(res)], res.db)
              return next
            })
          }
        })
        .catch(() => undefined)
        .finally(() => {
          busy.current = false
          pump()
        })
    }, wait)
  }, [projectId])
  useEffect(() => {
    if (!visible || !shown.length || size.w < 80 || !Number.isFinite(t0) || !Number.isFinite(t1)) return
    wanted.current = { key: shapeKey, holdKey, body: { kind, signals: shown.map(({ i, q }) => ({ i, q })), iq: opts, from: t0, to: t1, width: ask.width, height: ask.height } }
    pump()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shapeKey, t0, t1, tick, visible, size.w > 0, pump])

  const results = resp && resp.kind === kind ? resp.results : null
  const resultOf = useCallback((s: Pick<Signal, 'i' | 'q'>) => results?.find((r) => r.i === s.i && r.q === s.q), [results])

  // The power axis of a spectrum: as set, or around what is drawn without jumping at every update.
  const [dbAuto, setDbAuto] = useState<[number, number] | null>(null)
  useEffect(() => {
    if (kind !== 'spectrum' || !results) return
    let lo = Infinity
    let hi = -Infinity
    for (const r of results) {
      if (!r.db?.length) continue
      const floor = r.stats?.floorDb ?? Math.min(...r.db)
      lo = Math.min(lo, floor)
      hi = Math.max(hi, r.stats?.peakDb ?? Math.max(...r.db), ...(holds?.[keyOf(r)] ?? []))
    }
    if (Number.isFinite(lo) && Number.isFinite(hi)) setDbAuto((prev) => steadyDbRange(prev, lo, hi))
  }, [results, holds, kind])
  const dbRange: [number, number] = useMemo(() => {
    const auto = dbAuto ?? [-100, 0]
    const lo = opts.dbMin ?? auto[0]
    const hi = opts.dbMax ?? auto[1]
    return hi > lo ? [lo, hi] : [lo, lo + 10]
  }, [dbAuto, opts.dbMin, opts.dbMax])

  // ------------------------------------------------------------ drawing

  let empty: string | null = null
  if (!signals.length) empty = 'This plot has no signals yet: add one with +'
  else if (!shown.length) empty = 'Every signal is hidden: click one in the legend'
  else if (!results) empty = ext.newest === null ? 'Waiting for samples…' : 'Analysing…'
  else {
    const drawable = shown.map(resultOf).filter((r) => r && !r.missing?.length && !r.note && (r.n ?? 0) > 0)
    if (!drawable.length) {
      const missing = [...new Set(results.flatMap((r) => r.missing ?? []))]
      const note = results.find((r) => r.note)?.note
      empty = missing.length ? `Waiting for ${missing.join(', ')}…` : note ? note[0].toUpperCase() + note.slice(1) : 'No samples in this window'
    }
  }
  const unit = (shown[0] && infos.get(shown[0].i)?.unit) ?? ''

  const model: Omit<IqModel, 'theme'> | null = useMemo(() => {
    if (size.w < 80 || size.h < 60) return null
    return {
      kind,
      width: size.w,
      height: size.h,
      dpr: window.devicePixelRatio || 1,
      signals: shown.map((s) => ({ color: s.color, label: signalLabel(s), complex: !!s.q, result: resultOf(s), hold: hold ? (holds?.[keyOf(s)] ?? null) : null })),
      center: opts.center,
      modulation: opts.modulation,
      style: opts.style || 'density',
      dbRange,
      unit,
      wall: tw.wall,
      symbolRate: opts.symbolRate,
      empty,
    }
  }, [size.w, size.h, kind, shown, resultOf, hold, holds, opts.center, opts.modulation, opts.style, opts.symbolRate, dbRange, unit, tw.wall, empty])

  const [canvas, setCanvas] = useState<HTMLCanvasElement | null>(null)
  useEffect(() => {
    const c = canvas
    if (!c || !model) return
    const w = Math.round(model.width * model.dpr)
    const h = Math.round(model.height * model.dpr)
    if (c.width !== w) c.width = w
    if (c.height !== h) c.height = h
    const ctx = c.getContext('2d')
    if (!ctx) return
    let raf = 0
    let tries = 0
    const paint = () => {
      const theme: DrawTheme = readTheme(c)
      if (!c.isConnected || !theme.surface) {
        if (tries++ < 60) raf = requestAnimationFrame(paint)
        return
      }
      drawIq(ctx, { ...model, theme })
    }
    raf = requestAnimationFrame(paint)
    return () => cancelAnimationFrame(raf)
  }, [model, canvas, themeRev])

  // ------------------------------------------------------------ the pointer

  const [hover, setHover] = useState<{ x: number; y: number } | null>(null)
  const tip = useMemo(() => {
    if (!hover || !model || model.empty) return null
    const lines = iqReadout(model, layout, hover.x, hover.y)
    return lines ? { lines, ...hover } : null
  }, [hover, model, layout])
  const onPointerMove = (e: ReactPointerEvent<HTMLCanvasElement>) => {
    const r = e.currentTarget.getBoundingClientRect()
    setHover({ x: e.clientX - r.left, y: e.clientY - r.top })
  }

  const update = useCallback(
    (f: (p: PlotConfig) => PlotConfig) => {
      if (plot) void savePlot(projectId, f(plot))
    },
    [plot, projectId],
  )
  const setOpt = (patch: Partial<IqOpts>) => update((p) => ({ ...p, iq: { ...DEFAULT_IQ, ...p.iq, ...patch } }))

  const onKeyDown = (e: ReactKeyboardEvent<HTMLCanvasElement>) => {
    if (e.key === 'End') tw.follow()
    else if (e.key === 'f' || e.key === 'F') tw.fit()
    else if ((e.key === 'h' || e.key === 'H') && kind === 'spectrum') setHold((h) => !h)
    else return
    e.preventDefault()
  }

  // ------------------------------------------------------------ editing

  const setKind = (k: IqKind) => update((p) => ({ ...p, kind: k, signals: k === 'waterfall' ? (p.signals ?? []).slice(0, 1) : p.signals }))

  const askNumber = async (title: string, label: string, initial: number | null, apply: (v: number | null) => void, placeholder?: string) => {
    const v = await promptDialog({ title, label, initial: initial === null || initial === 0 ? '' : String(initial), placeholder })
    if (v === null) return
    if (!v.trim()) return apply(null)
    const n = parseSi(v)
    if (n === null || !(n >= 0)) toastError(new Error(`${v.trim()} is not a number: for example 915M, 2.4e6 or 250k`))
    else apply(n)
  }
  const setCenter = () => void askNumber('Centre frequency', 'The RF frequency the samples are centred on, added to the frequency axis (for example 915M or 2.4G; empty: baseband)', opts.center, (v) => setOpt({ center: v ?? 0 }), '915M')
  const setRate = () =>
    void askNumber(
      'Sample rate',
      'Samples per second (for example 2.4M). Empty: the series’ own rate, or what their times say',
      opts.rate,
      (v) => {
        if (v !== null && v <= 0) return toastError(new Error('A sample rate is above zero'))
        setOpt({ rate: v })
      },
      '2.4M',
    )
  const setSymbolRate = () =>
    void askNumber(
      'Symbol rate',
      'Symbols per second (for example 250k): the eye’s period, and where EVM takes the symbols',
      opts.symbolRate,
      (v) => {
        if (v !== null && v <= 0) return toastError(new Error('A symbol rate is above zero'))
        setOpt({ symbolRate: v })
      },
      '250k',
    )
  const setDb = async () => {
    const v = await promptDialog({
      title: 'Power range',
      label: `Lowest and highest dB shown (for example −120, 0). Empty: fitted`,
      initial: opts.dbMin !== null && opts.dbMax !== null ? `${opts.dbMin}, ${opts.dbMax}` : '',
      placeholder: '-120, 0',
    })
    if (v === null) return
    if (!v.trim()) return setOpt({ dbMin: null, dbMax: null })
    const parts = v
      .replace(/−/g, '-')
      .split(/[,;\s]+/)
      .filter(Boolean)
      .map(Number)
    if (parts.length === 2 && parts.every(Number.isFinite) && parts[0] < parts[1]) setOpt({ dbMin: parts[0], dbMax: parts[1] })
    else toastError(new Error('Two numbers, the lower first: -120, 0'))
  }
  const setScale = () =>
    void askNumber('Scale', `Half the width of the ${kind === 'eye' ? 'value' : 'I and Q'} axes${unit ? ` in ${unit}` : ''}. Empty: fitted to the samples`, opts.scale, (v) => setOpt({ scale: v && v > 0 ? v : null }), '1.0')
  const setPoints = async () => {
    const v = await promptDialog({ title: 'Points drawn', label: 'The newest samples the dots and vector styles draw (1 to 20000)', initial: String(opts.points || 2000) })
    if (v === null) return
    const n = Math.round(Number(v))
    if (n >= 1 && n <= 20000) setOpt({ points: n })
    else toastError(new Error('A whole number from 1 to 20000'))
  }

  const addMenu = (el: HTMLElement) => {
    if (!plot) return
    const have = new Set(signals.map(keyOf))
    const analog = data.series.filter((s) => s.kind === 'analog').map((s) => s.name)
    const cands = pairIq(analog).filter((s) => !have.has(keyOf(s)) && (kind !== 'constellation' || s.q))
    if (!cands.length) {
      showMenuAt(el, [{ label: kind === 'constellation' ? 'No other I and Q series' : 'No other series', disabled: true, run: () => undefined }])
      return
    }
    showMenuAt(
      el,
      cands.slice(0, 30).map((s) => ({ label: signalLabel(s), run: () => update((p) => ({ ...p, signals: [...(p.signals ?? []), { ...s, color: 0 }] })) })),
    )
  }

  const pngSpec = (): PngSpec | null => {
    if (!plot || !model) return null
    const windowText = effective.follow
      ? `the last ${formatDuration(t1 - t0)}${tw.wall ? ` to ${formatTimeExact(t1, true)}` : ''}`
      : `${formatTimeExact(t0, tw.wall)} to ${formatTimeExact(t1, tw.wall)} (${formatDuration(t1 - t0)})`
    const rate = results?.find((r) => r.rate)?.rate
    const bits = [KIND_LABEL[kind], windowText, opts.center ? `centre ${formatHz(opts.center)}` : '', rate ? formatRate(rate, 'S/s') : '', opts.modulation ? MODULATIONS.find((m) => m[0] === opts.modulation)?.[1] : '']
    return {
      title: plot.title,
      subtitle: bits.filter(Boolean).join(' · '),
      legend: shown.map((s) => ({ label: signalLabel(s), color: s.color, mark: 'block' as const, value: readout(kind, resultOf(s), opts.center) })),
      width: model.width,
      height: model.height,
      draw: (ctx, theme, dpr) => void drawIq(ctx, { ...model, theme, dpr }),
      notes: measureText(),
    }
  }
  const exportPng = (background: 'theme' | 'light', copy = false) => {
    const spec = pngSpec()
    if (!spec || !region) return
    void (copy ? copyPng(spec, { background }, region) : savePng(spec, { background }, region))
  }

  const measureText = (): string[] => {
    const cols = columns(kind, opts.center)
    return shown.flatMap((s) => {
      const r = resultOf(s)
      if (!r || r.missing?.length || r.note) return []
      return [`${signalLabel(s)}: ${cols.map(([h, f]) => `${h} ${f(r)}`).join(' · ')}`]
    })
  }

  const moreMenu = (el: HTMLElement) => {
    if (!plot) return
    const items: MenuEntry[] = [{ label: 'Rename plot…', run: () => void promptDialog({ title: 'Plot title', initial: plot.title }).then((v) => v && update((p) => ({ ...p, title: v.trim() }))) }]
    items.push({ label: `Centre frequency${opts.center ? ` (${formatHz(opts.center)})` : ''}…`, run: setCenter })
    items.push({ label: `Sample rate${opts.rate ? ` (${formatRate(opts.rate, 'S/s')})` : ''}…`, run: setRate })
    items.push({ label: `Symbol rate${opts.symbolRate ? ` (${formatRate(opts.symbolRate, 'Bd')})` : ''}…`, run: setSymbolRate })
    if (kind === 'spectrum' || kind === 'waterfall') items.push({ label: 'Power range…', run: () => void setDb() })
    if (kind === 'constellation' || kind === 'eye') items.push({ label: 'Scale…', run: setScale })
    if (kind === 'constellation' && (opts.style === 'dots' || opts.style === 'vector')) items.push({ label: 'Points drawn…', run: () => void setPoints() })
    items.push('separator')
    items.push({ label: 'Save as PNG on a light background', icon: ImageDown, run: () => exportPng('light') })
    items.push({ label: 'Copy as picture', run: () => exportPng('theme', true) })
    items.push({ label: 'Copy measurements', run: () => void copyText(measureText().join('\n')) })
    items.push({ label: 'Save visible range as CSV', run: () => void exportSeries(projectId, names, t0, t1, plot.title) })
    items.push({
      label: 'Show as a time plot',
      icon: ChartLine,
      run: () =>
        update((p) => {
          let next: PlotConfig = { ...p, kind: 'time', signals: [], lanes: [] }
          for (const n of names) {
            const i = infos.get(n)
            if (i) next = addSeriesTo(next, i, (x) => infos.get(x))
          }
          return next
        }),
    })
    items.push('separator')
    items.push({
      label: 'Delete plot',
      danger: true,
      run: () =>
        void confirmDialog({ title: `Delete plot “${plot.title}”?`, message: 'The measurements stay: only this layout goes.', confirmLabel: 'Delete', danger: true }).then((ok) => {
          if (!ok) return
          void dataApi.deletePlot(projectId, plot.id).then(close).catch(toastError)
        }),
    })
    showMenuAt(el, items)
  }

  const [showMeasure, setShowMeasure] = useState(true)

  // ------------------------------------------------------------ render

  if (!plot) {
    if (!data.loaded) return <Loading />
    return (
      <EmptyState icon={ChartLine} title="This plot is gone" action={<Button onClick={close}>Close</Button>}>
        It was deleted. The plots of a project are listed in the Data window.
      </EmptyState>
    )
  }

  const following = effective.follow
  const fft = opts.fft || DEFAULT_FFT
  const style: ConstellationStyle = opts.style || 'density'
  const firstRate = results?.find((r) => r.rate)?.rate
  return (
    <div className="wb-data-plot">
      <div className="wb-data-bar">
        <button type="button" className="title" title="Rename" onClick={() => void promptDialog({ title: 'Plot title', initial: plot.title }).then((v) => v && update((p) => ({ ...p, title: v.trim() })))}>
          {plot.title}
        </button>
        <Button size="small" variant={following ? 'primary' : 'default'} icon={following ? ChevronsRight : Pause} onClick={tw.follow} title={following ? 'Analysing the newest samples' : 'Paused: click to follow the newest samples (End)'}>
          {following ? 'Following' : 'Follow'}
        </Button>
        <Select value={following ? String(effective.span) : ''} onChange={(e) => tw.setSpan(Number(e.target.value))} title="Time analysed while following" aria-label="Time analysed">
          {!following && <option value="">{formatDuration(t1 - t0)}</option>}
          {SPANS.map((s) => (
            <option key={s} value={String(s)}>
              {spanLabel(s)}
            </option>
          ))}
          {following && !(SPANS as readonly number[]).includes(effective.span) && <option value={String(effective.span)}>{formatDuration(effective.span)}</option>}
        </Select>
        <IconButton size="small" icon={Maximize2} label="Analyse everything captured (F)" onClick={tw.fit} disabled={ext.newest === null} />
        <IconButton
          size="small"
          icon={plot.linked ? Link2 : Link2Off}
          active={plot.linked}
          label={plot.linked ? 'Linked: analyses the window the project’s other linked plots show' : 'Not linked: click to analyse the window other plots show'}
          onClick={() => update((p) => ({ ...p, linked: !p.linked }))}
        />
        <span className="wb-data-sep" aria-hidden />
        <Select value={kind} onChange={(e) => setKind(e.target.value as IqKind)} aria-label="Kind of plot" title="Kind of plot">
          {IQ_KINDS.map((k) => (
            <option key={k} value={k} disabled={k === 'constellation' && signals.some((s) => !s.q)}>
              {KIND_LABEL[k]}
            </option>
          ))}
        </Select>
        {kind === 'constellation' && (
          <>
            <Select value={style} onChange={(e) => setOpt({ style: e.target.value as ConstellationStyle })} aria-label="Style" title="Density: every sample of the window, shaded by how many fall in each place. Dots and vector: the newest samples.">
              <option value="density">Density</option>
              <option value="dots">Dots</option>
              <option value="vector">Vector</option>
            </Select>
            <Select value={opts.modulation} onChange={(e) => setOpt({ modulation: e.target.value as Modulation })} aria-label="Reference constellation" title="The ideal points drawn, and what EVM and MER are measured against">
              {MODULATIONS.map(([v, label]) => (
                <option key={v} value={v}>
                  {label}
                </option>
              ))}
            </Select>
          </>
        )}
        {(kind === 'spectrum' || kind === 'waterfall') && (
          <>
            <Select value={String(fft)} onChange={(e) => setOpt({ fft: Number(e.target.value) })} aria-label="FFT size" title="FFT length: more bins, finer frequency resolution, fewer averages">
              {FFT_SIZES.map((n) => (
                <option key={n} value={String(n)}>
                  FFT {n}
                </option>
              ))}
            </Select>
            <Select value={opts.window || 'hann'} onChange={(e) => setOpt({ window: e.target.value as IqWindow })} aria-label="Window" title="Window function: Hann for most signals, flat top for accurate levels, rectangular for none">
              {WINDOWS.map(([v, label]) => (
                <option key={v} value={v}>
                  {label}
                </option>
              ))}
            </Select>
          </>
        )}
        {kind === 'spectrum' && <IconButton size="small" icon={ArrowUpToLine} active={hold} label={hold ? 'Max hold on: the highest of each bin is kept (H)' : 'Max hold: keep the highest of each bin (H)'} onClick={() => setHold((h) => !h)} />}
        {(kind === 'eye' || (kind === 'constellation' && opts.modulation)) && (
          <Button size="small" variant="ghost" onClick={setSymbolRate} title="Symbols per second: the eye’s period, and where EVM takes the symbols">
            {opts.symbolRate ? formatRate(opts.symbolRate, 'Bd') : 'Symbol rate…'}
          </Button>
        )}
        <span className="grow" />
        {kind !== 'waterfall' && signals.length < MAX_SIGNALS && <IconButton size="small" icon={Plus} label="Add a signal" onClick={(e) => addMenu(e.currentTarget)} />}
        <IconButton size="small" icon={Ruler} active={showMeasure} label={showMeasure ? 'Hide the measurements' : 'Show the measurements'} onClick={() => setShowMeasure((v) => !v)} />
        <IconButton size="small" icon={ImageDown} label="Save as PNG" onClick={() => exportPng('theme')} disabled={!model} />
        <IconButton size="small" icon={Ellipsis} label="More" onClick={(e) => moreMenu(e.currentTarget)} />
      </div>

      <div className="wb-data-legend" role="list" aria-label="Signals">
        {signals.map((s) => {
          const r = resultOf(s)
          return (
            <div key={keyOf(s)} role="listitem" className={['chip', s.hidden && 'off'].filter(Boolean).join(' ')}>
              <button
                type="button"
                className="key"
                aria-pressed={!s.hidden}
                title={`${signalLabel(s)}${s.q ? '' : ' (a real signal)'}\n${s.hidden ? 'Click to show it' : 'Click to hide it'}`}
                onClick={() => update((p) => ({ ...p, signals: (p.signals ?? []).map((x) => (keyOf(x) === keyOf(s) ? { ...x, hidden: !x.hidden } : x)) }))}
              >
                <span className="wb-data-swatch block" style={s.color > 0 ? { background: `var(--plot-${s.color})` } : undefined} aria-hidden />
                <span className="name">{signalLabel(s)}</span>
              </button>
              <span className={['val', r?.missing?.length && 'muted'].filter(Boolean).join(' ')} title={r?.note ?? (r?.missing?.length ? `No series ${r.missing.join(', ')} yet: it appears when samples arrive` : undefined)}>
                {s.hidden ? '' : readout(kind, r, opts.center)}
              </span>
              {s.hidden && <EyeOff size={12} aria-hidden />}
              {signals.length > 1 && <IconButton className="remove" size="small" icon={X} label={`Remove ${signalLabel(s)} from this plot`} onClick={() => update((p) => ({ ...p, signals: (p.signals ?? []).filter((x) => keyOf(x) !== keyOf(s)) }))} />}
            </div>
          )
        })}
        {!signals.length && <span className="wb-data-note">No signals yet: add one with +</span>}
      </div>

      <div className="wb-data-region wb-iq-region" ref={setRegion}>
        {model && (
          <div className="inner" style={{ width: model.width, height: model.height }}>
            <canvas
              ref={setCanvas}
              style={{ width: model.width, height: model.height }}
              tabIndex={0}
              role="img"
              aria-label={`${plot.title}: ${KIND_LABEL[kind].toLowerCase()} of ${shown.map(signalLabel).join(', ') || 'no signals'}. Double-click follows the newest samples.`}
              onPointerMove={onPointerMove}
              onPointerLeave={() => setHover(null)}
              onDoubleClick={tw.follow}
              onKeyDown={onKeyDown}
            />
            {tip && (
              <>
                {layout.panes.map((p, k) =>
                  tip.x >= p.x0 && tip.x <= p.x1 ? (
                    <div key={`v${k}`} className="wb-iq-cross v" style={{ left: Math.round(tip.x), top: p.y0, height: p.y1 - p.y0 }} />
                  ) : null,
                )}
                {kind !== 'spectrum' &&
                  layout.panes.map((p, k) =>
                    tip.y >= p.y0 && tip.y <= p.y1 ? <div key={`h${k}`} className="wb-iq-cross h" style={{ top: Math.round(tip.y), left: p.x0, width: p.x1 - p.x0 }} /> : null,
                  )}
                <div className="wb-data-tip wb-iq-tip" style={{ ...(tip.x > model.width / 2 ? { right: model.width - tip.x + 10 } : { left: tip.x + 10 }), top: Math.max(2, Math.min(tip.y + 10, model.height - 18 * tip.lines.length - 8)) }}>
                  {tip.lines.map((l, k) => (
                    <div key={k}>{l}</div>
                  ))}
                </div>
              </>
            )}
          </div>
        )}
      </div>

      {showMeasure && shown.length > 0 && (
        <IqMeasurements kind={kind} center={opts.center} signals={shown} resultOf={resultOf} rate={firstRate ?? null} window={[t0, t1]} onCopy={() => void copyText(measureText().join('\n'))} />
      )}

      <OverviewBar ext={ext} t0={t0} t1={t1} following={following} onMove={(a) => tw.commit(tw.fixedWindow(a, a + (t1 - t0)))} onFollow={tw.follow} />
    </div>
  )
}

function IqMeasurements({
  kind,
  center,
  signals,
  resultOf,
  rate,
  window: [t0, t1],
  onCopy,
}: {
  kind: IqKind
  center: number
  signals: Signal[]
  resultOf: (s: Signal) => IqResult | undefined
  rate: number | null
  window: [number, number]
  onCopy: () => void
}) {
  const cols = columns(kind, center)
  const first = signals.map(resultOf).find((r) => r && !r.missing?.length)
  const analysed = first?.n !== undefined ? `${first.n.toLocaleString()} samples${first.used !== undefined && first.used < first.n ? ` (${first.used.toLocaleString()} analysed)` : ''}` : ''
  return (
    <div className="wb-data-measure wb-iq-measure" aria-label="Measurements of the window">
      <div className="head">
        <strong>{formatDuration(t1 - t0)}</strong>
        <span className="muted">{[analysed, rate ? formatRate(rate, 'S/s') : '', center ? `centre ${formatHz(center)}` : ''].filter(Boolean).join(' · ')}</span>
        <span className="grow" />
        <Button size="small" variant="ghost" onClick={onCopy}>
          Copy
        </Button>
      </div>
      <table>
        <thead>
          <tr>
            <th>Signal</th>
            {cols.map(([h]) => (
              <th key={h}>{h}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {signals.map((s) => {
            const r = resultOf(s)
            return (
              <tr key={keyOf(s)}>
                <th>
                  <span className="wb-data-swatch block" style={s.color > 0 ? { background: `var(--plot-${s.color})` } : undefined} aria-hidden /> {signalLabel(s)}
                </th>
                {!r ? (
                  <td colSpan={cols.length} className="muted">
                    …
                  </td>
                ) : r.missing?.length || r.note ? (
                  <td colSpan={cols.length} className="note">
                    {r.note ?? `waiting for ${r.missing!.join(', ')}`}
                  </td>
                ) : (
                  cols.map(([h, f]) => <td key={h}>{f(r)}</td>)
                )}
              </tr>
            )
          })}
        </tbody>
      </table>
      {kind === 'constellation' && signals.some((s) => resultOf(s)?.stats?.modulation) && !signals.some((s) => resultOf(s)?.stats?.symbolPhase !== undefined) && (
        <div className="wb-data-note">Every sample is taken as a symbol: set the symbol rate to measure EVM at the symbol instants.</div>
      )}
    </div>
  )
}
