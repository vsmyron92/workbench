# Data viewer: live measurements next to the agent

The **Data** tool window and its plots show measurements while an agent captures them:
the output of a logic analyzer, a differential probe or oscilloscope, a power profiler,
an SDR's I/Q samples, or anything else that is a value, a level or a note over time. The agent puts samples in
and makes the plots; they open beside its session and fill live, so you can watch a
capture, steer it ("zoom into that wake-up", "plot the SPI lines too") and keep asking
questions of the same data.

Nothing here talks to hardware by itself. The agent runs your capture tool (sigrok-cli,
a vendor CLI, a Python script with PyVISA or a DAQ library) and gives Workbench the
numbers. Workbench stores them, draws them and answers questions about them.

## What a plot shows

A **series** is one named signal:

| Kind | What it holds | Drawn as |
| --- | --- | --- |
| `analog` | numbers over time: a current, a rail voltage, a probe waveform | a line (or steps, or dots) |
| `digital` | levels over time; only transitions are kept, so a fast capture of a quiet line costs nothing; values above 1 are a bus | a step line, or boxes with the value in hex |
| `events` | text at a time: a decoded byte, a trigger, "radio on" | ticks with their text |

A **plot** is a few **lanes** stacked under one shared time axis, like a scope or a logic
analyzer's rows. Each lane has its own vertical axis and holds the traces that share it:
power in µA wants its own (logarithmic) lane, a rail voltage another, each digital line a
thin one, decoded events a row of labels. Analog traces take the chart colours (eight);
digital lanes and events are named at their left edge and drawn in the text colour, so a
16-channel capture is no problem.

Values are written with SI prefixes for their unit (`0.0052 A` is "5.2 mA", `5200 uA` too),
and times in the unit that suits the scale (2 ms, 0.5 µs) or as a clock when the times are
Unix seconds.

## In the plot

| Do | To |
| --- | --- |
| **Wheel** | zoom in time around the pointer |
| **Drag** | pan; the plot stops following |
| **Shift + drag** | measure a range: min, max, mean, RMS, peak-to-peak and the area under each analog trace (charge for amps, energy for watts); frequency, duty and edges for digital lines |
| **Double-click**, **End**, or **Following** | follow the newest samples again |
| **F** | fit everything captured |
| **+ / −**, **← / →**, **Home** | zoom, pan, jump to the oldest sample |
| **Esc** | clear the measured range |
| lane's **⋯** | logarithmic scale, fixed range, rename, move, remove |
| legend | click a name to hide or show a trace; the value under the cursor is beside it |
| **+** in the bar | add a series; **Save as PNG** saves a picture of the plot; **Save as CSV** exports what is in view |
| the chain button | **linked** plots pan and zoom together (side by side in the dock), so a power plot and a logic plot stay aligned |

The bar under the plot is an overview of the whole capture; drag it to move through time.

## I/Q and RF plots

For an SDR, a radio's baseband or any pair of I and Q series sampled together, a plot can
analyse the samples instead of drawing them against time:

| Kind | Shows | Useful for |
| --- | --- | --- |
| **Constellation** | Q against I, shaded by how many samples fall in each place (or the newest samples as dots, or joined in time order: **vector**); with a reference modulation, its ideal points as crosses where the signal's own power and phase put them | modulation quality at a glance: clusters that are wide (noise), smeared (phase noise), turning (a frequency offset), squashed (I/Q imbalance) or off centre (DC); EVM and MER |
| **Spectrum** | power in dB against frequency, averaged over the window (Welch); the centre frequency is added to the axis; **max hold** keeps each bin's highest | bandwidth, spurs, the noise floor, SNR, where a carrier really is |
| **Waterfall** | the spectrum over time, the newest at the top, with a dB scale beside it | hopping, bursts, sweeps, interference that comes and goes |
| **Eye diagram** | the signal folded over two symbol periods, I and Q in their own panes | symbol timing, ISI, how open the eye is; needs the symbol rate |

A spectrum, waterfall or eye also takes one real series (a probe waveform, an ADC's samples).
Select the series in the Data window and press **I/Q** (they are paired by name: `rx I` with
`rx Q`, `ch1_re` with `ch1_im`; two names that say nothing are taken I first), or ask the agent.
The plot's bar switches the kind and holds what that kind needs: the style and reference
modulation of a constellation, the FFT size, window and max hold of a spectrum, the symbol
rate. **More** sets the centre frequency, the sample rate (by default the series' own, or what
their times say), the power range and the scale; numbers take prefixes: `915M`, `2.4e6`, `250k`.
Under the plot a strip measures the window:

| Plot | Measurements |
| --- | --- |
| Constellation, eye | power (dBFS for samples whose full scale is 1, dBV for volts), PAPR, DC offset (dBc), I/Q gain imbalance, quadrature error; with a reference modulation EVM, MER and the number of symbols (taken at the symbol instants when the symbol rate is set, else every sample is a symbol) |
| Spectrum | peak frequency and level, the floor per bin, SNR, channel power, 99 % occupied bandwidth, the resolution bandwidth |
| Waterfall | FFT size, bin width, the time a row covers, what the shades span |

The window is a time plot's: **Following** analyses the newest stretch (the span), and a
**linked** I/Q plot analyses the stretch a linked time plot is zoomed to, so zoom into the
burst on the time plot and its constellation is beside it. Hover for the value under the
pointer (I and Q with magnitude and angle; frequency and level; frequency, time and level;
time from the symbol centre). EVM is measured without carrier tracking: a frequency offset
turns the points into rings, and the EVM says so.

## Pictures

**Save as PNG** in every plot's bar (time plots too) saves what is on screen, drawn again at
twice the size without the cursor, under the plot's title, the window it shows and its legend;
an I/Q plot's measurements are written under it. **More** saves it on a light background (for
documents and print, whatever the theme) or copies it, where the browser lets a page copy
pictures (HTTPS or localhost; elsewhere it is saved instead).

