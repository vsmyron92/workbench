//! Plots: the saved layouts the viewer draws. A plot is a few **lanes** stacked under one shared
//! time axis (an oscilloscope's or logic analyzer's rows); a lane holds the traces that share a
//! vertical axis. Power in µA wants its own (log) lane, a rail voltage another, a digital line a
//! thin one of its own, decoded events a row of labels.
//!
//! A plot only *names* series. It can be made before the series has a sample (an agent starts
//! the capture and the plot together), and it keeps working across a clear or a restart.
//!
//! A plot of another `kind` analyses I/Q signals over the window in view instead of drawing lanes:
//! a **constellation** (Q against I), a **spectrum** (power against frequency), a **waterfall**
//! (the spectrum over time) or an **eye** diagram (the signal folded over two symbol periods). Its
//! `signals` pair an in-phase series with a quadrature one, or name one real series (`q` empty),
//! and `iq` says how it is analysed (`super::iq` computes it).

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::series::{Kind, valid_name};
use crate::error::ApiError;

pub const MAX_PLOTS: usize = 40;
pub const MAX_LANES: usize = 32;
pub const MAX_TRACES_PER_LANE: usize = 8;
pub const MAX_TRACES: usize = 64;
pub const MAX_MARKERS: usize = 8;
/// Colours of the chart palette (`--plot-1` … `--plot-8`): analog traces take one each.
pub const COLORS: u8 = 8;
const MAX_ID: usize = 40;
const MAX_TITLE: usize = 60;
const MAX_LANE_TITLE: usize = 60;
/// The longest span a following plot shows, seconds (a day).
pub const MAX_SPAN: f64 = 86_400.0;
pub const MIN_SPAN: f64 = 1.0e-6;
/// Signals an I/Q plot overlays.
pub const MAX_SIGNALS: usize = 4;
/// FFT lengths an I/Q plot may ask for (powers of two).
pub const MIN_FFT: u32 = 64;
pub const MAX_FFT: u32 = 16_384;
/// Points a constellation draws as dots or a vector at most.
pub const MAX_POINTS: u32 = 20_000;
pub const WINDOWS: &[&str] = &["hann", "hamming", "blackman", "flattop", "rect"];
pub const MODULATIONS: &[&str] = &["bpsk", "qpsk", "8psk", "16qam", "64qam"];
pub const STYLES: &[&str] = &["density", "dots", "vector"];

/// What a plot draws.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum PlotKind {
    /// Lanes of traces under one time axis.
    #[default]
    Time,
    /// Q against I: where the samples (symbols) of a modulated signal fall.
    Constellation,
    /// Power against frequency (an averaged FFT of the window).
    Spectrum,
    /// The spectrum over time: frequency across, time down, power as shade.
    Waterfall,
    /// The signal folded over two symbol periods, drawn on top of itself.
    Eye,
}

impl PlotKind {
    pub fn parse(s: &str) -> Option<PlotKind> {
        match s.trim().to_ascii_lowercase().as_str() {
            "" | "time" | "lanes" | "timeline" => Some(PlotKind::Time),
            "constellation" | "iq" | "i/q" | "scatter" | "xy" => Some(PlotKind::Constellation),
            "spectrum" | "fft" | "psd" => Some(PlotKind::Spectrum),
            "waterfall" | "spectrogram" => Some(PlotKind::Waterfall),
            "eye" | "eye diagram" => Some(PlotKind::Eye),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            PlotKind::Time => "time",
            PlotKind::Constellation => "constellation",
            PlotKind::Spectrum => "spectrum",
            PlotKind::Waterfall => "waterfall",
            PlotKind::Eye => "eye",
        }
    }
}

/// One signal of an I/Q plot: an in-phase and a quadrature series sampled together, or one real
/// series (`q` empty: a probe waveform's spectrum, a baseband eye).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Signal {
    pub i: String,
    pub q: String,
    /// The chart colour, 1–8 (`--plot-N`).
    pub color: u8,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

impl Signal {
    /// `I / Q`, or the real series' name.
    pub fn label(&self) -> String {
        if self.q.is_empty() { self.i.clone() } else { format!("{} / {}", self.i, self.q) }
    }
}

