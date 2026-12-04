//! I/Q analysis: what constellation, spectrum, waterfall and eye plots draw.
//!
//! An RF capture is two series sampled together, the in-phase (I) and quadrature (Q) parts of the
//! complex baseband signal; a probe waveform is one real series. A plot of one of these kinds names
//! them (`plots::Signal`), the browser asks for the window in view at its size (`POST data/iq`) and
//! gets back what it draws, computed here from the samples of the window:
//!
//! * **constellation**: a density grid of where the samples fall (every sample of the window, so a
//!   capture of millions costs a grid of bytes), or the newest points for the dots and vector
//!   styles; with measurements: power, PAPR, DC offset, I/Q gain and phase imbalance, and EVM and
//!   MER against an ideal constellation;
//! * **spectrum**: Welch's averaged periodogram (segments of `fft` samples, half overlapping,
//!   windowed), reduced to the plot's width keeping each column's peak; its peak, noise floor,
//!   channel power and 99 % occupied bandwidth;
//! * **waterfall**: one averaged spectrum per row, as shades from 1 to 255 between a low and a high
//!   dB (0: no samples there);
//! * **eye**: the signal folded over two symbol periods, each stretch between two samples drawn
//!   into a density grid (I and Q apart).
//!
//! Samples are copied out of the project's lock by [`extract`] (bounded: at most [`MAX_PAIRS`],
//! spread over the window in runs long enough to transform) and analysed off it. Nothing is kept:
//! a reload, a second browser and an agent's `data_query` get the same answer.
//!
//! Power is in dB of the values' own unit squared: a full-scale tone (amplitude 1) reads 0 dB, a
//! real one −3 dB (its RMS power). Frequencies are offsets from the centre (`IqOpts::center` is
//! added by whoever shows them).

use std::f64::consts::PI;

use base64::Engine;
use serde_json::{Value, json};

use super::plots::{IqOpts, PlotKind, Signal};
use super::series::Series;

pub const DEFAULT_FFT: usize = 1024;
/// Pairs of one signal an analysis takes at most: the whole window when it holds no more, else
/// runs of consecutive samples spread evenly over it.
pub const MAX_PAIRS: usize = 1_000_000;
/// Samples transformed per spectrum at most (segments are chosen evenly past this).
const FFT_WORK: usize = 2_000_000;
pub const MAX_GRID: usize = 512;
const MIN_GRID: usize = 32;
const MAX_ROWS: usize = 400;
const MAX_COLS: usize = 4096;
const DEFAULT_POINTS: usize = 2000;
/// Symbols measured for EVM at most (the newest).
const MAX_SYMBOLS: usize = 200_000;
/// Values a fitted axis is taken from at most (an even sample of the window).
const FIT_SAMPLE: usize = 200_000;

/// The paired samples of one signal over a window, in time order.
#[derive(Debug, Clone, Default)]
pub struct Samples {
    pub t: Vec<f64>,
    pub i: Vec<f64>,
    /// Empty for a real signal.
    pub q: Vec<f64>,
    /// Pairs the window held, before any were left out.
    pub n: usize,
}

impl Samples {
    pub fn complex(&self) -> bool {
        !self.q.is_empty()
    }

    pub fn len(&self) -> usize {
        self.t.len()
    }

    pub fn is_empty(&self) -> bool {
        self.t.is_empty()
    }

    fn q_at(&self, k: usize) -> f64 {
        if self.q.is_empty() { 0.0 } else { self.q[k] }
    }

    /// A real signal (for tests and synthetic input).
    #[cfg(test)]
    pub fn real(t: Vec<f64>, i: Vec<f64>) -> Samples {
        let n = t.len();
        Samples { t, i, q: vec![], n }
    }

    #[cfg(test)]
    pub fn iq(t: Vec<f64>, i: Vec<f64>, q: Vec<f64>) -> Samples {
        let n = t.len();
        Samples { t, i, q, n }
    }
}

/// Two times are one instant: equal but for the last bits a different way of computing them leaves.
fn same_time(a: f64, b: f64) -> bool {
    (a - b).abs() <= 4.0 * f64::EPSILON * a.abs().max(b.abs())
}

/// Which stored samples of `i` and `q` make the pairs of a window.
enum Pairing {
    /// Sample `a + k` of `i` (and `c + k` of `q`) for `k` below `n`.
    Aligned { a: usize, c: usize, n: usize },
    /// Pairs found by time, newest first collected (in time order).
    Joined(Vec<(usize, usize)>),
}

/// The samples of `i` (and `q`, paired by time) inside `[from, to]` (display times; infinite ends
/// are open): all of them when there are at most `budget`, else `budget / chunk` runs of `chunk`
/// consecutive pairs spread evenly over the window, so the analysis covers the window and each run is
/// long enough to transform. Pairs with a failed reading are left out (a gap).
pub fn extract(i: &Series, q: Option<&Series>, from: f64, to: f64, budget: usize, chunk: usize) -> Samples {
    let (a, b) = i.range(from, to);
    let pairing = match q {
        None => Pairing::Aligned { a, c: 0, n: b - a },
        Some(qs) => {
            let (c, d) = qs.range(from, to);
            let n = b - a;
            // Sent together (one batch, one file): the same times, sample for sample.
            let aligned = n == d - c && n > 0 && [0, n / 2, n - 1].iter().all(|&k| same_time(i.sample(a + k).0, qs.sample(c + k).0));
            if aligned || n == 0 || d == c {
                Pairing::Aligned { a, c, n: if aligned { n } else { 0 } }
            } else {
                // Otherwise matched by time, from the newest back, at most `budget`.
                let mut out = Vec::new();
                let (mut x, mut y) = (b, d);
                while x > a && y > c && out.len() < budget {
                    let (ti, tq) = (i.sample(x - 1).0, qs.sample(y - 1).0);
                    if same_time(ti, tq) {
                        out.push((x - 1, y - 1));
                        x -= 1;
                        y -= 1;
                    } else if ti > tq {
                        x -= 1;
                    } else {
                        y -= 1;
                    }
                }
                out.reverse();
                Pairing::Joined(out)
            }
        }
    };
    let n = match &pairing {
        Pairing::Aligned { n, .. } => *n,
        Pairing::Joined(l) => l.len(),
    };
    let mut out = Samples { n, ..Samples::default() };
    let mut take = |k: usize| {
        let (ki, kq) = match &pairing {
            Pairing::Aligned { a, c, .. } => (a + k, c + k),
            Pairing::Joined(l) => l[k],
        };
        let (t, vi) = i.sample(ki);
        let vq = match q {
            Some(qs) => qs.sample(kq).1,
            None => 0.0,
        };
        if !t.is_finite() || !vi.is_finite() || !vq.is_finite() {
            return;
        }
        out.t.push(t);
        out.i.push(vi);
        if q.is_some() {
            out.q.push(vq);
        }
    };
    let budget = budget.max(1);
    if n <= budget {
        for k in 0..n {
            take(k);
        }
    } else {
        let chunk = chunk.clamp(1, budget);
        let m = (budget / chunk).max(1);
        for j in 0..m {
            let start = if m == 1 { n - chunk } else { j * (n - chunk) / (m - 1) };
            for k in start..start + chunk {
                take(k);
            }
        }
    }
    out
}

/// Samples per second: as given, else the series', else the median spacing of the samples.
pub fn rate_of(given: Option<f64>, series_rate: Option<f64>, t: &[f64]) -> Option<f64> {
    if let Some(r) = given.or(series_rate) {
        return Some(r);
    }
    let start = t.len().saturating_sub(4097);
    let mut d: Vec<f64> = t[start..].windows(2).map(|w| w[1] - w[0]).filter(|x| *x > 0.0).collect();
    if d.is_empty() {
        return None;
    }
    let mid = d.len() / 2;
    d.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
    let m = d[mid];
    (m > 0.0 && m.is_finite()).then(|| 1.0 / m)
}

/// Stretches of evenly spaced samples, `[start, end)`: a gap of more than one and a half sample
/// periods (a pause, a failed reading, the seam between two runs `extract` took) starts a new one.
fn runs(t: &[f64], rate: f64) -> Vec<(usize, usize)> {
    let limit = 1.5 / rate;
    let mut out = vec![];
    let mut s = 0;
    for k in 1..t.len() {
        if t[k] - t[k - 1] > limit {
            out.push((s, k));
            s = k;
        }
    }
    if !t.is_empty() {
        out.push((s, t.len()));
    }
    out
}

// ---------------------------------------------------------------- FFT

/// A radix-2 FFT of one length, its twiddles computed once.
pub struct Fft {
    n: usize,
    tw_re: Vec<f64>,
    tw_im: Vec<f64>,
    rev: Vec<u32>,
}

