// Shapes of the data slice's REST and events (server/src/data). Times are seconds.

export type Kind = 'analog' | 'digital' | 'events'

export interface SeriesInfo {
  name: string
  kind: Kind
  unit: string
  label: string
  group: string
  offset: number
  maxPoints: number
  rate: number | null
  /** Samples held (events: events). */
  count: number
  /** Samples taken since the last clear, rolled-off ones included. */
  appended: number
  dropped: number
  tStart: number | null
  tEnd: number | null
  /** Times are Unix seconds: a clock rather than time since an instrument started. */
  wall: boolean
  /** The newest value (not for events). */
  last: number | null
  /** Bumped by every clear: a view held for an older one is stale. */
  generation: number
  updatedAt: number
}

export type TraceStyle = '' | 'line' | 'step' | 'dots'

export interface Trace {
  series: string
  /** 1–8: the chart colour (`--plot-N`); 0: none (digital and events are drawn in the text colour). */
  color: number
  hidden?: boolean
  style: TraceStyle
}

export interface Lane {
  title: string
  traces: Trace[]
  min: number | null
  max: number | null
  log?: boolean
  /** Height relative to the other lanes; 0: by kind. */
  weight: number
}

/** `time`: lanes under a time axis. The others analyse I/Q signals over the window in view. */
export type PlotKind = 'time' | 'constellation' | 'spectrum' | 'waterfall' | 'eye'

export const IQ_KINDS = ['constellation', 'spectrum', 'waterfall', 'eye'] as const
export type IqKind = (typeof IQ_KINDS)[number]

/** One signal of an I/Q plot: in-phase and quadrature series sampled together, or one real series (`q` empty). */
export interface Signal {
  i: string
  q: string
  /** 1–8: the chart colour (`--plot-N`). */
  color: number
  hidden?: boolean
}

export type IqWindow = '' | 'hann' | 'hamming' | 'blackman' | 'flattop' | 'rect'
export type Modulation = '' | 'bpsk' | 'qpsk' | '8psk' | '16qam' | '64qam'
export type ConstellationStyle = '' | 'density' | 'dots' | 'vector'

/** How an I/Q plot analyses its window. Empty and null take defaults. */
export interface IqOpts {
  /** FFT length, a power of two 64–16384; 0: 1024. */
  fft: number
  window: IqWindow
  /** RF centre frequency (Hz), added to every frequency shown. */
  center: number
  /** Samples per second; null: the series' rate, else their times. */
  rate: number | null
  symbolRate: number | null
  modulation: Modulation
  dbMin: number | null
  dbMax: number | null
  /** Half the width of the I/Q (or eye value) axes; null: fitted. */
  scale: number | null
  style: ConstellationStyle
  /** Newest samples the dots and vector styles draw; 0: 2000. */
  points: number
}

export interface PlotConfig {
  id: string
  title: string
  /** Absent in plots stored before there were kinds: a time plot. */
  kind?: PlotKind
  lanes: Lane[]
  signals?: Signal[]
  iq?: IqOpts
  /** Seconds in view while following; 0: everything captured. */
  span: number
  follow: boolean
  linked: boolean
  markers: string[]
}

export interface SourceInfo {
  id: string
  path: string
  format: 'csv' | 'jsonl' | 'vcd' | 'iq'
  /** I/Q recordings: the SigMF sample type, rate, centre frequency and the two series. */
  sampleFormat?: string
  rate?: number
  centerHz?: number | null
  i?: string
  q?: string
  follow: boolean
  state: 'waiting' | 'running' | 'done' | 'stopped' | 'error'
  rows: number
  samples: number
  skipped: number
  bytes: number
  error: string | null
  series: string[]
  startedAt: number
  updatedAt: number
}

export interface Snapshot {
  series: SeriesInfo[]
  plots: PlotConfig[]
  sources: SourceInfo[]
}

/** What the server returns for one series over a window (`POST …/data/view`). */
export interface SeriesView {
  kind?: Kind
  missing?: boolean
  generation?: number
  tStart?: number | null
  tEnd?: number | null
  count?: number
  /** Samples in the window before thinning. */
  n?: number
  thinned?: boolean
  t?: number[]
  /** null: a failed reading. */
  v?: (number | null)[]
  events?: [number, string][]
}

export interface RangeStats {
  kind?: Kind
  unit?: string
  missing?: boolean
  count?: number
  failed?: number
  from?: number | null
  to?: number | null
  duration?: number
  min?: number
  max?: number
  peakToPeak?: number
  mean?: number
  rms?: number
  stddev?: number
  median?: number
  p95?: number
  p99?: number
  integral?: number
  timeMean?: number | null
  first?: number
  last?: number
  // digital
  highTime?: number
  lowTime?: number
  duty?: number | null
  rising?: number
  falling?: number
  frequency?: number | null
  period?: number | null
  minHigh?: number | null
  maxHigh?: number | null
  minLow?: number | null
  maxLow?: number | null
  distinct?: number
}

export interface PlotParams {
  projectId: string
  plotId: string
}

// ---------------------------------------------------------------- I/Q analysis (`POST …/data/iq`)

/** Measurements of a signal over the window (`stats` of a constellation or eye). */
export interface IqStats {
  count?: number
  /** Mean power in the values' unit squared, and in dB (full scale 1.0 is 0 dB). */
  power?: number
  powerDb?: number
  rms?: number
  peak?: number
  paprDb?: number
  dcI?: number
  dcQ?: number
  dcDb?: number
  gainImbalanceDb?: number
  quadratureDeg?: number
  modulation?: string
  symbols?: number
  evmPct?: number
  evmDb?: number
  merDb?: number
  /** Where the ideal points are in the samples' units: scaled by this, turned by this. */
  refScale?: number
  refPhaseDeg?: number
  symbolPhase?: number
}

/** What a spectrum measures. Frequencies are offsets from the centre. */
export interface SpectrumStats {
  powerDb?: number
  peakHz?: number
  peakDb?: number
  floorDb?: number
  snrDb?: number
  obwLowHz?: number
  obwHighHz?: number
  obwHz?: number
}

export interface IqResult {
  i: string
  q: string
  unit: string
  /** Series not there yet. */
  missing?: string[]
  /** Samples in the window, and how many were analysed. */
  n?: number
  used?: number
  rate?: number | null
  /** Why nothing was drawn (no rate, too few samples, no symbol rate). */
  note?: string
  // constellation
  range?: number
  grid?: number
  /** grid × grid shades, row 0 at the top: 0 empty, 1–255 more samples (log). */
  density?: string
  outside?: number
  dotsUnit?: number
  dotsI?: number[]
  dotsQ?: number[]
  stats?: IqStats & SpectrumStats
  // spectrum and waterfall
  fft?: number
  f0?: number
  df?: number
  db?: number[]
  segments?: number
  rbw?: number
  binHz?: number
  rows?: number
  cols?: number
  from?: number
  rowDt?: number
  lo?: number
  hi?: number
  /** rows × cols shades between `lo` and `hi` dB, row 0 the oldest; 0: no samples. */
  image?: string
  // eye
  sps?: number
  w?: number
  h?: number
  symbols?: number
  eyeI?: string
  eyeQ?: string
}

export interface IqResponse {
  kind: IqKind
  results: IqResult[]
}