/// How an I/Q plot analyses the samples of its window. Empty and `None` fields take defaults.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct IqOpts {
    /// FFT length (spectrum, waterfall): a power of two from 64 to 16384; 0: 1024.
    pub fft: u32,
    /// Window function: hann (default), hamming, blackman (4-term Blackman-Harris), flattop, rect.
    pub window: String,
    /// The RF centre frequency, Hz: added to every frequency shown (baseband is around 0).
    pub center: f64,
    /// Samples per second; empty: the series' `rate`, else what its times say.
    pub rate: Option<f64>,
    /// Symbols per second: the eye diagram's period, and where symbols are taken for EVM.
    pub symbol_rate: Option<f64>,
    /// The ideal constellation drawn and measured against: bpsk, qpsk, 8psk, 16qam, 64qam; empty: none.
    pub modulation: String,
    /// Fixed ends of the power axis (spectrum) or shade (waterfall), dB; empty: fitted.
    pub db_min: Option<f64>,
    pub db_max: Option<f64>,
    /// Half the width of the I and Q axes (constellation) or of the value axis (eye); empty: fitted.
    pub scale: Option<f64>,
    /// Constellation: `density` (every sample of the window, shaded by how many fall there; the
    /// default), `dots` (the newest `points`), `vector` (the newest `points`, joined in time order).
    pub style: String,
    /// Samples the dots and vector styles show (default 2000).
    pub points: u32,
}