impl Fft {
    pub fn new(n: usize) -> Fft {
        assert!(n.is_power_of_two() && n >= 2, "an FFT length is a power of two");
        let bits = n.trailing_zeros();
        let rev = (0..n as u32).map(|k| k.reverse_bits() >> (32 - bits)).collect();
        let (tw_re, tw_im) = (0..n / 2)
            .map(|k| {
                let a = -2.0 * PI * k as f64 / n as f64;
                (a.cos(), a.sin())
            })
            .unzip();
        Fft { n, tw_re, tw_im, rev }
    }

    /// Transform in place (forward, unscaled).
    pub fn run(&self, re: &mut [f64], im: &mut [f64]) {
        let n = self.n;
        for k in 0..n {
            let r = self.rev[k] as usize;
            if r > k {
                re.swap(k, r);
                im.swap(k, r);
            }
        }
        let mut size = 2;
        while size <= n {
            let half = size / 2;
            let step = n / size;
            for start in (0..n).step_by(size) {
                for k in 0..half {
                    let (wr, wi) = (self.tw_re[k * step], self.tw_im[k * step]);
                    let (a, b) = (start + k, start + k + half);
                    let xr = re[b] * wr - im[b] * wi;
                    let xi = re[b] * wi + im[b] * wr;
                    re[b] = re[a] - xr;
                    im[b] = im[a] - xi;
                    re[a] += xr;
                    im[a] += xi;
                }
            }
            size *= 2;
        }
    }
}

/// A window function of `n` points (periodic, as an FFT wants).
pub fn window(name: &str, n: usize) -> Vec<f64> {
    let coef: &[f64] = match name {
        "rect" => &[1.0],
        "hamming" => &[0.54, 0.46],
        // The 4-term Blackman-Harris: sidelobes below −92 dB.
        "blackman" => &[0.35875, 0.48829, 0.14128, 0.01168],
        // Flat top: amplitudes read true within a fraction of a dB wherever a tone falls.
        "flattop" => &[0.21557895, 0.41663158, 0.277263158, 0.083578947, 0.006947368],
        _ => &[0.5, 0.5],
    };
    (0..n)
        .map(|k| {
            let x = 2.0 * PI * k as f64 / n as f64;
            coef.iter().enumerate().map(|(m, a)| if m % 2 == 1 { -a } else { *a } * (m as f64 * x).cos()).sum()
        })
        .collect()
}

/// Welch's method: windowed segments transformed and their power averaged per bin.
struct Welch {
    n: usize,
    complex: bool,
    fft: Fft,
    win: Vec<f64>,
    wsum: f64,
    acc: Vec<f64>,
    count: usize,
    re: Vec<f64>,
    im: Vec<f64>,
    name: String,
}

impl Welch {
    fn new(n: usize, complex: bool, window_name: &str) -> Welch {
        let win = window(window_name, n);
        let wsum = win.iter().sum();
        Welch { n, complex, fft: Fft::new(n), win, wsum, acc: vec![0.0; n], count: 0, re: vec![0.0; n], im: vec![0.0; n], name: window_name.to_string() }
    }

    /// Add the segment of `s` at `[start, start + len)` (`len` at most `n`; a shorter one is
    /// windowed on its own length and zero-padded).
    fn add(&mut self, s: &Samples, start: usize, len: usize) {
        let len = len.min(self.n);
        if len < 2 {
            return;
        }
        let short;
        let (w, wsum) = if len == self.n {
            (&self.win, self.wsum)
        } else {
            short = window(&self.name, len);
            let sum = short.iter().sum();
            (&short, sum)
        };
        for k in 0..self.n {
            if k < len {
                self.re[k] = s.i[start + k] * w[k];
                self.im[k] = if self.complex { s.q[start + k] * w[k] } else { 0.0 };
            } else {
                self.re[k] = 0.0;
                self.im[k] = 0.0;
            }
        }
        self.fft.run(&mut self.re, &mut self.im);
        let norm = 1.0 / (wsum * wsum).max(f64::MIN_POSITIVE);
        for k in 0..self.n {
            self.acc[k] += (self.re[k] * self.re[k] + self.im[k] * self.im[k]) * norm;
        }
        self.count += 1;
    }

    /// Power per bin (linear), in the order shown: −fs/2 … fs/2 for a complex signal (the first
    /// bin's offset is −fs/2), 0 … fs/2 for a real one (one-sided: the other half folded in).
    fn power(&self) -> Vec<f64> {
        let c = self.count.max(1) as f64;
        let n = self.n;
        if self.complex {
            (0..n).map(|m| self.acc[(m + n / 2) % n] / c).collect()
        } else {
            (0..=n / 2).map(|m| self.acc[m] / c * if m == 0 || m == n / 2 { 1.0 } else { 2.0 }).collect()
        }
    }

    /// Equivalent noise bandwidth of the window, in bins.
    fn enbw(&self) -> f64 {
        let w2: f64 = self.win.iter().map(|w| w * w).sum();
        self.n as f64 * w2 / (self.wsum * self.wsum)
    }
}

fn db(p: f64) -> f64 {
    if p > 0.0 { (10.0 * p.log10()).max(-300.0) } else { -300.0 }
}

/// Segments of `n` (half overlapping) inside the runs, at most `max`, chosen evenly when there are
/// more; when no run holds `n`, the longest (newest of equals) as one short segment.
fn segments(runs: &[(usize, usize)], n: usize, max: usize) -> Vec<(usize, usize)> {
    let hop = (n / 2).max(1);
    let mut all = vec![];
    for &(a, b) in runs {
        let mut s = a;
        while s + n <= b {
            all.push((s, n));
            s += hop;
        }
    }
    if all.is_empty() {
        if let Some(&(a, b)) = runs.iter().rev().max_by_key(|r| r.1 - r.0) {
            if b - a >= 2 {
                return vec![(a, b - a)];
            }
        }
        return vec![];
    }
    pick_evenly(all, max)
}

fn pick_evenly<T: Copy>(all: Vec<T>, max: usize) -> Vec<T> {
    let max = max.max(1);
    if all.len() <= max {
        return all;
    }
    if max == 1 {
        return vec![all[all.len() - 1]];
    }
    (0..max).map(|j| all[j * (all.len() - 1) / (max - 1)]).collect()
}