## What the agent does

Agents see these tools (they are listed under **Activity** as they are used):

| Tool | Does |
| --- | --- |
| `data_append` | puts samples or events into a series, creating it; several series per call |
| `data_series` | lists series; defines unit, kind, group, offset; clears or deletes |
| `data_plot` | creates, changes, opens and deletes plots; `add` / `remove` series while the capture runs; `kind` constellation, spectrum, waterfall or eye with `i` and `q` (or `signals`) and the options above (`centerHz`, `sampleRate`, `symbolRate`, `modulation`, `fft`, `window`, `dbMin`/`dbMax`, `style`, `scale`) |
| `data_follow` | reads a CSV, JSON-lines or VCD file, or an SDR's I/Q recording, **while a capture tool is still writing it**, or imports a finished one |
| `data_query` | reads back statistics (min, max, mean, RMS, percentiles, area; edges, frequency, duty, pulse widths) and thinned samples of a window; for an I/Q plot, or `i` and `q`, also the measurements of the strip, with frequencies including the centre |

A typical session: the agent starts the capture tool writing to `captures/run7.csv`, calls
`data_follow` on that file and `data_plot create` with the series it expects (a plot may be
made before its series have a sample), and the plot opens beside the session and fills. It
changes the plot as the capture goes (`log: true` on the current lane, a marker series for
"wake" and "TX"), and when the capture ends asks `data_query` for the sleep current and the
width of the wake pulse.

For a radio: the agent starts `rtl_sdr` (or a GNU Radio flowgraph's file sink) writing to
`captures/rx.cu8`, follows it with the rate, makes a spectrum with the centre frequency and a
constellation with the modulation and symbol rate, and reads the EVM and the occupied
bandwidth back with `data_query` while you look at the same plots.

For a script the agent writes itself, there is a hook with the session's own token:

```bash
curl -s -X POST "$WORKBENCH_URL/api/hooks/data/$WORKBENCH_TERMINAL_ID/append" \
  -H "Authorization: Bearer $WORKBENCH_AGENT_TOKEN" -H 'Content-Type: application/json' \
  -d '{"series":"VDD","unit":"V","values":[3.30,3.29,3.31],"t0":0,"dt":0.001}'
```

Samples are `{series, t: [...], v: [...]}`, `{series, values: [...], t0, dt}` (or `rate`), or
one `{series, v}` stamped now. `null` in `v` is a failed reading. `{batch: [...]}` carries
several series in one request.

### Following a file

| Format | Notes |
| --- | --- |
| `csv` | comma, semicolon, tab or white space; a header line names the columns, and `Current [uA]` or `Time (ms)` give the unit; a column called time, t or timestamp is the time (seconds, or `timeUnit`; dates work); with no time column give `rate` or rows are stamped as they arrive; text cells become events |
| `jsonl` | one JSON object per line: `{"t": 0.5, "i": 1.5, "state": "RX"}` |
| `vcd` | logic analyzer and simulator waveforms (sigrok, PulseView, GHDL, simulators): signals become digital series, buses numbers, scopes name them |

### I/Q recordings

Binary files of interleaved I and Q samples, as SDR tools write them, are followed too: GNU
Radio's file sink (`.cfile`, `.cf32`, `.fc32`), `rtl_sdr` (`.cu8`), `hackrf_transfer` (`.cs8`),
`.cs16`, or a SigMF recording (`.sigmf-data` with its `.sigmf-meta` beside it, which gives the
sample type, the rate and the centre frequency). Elsewhere give `sampleFormat` (`cf32`,
`cf64`, `ci32`, `ci16`, `ci8`, `cu8`; `_be` for big-endian) and `rate` (samples per second): the
file has no times. The samples go into two series, `I` and `Q` after the `prefix`, emptied when
the file is first read (its time starts at 0) and scaled to ±1 for integer types. **Follow
file…** in the Data window asks for the rate (and the type when the name does not say it) and
opens a spectrum of the recording.

A file is read only when it is inside the project, not hidden, not key-like and not
marked sensitive (the same rule as every agent file read); symbolic links are resolved
first, and again at every look, so a file that becomes a link later is refused. A file
that shrinks or is replaced starts the capture over. A column that is numbers with an
occasional word (an instrument's `OVLD`) stays a series of numbers; the words go to a
series named `<column> (text)`. Rows whose time goes backwards are skipped and counted
in the Data window, never fatal.

## Limits

- **Samples are kept in memory, newest 1,000,000 per series by default** (up to 10 million;
  `maxPoints`), 30 million across all projects. A capture left running rolls. What survives
  a restart is the series' definitions (names, units, groups) and the plots, not the samples:
  keep the file the capture wrote if you want the data.
- Times must not go backwards within a series: a new capture starts from an empty series
  (`clear: true`, or **Clear** in the Data window). A request that is refused changes
  nothing, and a series keeps its kind: events into an analog series are refused, not
  converted.
- A plot is drawn from what the server returns for the window in view (a few thousand
  points, keeping each pixel column's lowest and highest), so a spike survives however much
  data there is, and a reload or a second browser sees the same plot.
- 256 series and 40 plots per project; 32 lanes and 64 traces per plot; 4 signals per I/Q plot
  (a waterfall takes one).
- An I/Q plot analyses at most 1,000,000 sample pairs of its window (a longer window is
  sampled in evenly spread runs, so it is still the whole window), FFTs of 64 to 16384 points,
  and at most 400 waterfall rows.
- Desktop only for now: the phone has no plot panel.