impl IqOpts {
    pub fn validated(mut self) -> Result<IqOpts, ApiError> {
        let bad = |m: String| Err(ApiError::bad_request(m));
        if self.fft != 0 && !(self.fft.is_power_of_two() && (MIN_FFT..=MAX_FFT).contains(&self.fft)) {
            return bad(format!("fft: a power of two from {MIN_FFT} to {MAX_FFT}"));
        }
        self.window = self.window.trim().to_ascii_lowercase();
        if self.window == "hanning" {
            self.window = "hann".into();
        }
        if matches!(self.window.as_str(), "rectangular" | "none" | "boxcar") {
            self.window = "rect".into();
        }
        if matches!(self.window.as_str(), "blackman-harris" | "blackmanharris") {
            self.window = "blackman".into();
        }
        if !self.window.is_empty() && !WINDOWS.contains(&self.window.as_str()) {
            return bad(format!("window: one of {}", WINDOWS.join(", ")));
        }
        if !self.center.is_finite() || self.center.abs() > 1.0e13 {
            return bad("center: a frequency in Hz".into());
        }
        for (v, what) in [(self.rate, "rate"), (self.symbol_rate, "symbolRate")] {
            if v.is_some_and(|r| !(r.is_finite() && r > 0.0 && r <= 1.0e13)) {
                return bad(format!("{what}: per second, above zero"));
            }
        }
        self.modulation = self.modulation.trim().to_ascii_lowercase().replace(['-', ' ', '_'], "");
        if matches!(self.modulation.as_str(), "none" | "off") {
            self.modulation.clear();
        }
        if !self.modulation.is_empty() && !MODULATIONS.contains(&self.modulation.as_str()) {
            return bad(format!("modulation: one of {}, or empty", MODULATIONS.join(", ")));
        }
        for (v, what) in [(self.db_min, "dbMin"), (self.db_max, "dbMax")] {
            if v.is_some_and(|x| !(x.is_finite() && x.abs() <= 400.0)) {
                return bad(format!("{what}: decibels, -400 to 400"));
            }
        }
        if let (Some(lo), Some(hi)) = (self.db_min, self.db_max) {
            if lo >= hi {
                return bad("dbMin must be below dbMax".into());
            }
        }
        if self.scale.is_some_and(|s| !(s.is_finite() && s > 0.0 && s <= 1.0e15)) {
            return bad("scale: half the axis width, above zero".into());
        }
        self.style = self.style.trim().to_ascii_lowercase();
        if !self.style.is_empty() && !STYLES.contains(&self.style.as_str()) {
            return bad(format!("style: one of {}", STYLES.join(", ")));
        }
        if self.points > MAX_POINTS {
            return bad(format!("points: at most {MAX_POINTS}"));
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Trace {
    pub series: String,
    /// The chart colour, 1–8 (`--plot-N`); 0: none (digital lanes and events are drawn in the text colour).
    pub color: u8,
    /// Left off the chart (it stays in the legend).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// `line` (the default), `step` (hold the value until the next sample: counters, states) or
    /// `dots` (samples only). Empty: the kind decides.
    pub style: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Lane {
    /// Heading at the lane's left edge; empty: the series' names.
    pub title: String,
    pub traces: Vec<Trace>,
    /// Fixed ends of the vertical axis; empty: fitted to what is in view.
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// A logarithmic axis (current spans decades between sleep and transmit).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub log: bool,
    /// Height relative to the other lanes; 0: by kind (analog 3, digital 1, events 1).
    pub weight: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PlotConfig {
    pub id: String,
    pub title: String,
    pub lanes: Vec<Lane>,
    /// Seconds in view while following; 0: everything captured.
    pub span: f64,
    /// Keep the newest samples in view.
    pub follow: bool,
    /// Pan and zoom together with the project's other linked plots.
    pub linked: bool,
    /// Events series drawn as vertical lines through every lane.
    pub markers: Vec<String>,
    /// What the plot draws: lanes (`time`) or an analysis of I/Q signals.
    pub kind: PlotKind,
    /// The signals of an I/Q plot (a time plot has lanes instead).
    pub signals: Vec<Signal>,
    /// How an I/Q plot analyses its window.
    pub iq: IqOpts,
}

impl Default for PlotConfig {
    fn default() -> Self {
        PlotConfig { id: String::new(), title: String::new(), lanes: vec![], span: 10.0, follow: true, linked: true, markers: vec![], kind: PlotKind::Time, signals: vec![], iq: IqOpts::default() }
    }
}

/// A stored list read leniently: a plot that no longer fits (a hand edit, a limit that moved)
/// is left out, not the whole file.
pub fn lenient(list: Vec<Value>) -> Vec<PlotConfig> {
    list.into_iter().filter_map(|v| serde_json::from_value::<PlotConfig>(v).ok()?.validated().ok()).collect()
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.chars().count() <= MAX_ID && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A plot id made from a title: lower-case words joined by `-`.
pub fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    let out: String = out.chars().take(MAX_ID).collect();
    if out.is_empty() { "plot".into() } else { out }
}

impl PlotConfig {
    /// The plot as it is stored, or what is wrong with it.
    pub fn validated(mut self) -> Result<PlotConfig, ApiError> {
        let bad = |m: String| Err(ApiError::bad_request(m));
        if !valid_id(&self.id) {
            return bad(format!("a plot id of 1 to {MAX_ID} letters, digits, - or _"));
        }
        self.title = self.title.trim().to_string();
        if self.title.is_empty() {
            self.title = self.id.clone();
        }
        if self.title.chars().count() > MAX_TITLE || self.title.chars().any(char::is_control) {
            return bad(format!("a plot title of at most {MAX_TITLE} characters on one line"));
        }
        if self.lanes.len() > MAX_LANES {
            return bad(format!("at most {MAX_LANES} lanes in a plot"));
        }
        if !(self.span == 0.0 || (MIN_SPAN..=MAX_SPAN).contains(&self.span)) {
            return bad(format!("a span of 0 (everything) or {MIN_SPAN} to {MAX_SPAN} seconds"));
        }
        let mut seen = HashSet::new();
        let mut total = 0;
        for lane in &mut self.lanes {
            lane.title = lane.title.trim().to_string();
            if lane.title.chars().count() > MAX_LANE_TITLE || lane.title.chars().any(char::is_control) {
                return bad(format!("a lane title of at most {MAX_LANE_TITLE} characters on one line"));
            }
            if lane.traces.is_empty() {
                return bad("a lane needs at least one series".into());
            }
            if lane.traces.len() > MAX_TRACES_PER_LANE {
                return bad(format!("at most {MAX_TRACES_PER_LANE} series in a lane"));
            }
            for (v, what) in [(lane.min, "min"), (lane.max, "max")] {
                if v.is_some_and(|x| !x.is_finite()) {
                    return bad(format!("a lane {what} that is a number"));
                }
            }
            if let (Some(lo), Some(hi)) = (lane.min, lane.max) {
                if lo >= hi {
                    return bad("a lane's min must be below its max".into());
                }
            }
            if lane.log && lane.min.is_some_and(|m| m <= 0.0) {
                return bad("a logarithmic lane's min must be above zero".into());
            }
            if !(lane.weight == 0.0 || (0.2..=20.0).contains(&lane.weight)) {
                return bad("a lane weight of 0 (by kind) or 0.2 to 20".into());
            }
            for t in &mut lane.traces {
                t.series = valid_name(&t.series)?;
                if !seen.insert(t.series.clone()) {
                    return bad(format!("{} is in the plot twice", t.series));
                }
                if t.color > COLORS {
                    return bad(format!("{}: a colour from 1 to {COLORS}", t.series));
                }
                if !matches!(t.style.as_str(), "" | "line" | "step" | "dots") {
                    return bad(format!("{}: a style of line, step or dots", t.series));
                }
                total += 1;
            }
        }
        if total > MAX_TRACES {
            return bad(format!("at most {MAX_TRACES} series in a plot"));
        }
        self.iq = self.iq.validated()?;
        if self.kind == PlotKind::Time {
            if !self.signals.is_empty() {
                return bad("a time plot has lanes, not signals: give it kind constellation, spectrum, waterfall or eye".into());
            }
        } else {
            let k = self.kind.word();
            if !self.lanes.is_empty() || !self.markers.is_empty() {
                return bad(format!("a {k} plot has signals (i and q), not lanes or markers"));
            }
            if self.signals.is_empty() {
                return bad(format!("a {k} plot needs a signal: i (and q) series"));
            }
            if self.signals.len() > MAX_SIGNALS {
                return bad(format!("at most {MAX_SIGNALS} signals in a plot"));
            }
            if self.kind == PlotKind::Waterfall && self.signals.len() > 1 {
                return bad("a waterfall shows one signal".into());
            }
            let mut pairs = HashSet::new();
            for sg in &mut self.signals {
                sg.i = valid_name(&sg.i)?;
                sg.q = if sg.q.trim().is_empty() { String::new() } else { valid_name(&sg.q)? };
                if sg.q == sg.i {
                    return bad(format!("{}: i and q are two different series", sg.i));
                }
                if self.kind == PlotKind::Constellation && sg.q.is_empty() {
                    return bad(format!("{}: a constellation needs a quadrature series (q) beside i", sg.i));
                }
                if !pairs.insert((sg.i.clone(), sg.q.clone())) {
                    return bad(format!("{} is in the plot twice", sg.label()));
                }
                if sg.color > COLORS {
                    return bad(format!("{}: a colour from 1 to {COLORS}", sg.label()));
                }
            }
        }
        let mut marks = HashSet::new();
        for m in &mut self.markers {
            *m = valid_name(m)?;
            if !marks.insert(m.clone()) {
                return bad(format!("marker series {m} is listed twice"));
            }
        }
        if self.markers.len() > MAX_MARKERS {
            return bad(format!("at most {MAX_MARKERS} marker series"));
        }
        Ok(self)
    }

    /// Series the plot draws, lanes first, then markers; an I/Q plot's in-phase and quadrature series.
    pub fn series_names(&self) -> Vec<&str> {
        let iq = self.signals.iter().flat_map(|s| [s.i.as_str(), s.q.as_str()]).filter(|n| !n.is_empty());
        self.lanes.iter().flat_map(|l| l.traces.iter().map(|t| t.series.as_str())).chain(self.markers.iter().map(String::as_str)).chain(iq).collect()
    }

    /// Give every trace without a colour the next free one among the plot's coloured traces.
    /// Digital and events traces stay uncoloured (the viewer draws them in the text colour);
    /// a series the project does not have yet counts as analog.
    pub fn assign_colors(&mut self, kind_of: &dyn Fn(&str) -> Option<Kind>) {
        let mut used: HashSet<u8> = self.lanes.iter().flat_map(|l| &l.traces).map(|t| t.color).chain(self.signals.iter().map(|s| s.color)).filter(|c| *c != 0).collect();
        let mut next = 0usize;
        for t in self.lanes.iter_mut().flat_map(|l| l.traces.iter_mut()) {
            if t.color != 0 {
                continue;
            }
            if matches!(kind_of(&t.series), Some(Kind::Digital | Kind::Events)) {
                continue;
            }
            let free = (1..=COLORS).find(|c| !used.contains(c));
            t.color = free.unwrap_or_else(|| {
                // More than eight analog traces: the colours repeat (the legend names each trace).
                next += 1;
                ((next - 1) % COLORS as usize) as u8 + 1
            });
            used.insert(t.color);
        }
        for sg in self.signals.iter_mut().filter(|s| s.color == 0) {
            sg.color = (1..=COLORS).find(|c| !used.contains(c)).unwrap_or(1);
            used.insert(sg.color);
        }
    }

    /// What a list of plots shows an agent or a script.
    pub fn summary(&self) -> Value {
        if self.kind != PlotKind::Time {
            return json!({
                "id": self.id,
                "title": self.title,
                "kind": self.kind,
                "signals": self.signals.iter().map(|s| json!({ "i": s.i, "q": s.q })).collect::<Vec<_>>(),
                "iq": self.iq,
                "span": self.span,
                "follow": self.follow,
                "linked": self.linked,
            });
        }
        json!({
            "id": self.id,
            "title": self.title,
            "lanes": self.lanes.iter().map(|l| json!({
                "title": l.title,
                "series": l.traces.iter().map(|t| t.series.clone()).collect::<Vec<_>>(),
                "min": l.min, "max": l.max, "log": l.log,
            })).collect::<Vec<_>>(),
            "markers": self.markers,
            "span": self.span,
            "follow": self.follow,
            "linked": self.linked,
        })
    }
}

/// Lanes for series listed without any: analog series of one unit share a lane (a unit-less one
/// is alone: nothing says it is comparable), each digital series and each events series gets
/// its own. Analog lanes come first, then digital, then events; within a kind the order given.
/// `info_of` is what the project knows of a name (kind and unit); an unknown series is analog.
pub fn auto_lanes(names: &[String], info_of: &dyn Fn(&str) -> Option<(Kind, String)>) -> Vec<Lane> {
    let mut analog: Vec<(String, Lane)> = vec![];
    let mut digital = vec![];
    let mut events = vec![];
    let lane_of = |n: &str| Lane { traces: vec![Trace { series: n.to_string(), ..Trace::default() }], ..Lane::default() };
    for n in names {
        match info_of(n) {
            Some((Kind::Digital, _)) => digital.push(lane_of(n)),
            Some((Kind::Events, _)) => events.push(lane_of(n)),
            Some((Kind::Analog, unit)) if !unit.is_empty() => {
                match analog.iter_mut().find(|(u, l)| *u == unit && l.traces.len() < MAX_TRACES_PER_LANE) {
                    Some((_, lane)) => lane.traces.push(Trace { series: n.clone(), ..Trace::default() }),
                    None => analog.push((unit, lane_of(n))),
                }
            }
            _ => analog.push((String::new(), lane_of(n))),
        }
    }
    analog.into_iter().map(|(_, l)| l).chain(digital).chain(events).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(s: &str) -> Trace {
        Trace { series: s.into(), ..Trace::default() }
    }

    fn plot(lanes: Vec<Lane>) -> PlotConfig {
        PlotConfig { id: "p".into(), title: "P".into(), lanes, ..PlotConfig::default() }
    }

    fn lane(series: &[&str]) -> Lane {
        Lane { traces: series.iter().map(|s| trace(s)).collect(), ..Lane::default() }
    }

    #[test]
    fn a_valid_plot_passes_and_a_title_defaults_to_the_id() {
        let mut p = plot(vec![lane(&["a", "b"]), lane(&["c"])]);
        p.title = "  ".into();
        let p = p.validated().unwrap();
        assert_eq!(p.title, "p");
        assert_eq!(p.series_names(), vec!["a", "b", "c"]);
    }

    #[test]
    fn what_is_wrong_is_said() {
        let e = |p: PlotConfig| p.validated().unwrap_err().message;
        assert!(e(PlotConfig { id: "bad id".into(), ..plot(vec![]) }).contains("plot id"));
        assert!(e(plot(vec![lane(&["a"]), lane(&["a"])])).contains("twice"));
        assert!(e(plot(vec![Lane::default()])).contains("at least one"));
        assert!(e(plot(vec![Lane { min: Some(5.0), max: Some(1.0), ..lane(&["a"]) }])).contains("min"));
        assert!(e(plot(vec![Lane { log: true, min: Some(0.0), ..lane(&["a"]) }])).contains("logarithmic"));
        assert!(e(PlotConfig { span: -1.0, ..plot(vec![]) }).contains("span"));
        assert!(e(plot(vec![Lane { traces: vec![Trace { color: 9, ..trace("a") }], ..Lane::default() }])).contains("colour"));
        assert!(e(plot(vec![Lane { traces: vec![Trace { style: "wavy".into(), ..trace("a") }], ..Lane::default() }])).contains("style"));
        assert!(e(plot((0..33).map(|i| lane(&[&format!("s{i}")])).collect())).contains("lanes"));
        let nine: Vec<&str> = ["a", "b", "c", "d", "e", "f", "g", "h", "i"].to_vec();
        assert!(e(plot(vec![lane(&nine)])).contains("in a lane"));
        assert!(e(PlotConfig { markers: vec!["m".into(), "m".into()], ..plot(vec![]) }).contains("twice"));
    }

    #[test]
    fn ids_come_from_titles() {
        assert_eq!(slug("Power profile (run 3)"), "power-profile-run-3");
        assert_eq!(slug("  ※※  "), "plot");
        assert!(valid_id(&slug(&"x".repeat(200))));
    }

    #[test]
    fn analog_traces_take_the_free_colours_and_digital_ones_none() {
        let mut p = plot(vec![lane(&["a", "clk", "b"]), Lane { traces: vec![Trace { color: 2, ..trace("c") }], ..Lane::default() }]);
        p.assign_colors(&|n| if n == "clk" { Some(Kind::Digital) } else { None });
        let colors: Vec<u8> = p.lanes.iter().flat_map(|l| l.traces.iter().map(|t| t.color)).collect();
        // "c" holds 2; "a" and "b" take the first free ones; the digital line none.
        assert_eq!(colors, vec![1, 0, 3, 2]);
        // Assigned once: a second pass changes nothing.
        let before = p.clone();
        p.assign_colors(&|_| None);
        assert_eq!(p.lanes[0].traces[0], before.lanes[0].traces[0]);
    }

    #[test]
    fn more_than_eight_analog_traces_repeat_the_colours() {
        let names: Vec<String> = (0..10).map(|i| format!("s{i}")).collect();
        let mut p = plot(vec![Lane { traces: names[..8].iter().map(|n| trace(n)).collect(), ..Lane::default() }, Lane { traces: names[8..].iter().map(|n| trace(n)).collect(), ..Lane::default() }]);
        p.assign_colors(&|_| Some(Kind::Analog));
        let c: Vec<u8> = p.lanes.iter().flat_map(|l| l.traces.iter().map(|t| t.color)).collect();
        assert_eq!(&c[..8], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&c[8..], &[1, 2]);
    }

    #[test]
    fn automatic_lanes_group_by_unit_and_kind() {
        let info = |n: &str| match n {
            "i1" | "i2" => Some((Kind::Analog, "A".to_string())),
            "v" => Some((Kind::Analog, "V".to_string())),
            "raw" => Some((Kind::Analog, String::new())),
            "clk" | "mosi" => Some((Kind::Digital, String::new())),
            "marks" => Some((Kind::Events, String::new())),
            _ => None,
        };
        let names: Vec<String> = ["clk", "i1", "marks", "v", "i2", "mosi", "raw", "ghost"].iter().map(|s| s.to_string()).collect();
        let lanes = auto_lanes(&names, &info);
        let shape: Vec<Vec<&str>> = lanes.iter().map(|l| l.traces.iter().map(|t| t.series.as_str()).collect()).collect();
        assert_eq!(shape, vec![vec!["i1", "i2"], vec!["v"], vec!["raw"], vec!["ghost"], vec!["clk"], vec!["mosi"], vec!["marks"]]);
        assert!(plot(lanes).validated().is_ok());
    }

    fn iq_plot(kind: PlotKind, signals: Vec<Signal>) -> PlotConfig {
        PlotConfig { id: "rf".into(), title: "RF".into(), kind, signals, ..PlotConfig::default() }
    }

    fn sig(i: &str, q: &str) -> Signal {
        Signal { i: i.into(), q: q.into(), ..Signal::default() }
    }

    #[test]
    fn iq_plots_hold_signals_and_their_options_are_checked() {
        let p = iq_plot(PlotKind::Constellation, vec![sig("I", "Q")]).validated().unwrap();
        assert_eq!(p.series_names(), vec!["I", "Q"]);
        let e = |p: PlotConfig| p.validated().unwrap_err().message;
        assert!(e(iq_plot(PlotKind::Constellation, vec![sig("I", "")])).contains("quadrature"));
        assert!(e(iq_plot(PlotKind::Spectrum, vec![])).contains("needs a signal"));
        assert!(e(iq_plot(PlotKind::Waterfall, vec![sig("a", "b"), sig("c", "")])).contains("one signal"));
        assert!(e(iq_plot(PlotKind::Spectrum, vec![sig("a", "a")])).contains("different"));
        assert!(e(iq_plot(PlotKind::Spectrum, vec![sig("a", "b"), sig("a", "b")])).contains("twice"));
        assert!(e(PlotConfig { lanes: vec![lane(&["x"])], ..iq_plot(PlotKind::Eye, vec![sig("a", "")]) }).contains("not lanes"));
        assert!(e(PlotConfig { signals: vec![sig("a", "b")], ..plot(vec![]) }).contains("time plot"));
        let with = |iq: IqOpts| PlotConfig { iq, ..iq_plot(PlotKind::Spectrum, vec![sig("a", "")]) };
        assert!(e(with(IqOpts { fft: 1000, ..IqOpts::default() })).contains("power of two"));
        assert!(e(with(IqOpts { fft: 32, ..IqOpts::default() })).contains("power of two"));
        assert!(e(with(IqOpts { window: "kaiser".into(), ..IqOpts::default() })).contains("window"));
        assert!(e(with(IqOpts { modulation: "256qam".into(), ..IqOpts::default() })).contains("modulation"));
        assert!(e(with(IqOpts { db_min: Some(0.0), db_max: Some(-10.0), ..IqOpts::default() })).contains("below"));
        assert!(e(with(IqOpts { rate: Some(0.0), ..IqOpts::default() })).contains("rate"));
        assert!(e(with(IqOpts { style: "bars".into(), ..IqOpts::default() })).contains("style"));
        // The words people use are understood.
        let p = with(IqOpts { window: "Hanning".into(), modulation: "16-QAM".into(), ..IqOpts::default() }).validated().unwrap();
        assert_eq!((p.iq.window.as_str(), p.iq.modulation.as_str()), ("hann", "16qam"));
        assert_eq!(PlotKind::parse("Spectrogram"), Some(PlotKind::Waterfall));
        assert_eq!(PlotKind::parse("fft"), Some(PlotKind::Spectrum));
        assert_eq!(PlotKind::parse("radar"), None);
    }

    #[test]
    fn signals_take_free_colours_after_the_traces() {
        let mut p = iq_plot(PlotKind::Spectrum, vec![Signal { color: 1, ..sig("a", "b") }, sig("c", "d"), sig("e", "")]);
        p.assign_colors(&|_| None);
        assert_eq!(p.signals.iter().map(|s| s.color).collect::<Vec<_>>(), vec![1, 2, 3]);
    }

    #[test]
    fn a_stored_plot_from_before_iq_plots_is_a_time_plot() {
        let old = json!({ "id": "a", "title": "A", "lanes": [{ "traces": [{ "series": "x" }] }], "span": 5, "follow": true, "linked": false, "markers": [] });
        let p = &lenient(vec![old])[0];
        assert_eq!((p.kind, p.signals.len(), p.iq.clone()), (PlotKind::Time, 0, IqOpts::default()));
        // And what is stored now reads back the same.
        let rf = iq_plot(PlotKind::Eye, vec![sig("I", "Q")]);
        let back = lenient(vec![serde_json::to_value(&rf).unwrap()]);
        assert_eq!(back[0], rf);
    }

    #[test]
    fn stored_plots_that_no_longer_fit_are_left_out() {
        let good = json!({ "id": "a", "title": "A", "lanes": [{ "traces": [{ "series": "x" }] }] });
        let bad = json!({ "id": "no good", "lanes": [] });
        let junk = json!(5);
        let out = lenient(vec![good, bad, junk]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, "a");
        // Defaults fill what an older file lacks.
        assert!(out[0].follow && out[0].linked && out[0].span == 10.0);
    }
}