/// `values` reduced to `cols` columns keeping each column's highest (a narrow peak survives), with
/// the offset of the first column's centre and the spacing, given the bins' own.
fn reduce_max(values: &[f64], f0: f64, df: f64, cols: usize) -> (Vec<f64>, f64, f64) {
    let b = values.len();
    if cols == 0 || b <= cols {
        return (values.to_vec(), f0, df);
    }
    let out = (0..cols)
        .map(|c| {
            let (lo, hi) = (c * b / cols, ((c + 1) * b / cols).max(c * b / cols + 1));
            values[lo..hi.min(b)].iter().copied().fold(f64::NEG_INFINITY, f64::max)
        })
        .collect();
    let step = df * b as f64 / cols as f64;
    (out, f0 + (step - df) / 2.0, step)
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// What a spectrum shows of one signal.
pub struct Spectrum {
    /// dB per bin, in display order.
    pub db: Vec<f64>,
    /// Offset of the first bin from the centre, and the spacing (Hz).
    pub f0: f64,
    pub df: f64,
    pub segments: usize,
    /// Resolution bandwidth: the window's noise bandwidth in Hz.
    pub rbw: f64,
    linear: Vec<f64>,
    enbw: f64,
}

impl Spectrum {
    /// The highest bin: its frequency (between bins, from the neighbours) and power.
    pub fn peak(&self) -> Option<(f64, f64)> {
        let (k, &p) = self.db.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
        let mut delta = 0.0;
        if k > 0 && k + 1 < self.db.len() {
            let (a, c) = (self.db[k - 1], self.db[k + 1]);
            let den = a - 2.0 * p + c;
            if den.abs() > 1e-12 {
                delta = (0.5 * (a - c) / den).clamp(-0.5, 0.5);
            }
        }
        Some((self.f0 + (k as f64 + delta) * self.df, p))
    }

    /// The median bin: where the noise floor is when the signal takes less than half the band.
    pub fn floor(&self) -> Option<f64> {
        if self.db.is_empty() {
            return None;
        }
        let mut v = self.db.clone();
        let mid = v.len() / 2;
        v.select_nth_unstable_by(mid, |a, b| a.total_cmp(b));
        Some(v[mid])
    }

    /// The power of the whole band, dB (the bins' sum over the window's noise bandwidth).
    pub fn total(&self) -> f64 {
        db(self.linear.iter().sum::<f64>() / self.enbw.max(1e-12))
    }

    /// The band holding 99 % of the power: its lower and upper edge (offsets, Hz).
    pub fn occupied(&self) -> Option<(f64, f64)> {
        let total: f64 = self.linear.iter().sum();
        if !(total > 0.0) {
            return None;
        }
        let (mut acc, mut lo, mut hi) = (0.0, None, None);
        for (k, p) in self.linear.iter().enumerate() {
            acc += p;
            if lo.is_none() && acc >= total * 0.005 {
                lo = Some(k);
            }
            if hi.is_none() && acc >= total * 0.995 {
                hi = Some(k);
            }
        }
        let (lo, hi) = (lo?, hi?);
        Some((self.f0 + (lo as f64 - 0.5) * self.df, self.f0 + (hi as f64 + 0.5) * self.df))
    }
}

/// The averaged spectrum of `s` over its runs: `fft` bins, at most `max_segments` segments.
pub fn spectrum(s: &Samples, rate: f64, fft: usize, window_name: &str, max_segments: usize) -> Option<Spectrum> {
    let segs = segments(&runs(&s.t, rate), fft, max_segments);
    if segs.is_empty() {
        return None;
    }
    let mut w = Welch::new(fft, s.complex(), window_name);
    for &(a, len) in &segs {
        w.add(s, a, len);
    }
    let linear = w.power();
    let df = rate / fft as f64;
    let f0 = if s.complex() { -rate / 2.0 } else { 0.0 };
    let enbw = w.enbw();
    Some(Spectrum { db: linear.iter().map(|&p| db(p)).collect(), f0, df, segments: w.count, rbw: enbw * df, linear, enbw })
}

// ---------------------------------------------------------------- measurements

/// The ideal constellation, at unit mean power.
pub fn ideal(modulation: &str) -> Vec<(f64, f64)> {
    let square = |levels: &[f64]| -> Vec<(f64, f64)> {
        let pts: Vec<(f64, f64)> = levels.iter().flat_map(|&a| levels.iter().map(move |&b| (a, b))).collect();
        let p = pts.iter().map(|(a, b)| a * a + b * b).sum::<f64>() / pts.len() as f64;
        pts.into_iter().map(|(a, b)| (a / p.sqrt(), b / p.sqrt())).collect()
    };
    match modulation {
        "bpsk" => vec![(1.0, 0.0), (-1.0, 0.0)],
        "qpsk" => {
            let h = std::f64::consts::FRAC_1_SQRT_2;
            vec![(h, h), (-h, h), (-h, -h), (h, -h)]
        }
        "8psk" => (0..8).map(|k| ((k as f64 * PI / 4.0).cos(), (k as f64 * PI / 4.0).sin())).collect(),
        "16qam" => square(&[-3.0, -1.0, 1.0, 3.0]),
        "64qam" => square(&[-7.0, -5.0, -3.0, -1.0, 1.0, 3.0, 5.0, 7.0]),
        _ => vec![],
    }
}

/// The order of the constellation's rotational symmetry: raising a symbol to it removes the data.
fn symmetry(modulation: &str) -> u32 {
    match modulation {
        "bpsk" => 2,
        "8psk" => 8,
        _ => 4,
    }
}

fn cpow(re: f64, im: f64, m: u32) -> (f64, f64) {
    let (r, a) = ((re * re + im * im).sqrt(), im.atan2(re));
    let r = r.powi(m as i32);
    (r * (a * m as f64).cos(), r * (a * m as f64).sin())
}

/// One symbol per period: the samples at the instant of each symbol where the signal has the most
/// power (the eye's centre), linearly interpolated; with that instant as a fraction of a symbol (0–1).
fn symbol_points(s: &Samples, rate: f64, symbol_rate: f64) -> (Vec<(f64, f64)>, f64) {
    const P: usize = 16;
    let rs = runs(&s.t, rate);
    let at = |pos: f64, base: usize| -> (f64, f64) {
        let k = pos.floor() as usize;
        let f = pos - k as f64;
        let a = base + k;
        let b = (a + 1).min(s.len() - 1);
        (s.i[a] + (s.i[b] - s.i[a]) * f, s.q_at(a) + (s.q_at(b) - s.q_at(a)) * f)
    };
    // The symbol instants are fixed in time (`m / symbol_rate + phase`), so every run agrees.
    let visit = |phase: f64, f: &mut dyn FnMut((f64, f64))| {
        for &(a, b) in &rs {
            if b - a < 2 {
                continue;
            }
            let t0 = s.t[a];
            let first = ((t0 * symbol_rate - phase).ceil()) as i64;
            let mut m = first;
            loop {
                let ts = (m as f64 + phase) / symbol_rate;
                let pos = (ts - t0) * rate;
                if pos > (b - a - 1) as f64 {
                    break;
                }
                if pos >= 0.0 {
                    f(at(pos, a));
                }
                m += 1;
            }
        }
    };
    let energy: Vec<f64> = (0..P)
        .map(|p| {
            let (mut e, mut n) = (0.0, 0usize);
            visit(p as f64 / P as f64, &mut |(x, y)| {
                e += x * x + y * y;
                n += 1;
            });
            if n > 0 { e / n as f64 } else { f64::NEG_INFINITY }
        })
        .collect();
    let top = energy.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    // Where the pulse is flat (NRZ) many instants tie: the middle of them is the eye's centre.
    let phase = if top.is_finite() { plateau_centre(&energy.iter().map(|&e| e >= top - top.abs() * 1e-6).collect::<Vec<_>>()) } else { 0.0 };
    let mut pts = vec![];
    visit(phase, &mut |p| pts.push(p));
    if pts.len() > MAX_SYMBOLS {
        pts.drain(..pts.len() - MAX_SYMBOLS);
    }
    (pts, phase)
}

/// The middle of the longest run of `on` around a circle of phases, as a fraction of the circle.
fn plateau_centre(on: &[bool]) -> f64 {
    let p = on.len();
    let Some(off) = on.iter().position(|x| !x) else { return 0.0 };
    let (mut best, mut best_len, mut run_start, mut run_len) = (0.0, 0, 0, 0);
    for j in 1..=p {
        if on[(off + j) % p] {
            if run_len == 0 {
                run_start = off + j;
            }
            run_len += 1;
            if run_len > best_len {
                best_len = run_len;
                best = run_start as f64 + (run_len - 1) as f64 / 2.0;
            }
        } else {
            run_len = 0;
        }
    }
    (best / p as f64).rem_euclid(1.0)
}

/// What a measurement of one signal says, as the viewer and `data_query` show it.
pub fn measure(s: &Samples, rate: Option<f64>, opts: &IqOpts) -> Value {
    let n = s.len();
    if n == 0 {
        return json!({ "count": 0 });
    }
    let nf = n as f64;
    let (mut si, mut sq, mut p, mut peak) = (0.0, 0.0, 0.0, 0.0f64);
    for k in 0..n {
        let (x, y) = (s.i[k], s.q_at(k));
        si += x;
        sq += y;
        let m = x * x + y * y;
        p += m;
        peak = peak.max(m);
    }
    let (mi, mq, power) = (si / nf, sq / nf, p / nf);
    let mut out = json!({
        "count": n,
        "power": power,
        "powerDb": db(power),
        "rms": power.sqrt(),
        "peak": peak.sqrt(),
        "paprDb": if power > 0.0 { db(peak / power) } else { 0.0 },
        "dcI": mi,
        "dcQ": mq,
        // The DC offset against the signal's power (carrier leakage of an I/Q mixer).
        "dcDb": if power > 0.0 { db((mi * mi + mq * mq) / power) } else { -300.0 },
    });
    if s.complex() {
        let (mut vi, mut vq, mut c) = (0.0, 0.0, 0.0);
        for k in 0..n {
            let (x, y) = (s.i[k] - mi, s.q[k] - mq);
            vi += x * x;
            vq += y * y;
            c += x * y;
        }
        if vi > 0.0 && vq > 0.0 {
            // Gain imbalance: the I branch's power over the Q branch's. Quadrature error: how far from
            // 90° apart they are, from their correlation (a signal whose I and Q are independent).
            out["gainImbalanceDb"] = json!(db(vi / vq));
            out["quadratureDeg"] = json!((c / (vi * vq).sqrt()).clamp(-1.0, 1.0).asin().to_degrees());
        }
    }
    let modulation = opts.modulation.as_str();
    let ideal_pts = ideal(modulation);
    if !ideal_pts.is_empty() && s.complex() {
        let sps = rate.zip(opts.symbol_rate).map(|(r, sr)| r / sr);
        let (sym, phase) = match (rate, opts.symbol_rate) {
            (Some(r), Some(sr)) if sps.is_some_and(|x| x >= 1.5) => symbol_points(s, r, sr),
            _ => {
                let from = n.saturating_sub(MAX_SYMBOLS);
                ((from..n).map(|k| (s.i[k], s.q[k])).collect(), 0.0)
            }
        };
        if let Some(e) = evm(&sym, &ideal_pts, symmetry(modulation)) {
            out["modulation"] = json!(modulation);
            out["symbols"] = json!(sym.len());
            out["evmPct"] = json!(e.evm * 100.0);
            out["evmDb"] = json!(20.0 * e.evm.max(1e-15).log10());
            out["merDb"] = json!(e.mer_db);
            out["refScale"] = json!(e.scale);
            out["refPhaseDeg"] = json!(e.phase.to_degrees());
            if sps.is_some_and(|x| x >= 1.5) {
                out["symbolPhase"] = json!(phase);
            }
        }
    }
    out
}

struct Evm {
    /// RMS error vector over the ideal constellation's RMS.
    evm: f64,
    mer_db: f64,
    /// What maps the ideal (unit power) constellation onto the samples: a size and a rotation.
    scale: f64,
    phase: f64,
}

/// The error vector magnitude of `sym` against `ideal`: scaled to the ideal's power, turned by the
/// rotation its `m`-th power shows (no carrier tracking: a frequency offset spins the points into
/// rings), each point against the nearest ideal one.
fn evm(sym: &[(f64, f64)], ideal: &[(f64, f64)], m: u32) -> Option<Evm> {
    if sym.is_empty() || ideal.is_empty() {
        return None;
    }
    let p = sym.iter().map(|(a, b)| a * a + b * b).sum::<f64>() / sym.len() as f64;
    if !(p > 0.0) {
        return None;
    }
    let k = (1.0 / p).sqrt();
    let (mut ar, mut ai) = (0.0, 0.0);
    for &(a, b) in sym {
        let (x, y) = cpow(a * k, b * k, m);
        ar += x;
        ai += y;
    }
    let (mut rr, mut ri) = (0.0, 0.0);
    for &(a, b) in ideal {
        let (x, y) = cpow(a, b, m);
        rr += x;
        ri += y;
    }
    // The turn, within one sector of the constellation's symmetry (the rest is the data).
    let phase = if ar.hypot(ai) > 1e-12 && rr.hypot(ri) > 1e-12 {
        let d = (ai.atan2(ar) - ri.atan2(rr) + PI).rem_euclid(2.0 * PI) - PI;
        d / m as f64
    } else {
        0.0
    };
    let (c, sn) = (phase.cos(), phase.sin());
    let (mut err, mut refp) = (0.0, 0.0);
    for &(a, b) in sym {
        // Turned back by `phase`, at unit power.
        let (x, y) = ((a * c + b * sn) * k, (b * c - a * sn) * k);
        let near = ideal.iter().min_by(|u, v| ((u.0 - x).powi(2) + (u.1 - y).powi(2)).total_cmp(&((v.0 - x).powi(2) + (v.1 - y).powi(2)))).copied().unwrap_or((0.0, 0.0));
        err += (x - near.0).powi(2) + (y - near.1).powi(2);
        refp += near.0 * near.0 + near.1 * near.1;
    }
    let ideal_p = ideal.iter().map(|(a, b)| a * a + b * b).sum::<f64>() / ideal.len() as f64;
    let nf = sym.len() as f64;
    Some(Evm { evm: (err / nf / ideal_p).sqrt(), mer_db: if err > 0.0 { db(refp / err) } else { 300.0 }, scale: 1.0 / k, phase })
}

// ---------------------------------------------------------------- grids

/// Round `x` up to 1, 1.2, 1.5, 2, 2.5, 3, 4, 5, 6 or 8 times a power of ten.
fn nice_up(x: f64) -> f64 {
    if !(x > 0.0) || !x.is_finite() {
        return 1.0;
    }
    let m = 10f64.powf(x.log10().floor());
    for f in [1.0, 1.2, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0] {
        if f * m >= x * (1.0 - 1e-12) {
            return f * m;
        }
    }
    10.0 * m
}

/// Half the width of an axis that holds `values`: their 99.9th percentile of magnitude with room
/// around it, rounded up (a glitch far out does not squeeze the rest into a dot).
fn fitted(values: impl Iterator<Item = f64>, count: usize) -> f64 {
    let stride = count.div_ceil(FIT_SAMPLE).max(1);
    let mut v: Vec<f64> = values.step_by(stride).map(f64::abs).filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return 1.0;
    }
    let k = ((v.len() - 1) as f64 * 0.999).round() as usize;
    v.select_nth_unstable_by(k, |a, b| a.total_cmp(b));
    nice_up(v[k] * 1.15)
}

/// Counts as shades: 0 where nothing fell, else 1–255 on a logarithmic scale of the count, so a
/// cell hit once still shows beside one hit a million times.
fn shade(counts: &[u32]) -> Vec<u8> {
    let max = counts.iter().copied().max().unwrap_or(0);
    let l = (max as f64 + 1.0).ln();
    counts.iter().map(|&c| if c == 0 { 0 } else { (1.0 + (254.0 * ((c as f64 + 1.0).ln() / l)).round()).min(255.0) as u8 }).collect()
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A polyline counted into a grid, as a scope's persistence draws a trace: once in every column it
/// passes, over the rows it spans there. Where two segments meet, the column is counted once (a
/// count per segment would brighten every sample instant into a stripe).
struct Pen<'a> {
    g: &'a mut [u32],
    w: usize,
    h: usize,
    /// The column being drawn, and the rows spanned in it so far.
    col: i64,
    lo: f64,
    hi: f64,
}

impl<'a> Pen<'a> {
    fn new(g: &'a mut [u32], w: usize, h: usize) -> Pen<'a> {
        Pen { g, w, h, col: i64::MIN, lo: 0.0, hi: 0.0 }
    }

    /// Count the column being drawn and start none.
    fn lift(&mut self) {
        if self.col >= 0 && (self.col as usize) < self.w && self.hi >= 0.0 && self.lo < self.h as f64 {
            let a = (self.lo.floor() as i64).max(0);
            let b = (self.hi.floor() as i64).min(self.h as i64 - 1);
            for r in a..=b {
                self.g[r as usize * self.w + self.col as usize] += 1;
            }
        }
        self.col = i64::MIN;
    }

    /// From `(x0, y0)` to `(x1, y1)` (cells; `x1 >= x0`), going on from where the last one ended.
    fn line(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        if !(x0.is_finite() && x1.is_finite() && y0.is_finite() && y1.is_finite()) || x1 < 0.0 || x0 >= self.w as f64 {
            self.lift();
            return;
        }
        let slope = if x1 > x0 { (y1 - y0) / (x1 - x0) } else { 0.0 };
        let c0 = (x0.floor() as i64).max(0);
        let c1 = (x1.floor() as i64).min(self.w as i64 - 1);
        for c in c0..=c1 {
            let (xa, xb) = ((c as f64).max(x0), ((c + 1) as f64).min(x1));
            let (ya, yb) = if x1 > x0 { (y0 + slope * (xa - x0), y0 + slope * (xb - x0)) } else { (y0, y1) };
            let (lo, hi) = (ya.min(yb), ya.max(yb));
            if c == self.col {
                self.lo = self.lo.min(lo);
                self.hi = self.hi.max(hi);
            } else {
                self.lift();
                (self.col, self.lo, self.hi) = (c, lo, hi);
            }
        }
    }
}

/// One line on its own (tests).
#[cfg(test)]
fn draw_line(g: &mut [u32], w: usize, h: usize, x0: f64, y0: f64, x1: f64, y1: f64) {
    let mut pen = Pen::new(g, w, h);
    pen.line(x0, y0, x1, y1);
    pen.lift();
}

// ---------------------------------------------------------------- the analyses

/// What one signal of a plot gives an analysis: its samples (`None`: a series is missing).
pub struct Input {
    pub signal: Signal,
    pub samples: Option<Samples>,
    pub series_rate: Option<f64>,
    pub unit: String,
    pub missing: Vec<String>,
}

/// What a request asks of an analysis besides the samples.
#[derive(Debug, Clone)]
pub struct Ask {
    pub kind: PlotKind,
    pub opts: IqOpts,
    pub from: f64,
    pub to: f64,
    /// The plot's size, px: grids and columns follow it.
    pub width: usize,
    pub height: usize,
}

impl Ask {
    pub fn fft(&self) -> usize {
        if self.opts.fft == 0 { DEFAULT_FFT } else { self.opts.fft as usize }
    }

    /// Rows a waterfall has: one per two pixels, fewer for long transforms (they are slow in time anyway).
    pub fn rows(&self) -> usize {
        let cap = (MAX_PAIRS / self.fft()).clamp(64, MAX_ROWS);
        (self.height / 2).clamp(8, cap)
    }

    /// How [`extract`] should take this analysis' samples: a budget and the length of each run.
    pub fn extraction(&self) -> (usize, usize) {
        let n = self.fft();
        match self.kind {
            PlotKind::Spectrum => (MAX_PAIRS, (n * 8).max(65_536)),
            // One run per row, long enough for a segment or several.
            PlotKind::Waterfall => {
                let rows = self.rows();
                let len = (MAX_PAIRS / rows).max(n);
                (len * rows, len)
            }
            _ => (MAX_PAIRS, 65_536),
        }
    }
}

/// Analyse every signal of a plot; one result per signal, in order.
pub fn analyze(ask: &Ask, inputs: Vec<Input>) -> Value {
    let results: Vec<Value> = inputs.into_iter().map(|inp| one(ask, inp)).collect();
    json!({ "kind": ask.kind, "results": results })
}

fn one(ask: &Ask, inp: Input) -> Value {
    let mut out = json!({ "i": inp.signal.i, "q": inp.signal.q, "unit": inp.unit });
    let Some(s) = inp.samples else {
        out["missing"] = json!(inp.missing);
        return out;
    };
    out["n"] = json!(s.n);
    out["used"] = json!(s.len());
    let rate = rate_of(ask.opts.rate, inp.series_rate, &s.t);
    out["rate"] = json!(rate);
    if s.is_empty() {
        return out;
    }
    let need_rate = |out: &mut Value| out["note"] = json!("no sample rate: the samples have no spacing to go by; set the plot's sample rate");
    match ask.kind {
        PlotKind::Constellation => constellation(ask, &s, rate, &mut out),
        PlotKind::Spectrum => match rate {
            Some(r) => spectrum_view(ask, &s, r, &mut out),
            None => need_rate(&mut out),
        },
        PlotKind::Waterfall => match rate {
            Some(r) => waterfall(ask, &s, r, &mut out),
            None => need_rate(&mut out),
        },
        PlotKind::Eye => match rate {
            Some(r) => eye(ask, &s, r, &mut out),
            None => need_rate(&mut out),
        },
        PlotKind::Time => {}
    }
    out
}

/// What an agent reads back of one signal (`data_query`): the measurements, and the spectrum's
/// peak, floor and bandwidths with the centre frequency added (absolute frequencies).
pub fn summary(inp: Input, opts: &IqOpts) -> Value {
    let mut out = json!({ "signal": inp.signal.label(), "i": inp.signal.i, "q": inp.signal.q, "unit": inp.unit });
    let Some(s) = inp.samples else {
        out["missing"] = json!(inp.missing);
        return out;
    };
    let rate = rate_of(opts.rate, inp.series_rate, &s.t);
    out["samplesInWindow"] = json!(s.n);
    out["samplesUsed"] = json!(s.len());
    out["sampleRate"] = json!(rate);
    if s.is_empty() {
        return out;
    }
    out["measurements"] = measure(&s, rate, opts);
    if let (Some(r), Some(sr)) = (rate, opts.symbol_rate) {
        out["samplesPerSymbol"] = json!(r / sr);
    }
    if let Some(r) = rate {
        let n = if opts.fft == 0 { DEFAULT_FFT } else { opts.fft as usize };
        let window_name = if opts.window.is_empty() { "hann" } else { opts.window.as_str() };
        if let Some(sp) = spectrum(&s, r, n, window_name, (FFT_WORK / n).max(1)) {
            let c = opts.center;
            let mut o = json!({ "fft": n, "window": window_name, "centerHz": c, "binHz": sp.df, "rbwHz": sp.rbw, "segments": sp.segments, "powerDb": sp.total() });
            if let Some((f, p)) = sp.peak() {
                o["peakHz"] = json!(c + f);
                o["peakDb"] = json!(p);
            }
            if let Some(fl) = sp.floor() {
                o["floorDb"] = json!(fl);
                if let Some((_, p)) = sp.peak() {
                    o["snrDb"] = json!(p - fl);
                }
            }
            if let Some((lo, hi)) = sp.occupied() {
                o["obwHz"] = json!(hi - lo);
                o["obwLowHz"] = json!(c + lo);
                o["obwHighHz"] = json!(c + hi);
            }
            out["spectrum"] = o;
        }
    }
    out
}

fn constellation(ask: &Ask, s: &Samples, rate: Option<f64>, out: &mut Value) {
    let range = ask.opts.scale.unwrap_or_else(|| fitted((0..s.len()).map(|k| s.i[k].abs().max(s.q_at(k).abs())), s.len()));
    out["range"] = json!(range);
    let style = if ask.opts.style.is_empty() { "density" } else { ask.opts.style.as_str() };
    if style == "density" {
        let g = ask.width.min(ask.height).clamp(MIN_GRID, MAX_GRID);
        let mut counts = vec![0u32; g * g];
        let mut outside = 0usize;
        for k in 0..s.len() {
            let x = (s.i[k] + range) / (2.0 * range) * g as f64;
            let y = (range - s.q_at(k)) / (2.0 * range) * g as f64;
            if x >= 0.0 && y >= 0.0 && x < g as f64 && y < g as f64 {
                counts[y as usize * g + x as usize] += 1;
            } else {
                outside += 1;
            }
        }
        out["grid"] = json!(g);
        out["density"] = json!(b64(&shade(&counts)));
        out["outside"] = json!(outside);
    } else {
        // The newest points, as whole numbers of `range / 32767` (compact, and exact enough to draw).
        let want = if ask.opts.points == 0 { DEFAULT_POINTS } else { ask.opts.points as usize };
        let from = s.len().saturating_sub(want);
        let unit = range / 32767.0;
        out["dotsUnit"] = json!(unit);
        out["dotsI"] = json!((from..s.len()).map(|k| (s.i[k] / unit).round() as i64).collect::<Vec<_>>());
        out["dotsQ"] = json!((from..s.len()).map(|k| (s.q_at(k) / unit).round() as i64).collect::<Vec<_>>());
    }
    out["stats"] = measure(s, rate, &ask.opts);
}

fn spectrum_view(ask: &Ask, s: &Samples, rate: f64, out: &mut Value) {
    let n = ask.fft();
    let window_name = if ask.opts.window.is_empty() { "hann" } else { ask.opts.window.as_str() };
    let Some(sp) = spectrum(s, rate, n, window_name, (FFT_WORK / n).max(1)) else {
        out["note"] = json!("too few samples in view for a spectrum");
        return;
    };
    let cols = ask.width.clamp(16, MAX_COLS);
    let (vals, f0, df) = reduce_max(&sp.db, sp.f0, sp.df, cols);
    out["fft"] = json!(n);
    out["f0"] = json!(f0);
    out["df"] = json!(df);
    out["db"] = json!(vals.into_iter().map(round2).collect::<Vec<_>>());
    out["segments"] = json!(sp.segments);
    out["rbw"] = json!(sp.rbw);
    out["binHz"] = json!(sp.df);
    let mut st = json!({ "powerDb": sp.total() });
    if let Some((f, p)) = sp.peak() {
        st["peakHz"] = json!(f);
        st["peakDb"] = json!(p);
    }
    if let Some(fl) = sp.floor() {
        st["floorDb"] = json!(fl);
        if let Some((_, p)) = sp.peak() {
            st["snrDb"] = json!(p - fl);
        }
    }
    if let Some((lo, hi)) = sp.occupied() {
        st["obwLowHz"] = json!(lo);
        st["obwHighHz"] = json!(hi);
        st["obwHz"] = json!(hi - lo);
    }
    out["stats"] = st;
}

/// The times a window spans: as asked, or the samples' own where an end is open.
fn span_of(ask: &Ask, s: &Samples) -> (f64, f64) {
    let a = if ask.from.is_finite() { ask.from } else { s.t[0] };
    let b = if ask.to.is_finite() { ask.to } else { s.t[s.len() - 1] };
    if b > a { (a, b) } else { (a, a + 1e-9) }
}

fn waterfall(ask: &Ask, s: &Samples, rate: f64, out: &mut Value) {
    let n = ask.fft();
    let window_name = if ask.opts.window.is_empty() { "hann" } else { ask.opts.window.as_str() };
    let rows = ask.rows();
    let (from, to) = span_of(ask, s);
    let row_dt = (to - from) / rows as f64;
    let rs = runs(&s.t, rate);
    let per_row = (FFT_WORK / (rows * n)).max(1);
    let cols = ask.width.clamp(16, MAX_COLS);
    let half = n as f64 / 2.0 / rate;
    let mut image: Vec<Option<Vec<f64>>> = Vec::with_capacity(rows);
    let (mut f0, mut df) = (0.0, 0.0);
    for r in 0..rows {
        let (ta, tb) = (from + r as f64 * row_dt, from + (r + 1) as f64 * row_dt);
        let lo = s.t.partition_point(|&x| x < ta);
        let hi = s.t.partition_point(|&x| x < tb);
        // The row's own segments where it holds enough samples, else one centred on it.
        let inside: Vec<(usize, usize)> = rs.iter().filter_map(|&(a, b)| Some((a.max(lo), b.min(hi))).filter(|(x, y)| y > x)).collect();
        let mut segs: Vec<(usize, usize)> = vec![];
        for &(a, b) in &inside {
            let mut k = a;
            while k + n <= b {
                segs.push((k, n));
                k += (n / 2).max(1);
            }
        }
        if segs.is_empty() {
            let tc = (ta + tb) / 2.0;
            let c = s.t.partition_point(|&x| x < tc).min(s.len() - 1);
            let c = if c > 0 && (tc - s.t[c - 1]).abs() < (s.t[c] - tc).abs() { c - 1 } else { c };
            if (s.t[c] - tc).abs() <= row_dt / 2.0 + half {
                if let Some(&(a, b)) = rs.iter().find(|r| r.0 <= c && c < r.1) {
                    let len = n.min(b - a);
                    let start = c.saturating_sub(n / 2).clamp(a, b - len);
                    if len >= 2 {
                        segs.push((start, len));
                    }
                }
            }
        }
        let segs = pick_evenly(segs, per_row);
        if segs.is_empty() {
            image.push(None);
            continue;
        }
        let mut w = Welch::new(n, s.complex(), window_name);
        for (a, len) in segs {
            w.add(s, a, len);
        }
        let p: Vec<f64> = w.power().into_iter().map(db).collect();
        let (vals, a0, d) = reduce_max(&p, if s.complex() { -rate / 2.0 } else { 0.0 }, rate / n as f64, cols);
        f0 = a0;
        df = d;
        image.push(Some(vals));
    }
    let width = image.iter().flatten().map(Vec::len).next().unwrap_or(0);
    if width == 0 {
        out["note"] = json!("too few samples in view for a waterfall");
        return;
    }
    // The shades span the fixed range, else the floor (a low percentile) to the highest bin.
    let (lo, hi) = match (ask.opts.db_min, ask.opts.db_max) {
        (Some(a), Some(b)) => (a, b),
        (a, b) => {
            let mut all: Vec<f64> = image.iter().flatten().flatten().copied().collect();
            let k = ((all.len() - 1) as f64 * 0.05) as usize;
            all.select_nth_unstable_by(k, |x, y| x.total_cmp(y));
            let floor = all[k];
            let top = all.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let lo = a.unwrap_or((floor - 3.0).floor());
            let hi = b.unwrap_or((top + 3.0).ceil()).max(lo + 10.0);
            (lo, hi)
        }
    };
    let mut bytes = Vec::with_capacity(rows * width);
    for row in &image {
        match row {
            Some(v) => bytes.extend(v.iter().map(|&x| (1.0 + 254.0 * ((x - lo) / (hi - lo)).clamp(0.0, 1.0)).round() as u8)),
            None => bytes.extend(std::iter::repeat_n(0u8, width)),
        }
    }
    out["fft"] = json!(n);
    out["rows"] = json!(rows);
    out["cols"] = json!(width);
    out["from"] = json!(from);
    out["rowDt"] = json!(row_dt);
    out["f0"] = json!(f0);
    out["df"] = json!(df);
    out["lo"] = json!(lo);
    out["hi"] = json!(hi);
    out["image"] = json!(b64(&bytes));
}

fn eye(ask: &Ask, s: &Samples, rate: f64, out: &mut Value) {
    let Some(sr) = ask.opts.symbol_rate else {
        out["note"] = json!("an eye diagram needs the symbol rate: set it on the plot");
        return;
    };
    let sps = rate / sr;
    out["sps"] = json!(sps);
    if sps < 2.0 {
        out["note"] = json!(format!("{sps:.2} samples per symbol: an eye needs at least 2"));
        return;
    }
    let range = ask.opts.scale.unwrap_or_else(|| fitted(s.i.iter().copied().chain(s.q.iter().copied()), s.len() * if s.complex() { 2 } else { 1 }));
    // The symbol centres sit at a quarter and three quarters of the width: two whole eyes.
    let (_, phase) = symbol_points(s, rate, sr);
    let (w, h) = (ask.width.clamp(MIN_GRID, MAX_GRID), ask.height.clamp(MIN_GRID, MAX_GRID));
    let wf = w as f64;
    let rs = runs(&s.t, rate);
    let grid_of = |vals: &[f64]| -> Vec<u8> {
        let mut g = vec![0u32; w * h];
        let px = |k: usize| -> (f64, f64) {
            let u = s.t[k] * sr - phase + 0.5;
            (u.rem_euclid(2.0) / 2.0 * wf, (range - vals[k]) / (2.0 * range) * h as f64)
        };
        let mut pen = Pen::new(&mut g, w, h);
        for &(a, b) in &rs {
            for k in a..b.saturating_sub(1) {
                let ((x0, y0), (x1, y1)) = (px(k), px(k + 1));
                if x1 >= x0 {
                    pen.line(x0, y0, x1, y1);
                } else {
                    // Past the right edge: on from the left one.
                    pen.line(x0, y0, x1 + wf, y1);
                    pen.lift();
                    pen.line(x0 - wf, y0, x1, y1);
                }
            }
            pen.lift();
        }
        shade(&g)
    };
    out["w"] = json!(w);
    out["h"] = json!(h);
    out["range"] = json!(range);
    out["symbols"] = json!(2);
    out["eyeI"] = json!(b64(&grid_of(&s.i)));
    if s.complex() {
        out["eyeQ"] = json!(b64(&grid_of(&s.q)));
    }
    out["stats"] = measure(s, Some(rate), &ask.opts);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::series::Meta;

    fn series(name: &str, t: &[f64], v: &[f64]) -> Series {
        let mut s = Series::new(Meta { name: name.into(), max_points: 10_000_000, ..Meta::default() }.validated().unwrap());
        s.push(t, v).unwrap();
        s
    }

    fn tone(n: usize, rate: f64, f: f64, amp: f64) -> Samples {
        let t: Vec<f64> = (0..n).map(|k| k as f64 / rate).collect();
        let i = t.iter().map(|x| amp * (2.0 * PI * f * x).cos()).collect();
        let q = t.iter().map(|x| amp * (2.0 * PI * f * x).sin()).collect();
        Samples::iq(t, i, q)
    }

    /// A deterministic stream of QPSK symbols (one sample each), with noise of `noise` RMS per branch.
    fn qpsk(n: usize, noise: f64, rot: f64) -> Samples {
        let mut seed = 12345u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 11) as f64) / ((1u64 << 53) as f64)
        };
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let (mut i, mut q) = (vec![], vec![]);
        for _ in 0..n {
            let (a, b) = (if rnd() < 0.5 { h } else { -h }, if rnd() < 0.5 { h } else { -h });
            // Box-Muller.
            let (u1, u2) = (rnd().max(1e-12), rnd());
            let g = (-2.0 * u1.ln()).sqrt();
            let (na, nb) = (g * (2.0 * PI * u2).cos() * noise, g * (2.0 * PI * u2).sin() * noise);
            let (x, y) = (a + na, b + nb);
            i.push(x * rot.cos() - y * rot.sin());
            q.push(x * rot.sin() + y * rot.cos());
        }
        Samples::iq((0..n).map(|k| k as f64).collect(), i, q)
    }

    #[test]
    fn the_fft_matches_a_plain_dft() {
        let n = 64;
        let x: Vec<(f64, f64)> = (0..n).map(|k| ((k as f64 * 0.37).sin() + 0.2, (k as f64 * 1.3).cos() * 0.5)).collect();
        let (mut re, mut im): (Vec<f64>, Vec<f64>) = x.iter().copied().unzip();
        Fft::new(n).run(&mut re, &mut im);
        for f in 0..n {
            let (mut a, mut b) = (0.0, 0.0);
            for (k, &(xr, xi)) in x.iter().enumerate() {
                let ang = -2.0 * PI * (f * k) as f64 / n as f64;
                a += xr * ang.cos() - xi * ang.sin();
                b += xr * ang.sin() + xi * ang.cos();
            }
            assert!((a - re[f]).abs() < 1e-9 && (b - im[f]).abs() < 1e-9, "bin {f}");
        }
    }

    #[test]
    fn a_tone_shows_at_its_frequency_and_amplitude() {
        let rate = 1.0e6;
        // A complex tone at +125 kHz (on a bin), amplitude 0.5: −6 dB.
        let s = tone(16_384, rate, 125_000.0, 0.5);
        let sp = spectrum(&s, rate, 1024, "hann", 100).unwrap();
        let (f, p) = sp.peak().unwrap();
        assert!((f - 125_000.0).abs() < sp.df * 0.1, "{f}");
        assert!((p - 20.0 * 0.5f64.log10()).abs() < 0.05, "{p}");
        assert_eq!(sp.db.len(), 1024);
        assert!((sp.f0 + rate / 2.0).abs() < 1e-9);
        assert!(sp.floor().unwrap() < -100.0, "a clean tone has no floor to speak of");
        // The whole band's power is the tone's.
        assert!((sp.total() - 20.0 * 0.5f64.log10()).abs() < 0.1, "{}", sp.total());
        // Off a bin, the flat top still reads the amplitude.
        let s = tone(16_384, rate, 125_000.0 + 0.37 * rate / 1024.0, 0.5);
        let (_, p) = spectrum(&s, rate, 1024, "flattop", 100).unwrap().peak().unwrap();
        assert!((p + 6.02).abs() < 0.1, "{p}");
        // A negative frequency is on the left half.
        let s = tone(4096, rate, -200_000.0, 1.0);
        let (f, _) = spectrum(&s, rate, 1024, "hann", 100).unwrap().peak().unwrap();
        assert!((f + 200_000.0).abs() < 1000.0, "{f}");
    }

    #[test]
    fn a_real_signal_has_a_one_sided_spectrum() {
        let rate = 48_000.0;
        let t: Vec<f64> = (0..8192).map(|k| k as f64 / rate).collect();
        let v: Vec<f64> = t.iter().map(|x| (2.0 * PI * 3000.0 * x).sin()).collect();
        let sp = spectrum(&Samples::real(t, v), rate, 2048, "hann", 100).unwrap();
        assert_eq!(sp.db.len(), 1025);
        let (f, p) = sp.peak().unwrap();
        assert!((f - 3000.0).abs() < 30.0, "{f}");
        // A sine of amplitude 1 has an RMS power of 1/2: −3 dB.
        assert!((p + 3.01).abs() < 0.1, "{p}");
    }

    #[test]
    fn occupied_bandwidth_holds_the_signal() {
        let rate = 1.0e6;
        // Two tones at ±100 kHz: 99 % of the power lies between them (and a little beyond).
        let mut s = tone(8192, rate, 100_000.0, 1.0);
        let other = tone(8192, rate, -100_000.0, 1.0);
        for k in 0..s.len() {
            s.i[k] += other.i[k];
            s.q[k] += other.q[k];
        }
        let sp = spectrum(&s, rate, 1024, "hann", 100).unwrap();
        let (lo, hi) = sp.occupied().unwrap();
        assert!(lo < -99_000.0 && lo > -105_000.0 && hi > 99_000.0 && hi < 105_000.0, "{lo} {hi}");
    }

    #[test]
    fn i_and_q_pair_by_time_even_when_sent_apart() {
        let t: Vec<f64> = (0..10).map(f64::from).collect();
        let i = series("I", &t, &t.iter().map(|x| x * 10.0).collect::<Vec<_>>());
        // Aligned: the same times.
        let q = series("Q", &t, &t.iter().map(|x| -x).collect::<Vec<_>>());
        let s = extract(&i, Some(&q), 2.0, 5.0, 100, 10);
        assert_eq!((s.t.clone(), s.i.clone(), s.q.clone()), (vec![2.0, 3.0, 4.0, 5.0], vec![20.0, 30.0, 40.0, 50.0], vec![-2.0, -3.0, -4.0, -5.0]));
        // Q missing samples 3 and 7: the pairs are the instants both have.
        let tq: Vec<f64> = t.iter().copied().filter(|x| *x != 3.0 && *x != 7.0).collect();
        let q = series("Q", &tq, &tq.iter().map(|x| -x).collect::<Vec<_>>());
        let s = extract(&i, Some(&q), f64::NEG_INFINITY, f64::INFINITY, 100, 10);
        assert_eq!(s.t, vec![0.0, 1.0, 2.0, 4.0, 5.0, 6.0, 8.0, 9.0]);
        assert!(s.i.iter().zip(&s.q).all(|(a, b)| *a == -10.0 * b));
        // A failed reading leaves its pair out.
        let i = series("I", &[0.0, 1.0, 2.0], &[1.0, f64::NAN, 3.0]);
        let q = series("Q", &[0.0, 1.0, 2.0], &[1.0, 1.0, 1.0]);
        assert_eq!(extract(&i, Some(&q), f64::NEG_INFINITY, f64::INFINITY, 100, 10).t, vec![0.0, 2.0]);
    }

    #[test]
    fn a_big_window_is_taken_in_runs_spread_over_it() {
        let t: Vec<f64> = (0..100_000).map(f64::from).collect();
        let i = series("I", &t, &t);
        let s = extract(&i, None, f64::NEG_INFINITY, f64::INFINITY, 10_000, 1000);
        assert_eq!((s.len(), s.n), (10_000, 100_000));
        assert_eq!((s.t[0], s.t[s.len() - 1]), (0.0, 99_999.0));
        // Ten runs of a thousand: the seams are gaps.
        assert_eq!(runs(&s.t, 1.0).len(), 10);
        assert!(runs(&s.t, 1.0).iter().all(|(a, b)| b - a == 1000));
    }

    #[test]
    fn the_rate_comes_from_the_times_when_nobody_says_it() {
        let t: Vec<f64> = (0..100).map(|k| k as f64 * 1e-6).collect();
        let r = rate_of(None, None, &t).unwrap();
        assert!((r - 1e6).abs() < 1.0, "{r}");
        assert_eq!(rate_of(Some(5.0), Some(7.0), &t), Some(5.0));
        assert_eq!(rate_of(None, Some(7.0), &t), Some(7.0));
        assert_eq!(rate_of(None, None, &[1.0]), None);
    }

    #[test]
    fn evm_of_clean_and_noisy_qpsk() {
        let opts = IqOpts { modulation: "qpsk".into(), ..IqOpts::default() };
        let m = measure(&qpsk(4000, 0.0, 0.0), None, &opts);
        assert!(m["evmPct"].as_f64().unwrap() < 1e-6, "{m}");
        // Noise of 0.05 per branch on unit power: EVM ≈ 7 %, MER ≈ 23 dB.
        let m = measure(&qpsk(20_000, 0.05, 0.0), None, &opts);
        let e = m["evmPct"].as_f64().unwrap();
        assert!((e - 7.07).abs() < 0.5, "{e}");
        assert!((m["merDb"].as_f64().unwrap() - 23.0).abs() < 1.0, "{m}");
        // A constant rotation (a phase offset) is taken out, and said.
        let m = measure(&qpsk(4000, 0.0, 0.3), None, &opts);
        assert!(m["evmPct"].as_f64().unwrap() < 1e-6, "{m}");
        assert!((m["refPhaseDeg"].as_f64().unwrap() - 0.3f64.to_degrees()).abs() < 1e-6, "{m}");
        // Power, PAPR, balance.
        assert!((m["powerDb"].as_f64().unwrap()).abs() < 1e-9);
        assert!(m["paprDb"].as_f64().unwrap().abs() < 1e-9);
        assert!(m["gainImbalanceDb"].as_f64().unwrap().abs() < 0.2);
    }

    #[test]
    fn iq_imbalance_and_dc_are_measured() {
        let mut s = qpsk(20_000, 0.0, 0.0);
        for k in 0..s.len() {
            s.i[k] = s.i[k] * 1.122 + 0.1; // +1 dB on I, and a DC offset
        }
        let m = measure(&s, None, &IqOpts::default());
        assert!((m["gainImbalanceDb"].as_f64().unwrap() - 1.0).abs() < 0.05, "{m}");
        assert!((m["dcI"].as_f64().unwrap() - 0.1).abs() < 0.02, "{m}");
        assert!(m["quadratureDeg"].as_f64().unwrap().abs() < 1.0, "{m}");
    }

    #[test]
    fn symbols_are_taken_at_the_eye_centre() {
        // QPSK at 8 samples per symbol with raised-cosine-like pulses: the energy peaks mid-symbol.
        let (rate, sr) = (8000.0, 1000.0);
        let sym = qpsk(400, 0.0, 0.0);
        let n = 400 * 8;
        let t: Vec<f64> = (0..n).map(|k| k as f64 / rate).collect();
        // Each symbol is a half-sine pulse centred at (m + 0.5) / sr.
        let pulse = |k: usize| (PI * ((k % 8) as f64 + 0.5) / 8.0).sin();
        let i: Vec<f64> = (0..n).map(|k| sym.i[k / 8] * pulse(k)).collect();
        let q: Vec<f64> = (0..n).map(|k| sym.q[k / 8] * pulse(k)).collect();
        let s = Samples::iq(t, i, q);
        let (pts, phase) = symbol_points(&s, rate, sr);
        // The pulses peak between the fourth and fifth sample of eight.
        assert!((phase - 0.4375).abs() < 0.07, "{phase}");
        assert!(pts.len() >= 398);
        let opts = IqOpts { modulation: "qpsk".into(), symbol_rate: Some(sr), ..IqOpts::default() };
        let m = measure(&s, Some(rate), &opts);
        assert!(m["evmPct"].as_f64().unwrap() < 3.0, "{m}");
    }

    #[test]
    fn a_constellation_shades_where_the_samples_fall() {
        let ask = Ask { kind: PlotKind::Constellation, opts: IqOpts::default(), from: f64::NEG_INFINITY, to: f64::INFINITY, width: 64, height: 64 };
        let s = qpsk(1000, 0.0, 0.0);
        let inp = Input { signal: Signal { i: "I".into(), q: "Q".into(), ..Signal::default() }, samples: Some(s), series_rate: Some(1.0), unit: String::new(), missing: vec![] };
        let r = &analyze(&ask, vec![inp])["results"][0];
        assert_eq!(r["grid"], 64);
        assert_eq!(r["range"], 1.0);
        let bytes = base64::engine::general_purpose::STANDARD.decode(r["density"].as_str().unwrap()).unwrap();
        assert_eq!(bytes.len(), 64 * 64);
        // Four lit cells (the four symbols), all at full shade, the rest dark.
        let lit: Vec<usize> = (0..bytes.len()).filter(|&k| bytes[k] > 0).collect();
        assert_eq!(lit.len(), 4, "{lit:?}");
        // (+, +) sits right of centre and above it.
        assert!(lit.iter().any(|&k| k % 64 > 32 && k / 64 < 32));
        assert_eq!(r["stats"]["count"], 1000);
    }

    #[test]
    fn dots_carry_the_newest_points() {
        let ask = Ask { kind: PlotKind::Constellation, opts: IqOpts { style: "dots".into(), points: 10, scale: Some(1.0), ..IqOpts::default() }, from: f64::NEG_INFINITY, to: f64::INFINITY, width: 64, height: 64 };
        let s = Samples::iq((0..100).map(f64::from).collect(), (0..100).map(|k| k as f64 / 100.0).collect(), vec![0.5; 100]);
        let inp = Input { signal: Signal { i: "I".into(), q: "Q".into(), ..Signal::default() }, samples: Some(s), series_rate: None, unit: String::new(), missing: vec![] };
        let r = &analyze(&ask, vec![inp])["results"][0];
        let di = r["dotsI"].as_array().unwrap();
        assert_eq!(di.len(), 10);
        let unit = r["dotsUnit"].as_f64().unwrap();
        assert!((di[9].as_f64().unwrap() * unit - 0.99).abs() < 1e-4);
        assert!((r["dotsQ"][0].as_f64().unwrap() * unit - 0.5).abs() < 1e-4);
    }

    #[test]
    fn a_waterfall_shows_a_tone_that_moves() {
        let rate = 1.0e6;
        // 100 ms at +100 kHz, then 100 ms at −100 kHz.
        let a = tone(100_000, rate, 100_000.0, 1.0);
        let b = tone(100_000, rate, -100_000.0, 1.0);
        let t: Vec<f64> = (0..200_000).map(|k| k as f64 / rate).collect();
        let s = Samples::iq(t, a.i.iter().chain(&b.i).copied().collect(), a.q.iter().chain(&b.q).copied().collect());
        let ask = Ask { kind: PlotKind::Waterfall, opts: IqOpts { fft: 256, ..IqOpts::default() }, from: 0.0, to: 0.2, width: 256, height: 40 };
        let inp = Input { signal: Signal { i: "I".into(), q: "Q".into(), ..Signal::default() }, samples: Some(s), series_rate: Some(rate), unit: String::new(), missing: vec![] };
        let r = &analyze(&ask, vec![inp])["results"][0];
        let (rows, cols) = (r["rows"].as_u64().unwrap() as usize, r["cols"].as_u64().unwrap() as usize);
        assert_eq!((rows, cols), (20, 256));
        let img = base64::engine::general_purpose::STANDARD.decode(r["image"].as_str().unwrap()).unwrap();
        let brightest = |row: usize| (0..cols).max_by_key(|&c| img[row * cols + c]).unwrap();
        // Early rows peak right of centre (+100 kHz), late rows left of it.
        assert!(brightest(2) > cols / 2 && brightest(17) < cols / 2, "{} {}", brightest(2), brightest(17));
        let f = |c: usize| r["f0"].as_f64().unwrap() + c as f64 * r["df"].as_f64().unwrap();
        assert!((f(brightest(2)) - 100_000.0).abs() < 5000.0, "{}", f(brightest(2)));
    }

    #[test]
    fn an_eye_needs_a_symbol_rate_and_folds_two_symbols() {
        let (rate, sr) = (8000.0, 1000.0);
        let n = 800;
        let t: Vec<f64> = (0..n).map(|k| k as f64 / rate).collect();
        // ±1 NRZ, pseudo-random bits (an alternating pattern would fold each level into one half).
        let bits: Vec<bool> = (0..n / 8).map(|m| (m * 7919 + 13) % 11 < 5).collect();
        let v: Vec<f64> = (0..n).map(|k| if bits[k / 8] { 1.0 } else { -1.0 }).collect();
        let inp = || Input { signal: Signal { i: "x".into(), ..Signal::default() }, samples: Some(Samples::real(t.clone(), v.clone())), series_rate: Some(rate), unit: String::new(), missing: vec![] };
        let mut ask = Ask { kind: PlotKind::Eye, opts: IqOpts::default(), from: f64::NEG_INFINITY, to: f64::INFINITY, width: 64, height: 32 };
        assert!(analyze(&ask, vec![inp()])["results"][0]["note"].as_str().unwrap().contains("symbol rate"));
        ask.opts.symbol_rate = Some(sr);
        let r = &analyze(&ask, vec![inp()])["results"][0];
        assert_eq!(r["sps"], 8.0);
        assert!(r.get("eyeQ").is_none());
        let g = base64::engine::general_purpose::STANDARD.decode(r["eyeI"].as_str().unwrap()).unwrap();
        assert_eq!(g.len(), 64 * 32);
        // The middle of each eye is open: nothing crosses the zero line at a quarter of the width.
        let mid_row = 16;
        assert_eq!(g[mid_row * 64 + 16], 0, "open at the first symbol's centre");
        assert_eq!(g[mid_row * 64 + 48], 0, "and at the second's");
        // The rails (±1 on an axis of ±1.2) are drawn across the open eyes.
        assert_eq!(r["range"], 1.2);
        assert!((0..64).filter(|&c| g[2 * 64 + c] > 0).count() > 32);
        // And the crossings are where the eyes close: the zero line is crossed at the edges and the middle.
        assert!(g[mid_row * 64 + 32] > 0 || g[mid_row * 64 + 31] > 0);
    }

    #[test]
    fn lines_in_a_grid_are_continuous() {
        let mut g = vec![0u32; 10 * 10];
        draw_line(&mut g, 10, 10, 0.5, 0.5, 9.5, 9.5);
        for k in 0..10 {
            assert!(g[k * 10 + k] > 0, "diagonal cell {k}");
        }
        // Steep: every row of the column it is in.
        let mut g = vec![0u32; 10 * 10];
        draw_line(&mut g, 10, 10, 3.2, 0.0, 3.4, 9.9);
        assert_eq!((0..10).filter(|r| g[r * 10 + 3] > 0).count(), 10);
        // Off the grid: nothing, and no panic.
        draw_line(&mut g, 10, 10, -5.0, 2.0, -1.0, 3.0);
        draw_line(&mut g, 10, 10, 11.0, 2.0, 15.0, 3.0);
        // A flat trace of many short segments is as bright everywhere: the columns where they meet
        // are not counted twice.
        let mut g = vec![0u32; 20 * 4];
        let mut pen = Pen::new(&mut g, 20, 4);
        for k in 0..19 {
            pen.line(k as f64 + 0.3, 1.5, k as f64 + 1.3, 1.5);
        }
        pen.lift();
        assert!((0..19).all(|c| g[20 + c] == 1), "{:?}", &g[20..40]);
    }

    #[test]
    fn shades_are_logarithmic_and_keep_a_single_hit_visible() {
        let s = shade(&[0, 1, 10, 1_000_000]);
        assert_eq!(s[0], 0);
        assert!(s[1] >= 1 && s[1] < s[2] && s[2] < s[3]);
        assert_eq!(s[3], 255);
        assert!(nice_up(0.83) == 1.0 && nice_up(1.01) == 1.2 && nice_up(0.0) == 1.0 && nice_up(37.0) == 40.0);
    }
}
