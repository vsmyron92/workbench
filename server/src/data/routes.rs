//! REST under `/api/projects/{pid}/data/`, and the hook scripts post samples to.
//!
//! * `GET ` → `{series, plots, sources, limits}` (everything the viewer shows).
//! * `PUT series {name, kind?, unit?, label?, group?, offset?, maxPoints?, rate?}`: create or
//!   change a series; `POST series/clear {names?, group?}`, `POST series/delete {names}`.
//! * `POST append {series, …}` (see `AppendReq::from_json`): samples or events for one series;
//!   `{batch: [...]}` for several.
//! * `POST view {series: [names], from, to, buckets}` → what a plot of that width draws;
//!   `POST stats {series, from?, to?}`; `POST export {series, from?, to?}` → CSV.
//! * `POST iq {kind, signals: [{i, q?}], iq: {…}, from?, to?, width, height}` → what an I/Q plot
//!   (constellation, spectrum, waterfall, eye) of that size draws of the window (`super::iq`).
//! * `GET plots`, `POST plots {title?, series?|lanes?, …}` (a new plot; lanes made from the
//!   series when only they are given), `PUT plots/{id}`, `DELETE plots/{id}`.
//! * `GET|POST sources`, `POST sources/{id}/stop`, `DELETE sources/{id}`: followed files.
//! * `POST /api/hooks/data/{terminalId}/append`: the same append, for a script running in a
//!   hosted session (`Authorization: Bearer $WORKBENCH_AGENT_TOKEN`); the project is the
//!   session's.
//!
//! Agents (in-process callers) may do all of it: filling the viewer is what they are for.

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, header};
use axum::response::IntoResponse;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde_json::{Value, json};

use super::iq;
use super::plots::{self, IqOpts, Lane, PlotConfig, PlotKind, Signal, Trace};
use super::sources;
use super::store::{AppendReq, ClearTarget, DefineOpts, MAX_BATCH, clean_names};
use crate::app::AppState;
use crate::error::{ApiError, ApiResult};

/// A request that carries samples may be large (a signed-in device's).
const BODY_LIMIT: usize = 64 * 1024 * 1024;
/// A script's post: smaller, and read before it is believed (see `hook_append`).
const HOOK_LIMIT: usize = 16 * 1024 * 1024;

pub fn router() -> Router<AppState> {
    let b = "/api/projects/{pid}/data";
    Router::new()
        .route(b, get(snapshot))
        .route(&format!("{b}/series"), put(series_put))
        .route(&format!("{b}/series/clear"), post(series_clear))
        .route(&format!("{b}/series/delete"), post(series_delete))
        .route(&format!("{b}/append"), post(append).layer(DefaultBodyLimit::max(BODY_LIMIT)))
        .route(&format!("{b}/view"), post(view))
        .route(&format!("{b}/stats"), post(stats))
        .route(&format!("{b}/export"), post(export))
        .route(&format!("{b}/iq"), post(iq_view))
        .route(&format!("{b}/plots"), get(plots_list).post(plots_create))
        .route(&format!("{b}/plots/{{id}}"), put(plots_put).delete(plots_delete))
        .route(&format!("{b}/sources"), get(sources_list).post(sources_start))
        .route(&format!("{b}/sources/{{id}}/stop"), post(sources_stop))
        .route(&format!("{b}/sources/{{id}}"), delete(sources_remove))
        .route("/api/hooks/data/{tid}/append", post(hook_append).layer(DefaultBodyLimit::max(HOOK_LIMIT)))
}

fn project(state: &AppState, pid: &str) -> ApiResult<()> {
    state.projects.require(pid).map(|_| ())
}

/// The series a request names: once each, at most `MAX_NAMES`.
fn names_of(v: &Value, key: &str) -> ApiResult<Vec<String>> {
    let list: Vec<String> = match v.get(key) {
        Some(Value::Array(l)) => l.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => vec![],
    };
    clean_names(list)
}

fn num(v: &Value, key: &str) -> ApiResult<Option<f64>> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => x.as_f64().filter(|f| f.is_finite()).map(Some).ok_or_else(|| ApiError::bad_request(format!("{key} is a number of seconds"))),
    }
}

// ---------------------------------------------------------------- series

async fn snapshot(State(state): State<AppState>, Path(pid): Path<String>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    Ok(Json(state.data.snapshot(&state, &pid)))
}

async fn series_put(State(state): State<AppState>, Path(pid): Path<String>, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    let name = body.get("name").and_then(Value::as_str).ok_or_else(|| ApiError::bad_request("name: the series to create or change"))?;
    Ok(Json(state.data.define(&state, &pid, name, &DefineOpts::from_json(&body)?)?))
}

async fn series_clear(State(state): State<AppState>, Path(pid): Path<String>, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    let names = names_of(&body, "names")?;
    let group = body.get("group").and_then(Value::as_str).map(str::trim);
    let target = match (names.is_empty(), group, body.get("all").and_then(Value::as_bool) == Some(true)) {
        (false, _, _) => ClearTarget::Names(&names),
        (true, Some(g), _) if !g.is_empty() => ClearTarget::Group(g),
        (true, None, true) => ClearTarget::All,
        _ => return Err(ApiError::bad_request("names (a list), a group (not empty), or all: true: what to clear")),
    };
    let cleared = state.data.clear(&state, &pid, target);
    Ok(Json(json!({ "cleared": cleared })))
}

async fn series_delete(State(state): State<AppState>, Path(pid): Path<String>, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    let names = names_of(&body, "names")?;
    if names.is_empty() {
        return Err(ApiError::bad_request("names: the series to delete"));
    }
    Ok(Json(json!({ "deleted": state.data.delete(&state, &pid, &names) })))
}

/// `{batch: [...]}` or one request.
pub(super) fn append_all(state: &AppState, pid: &str, body: &Value) -> ApiResult<Value> {
    let items: Vec<&Value> = match body.get("batch").and_then(Value::as_array) {
        Some(l) => l.iter().collect(),
        None => vec![body],
    };
    if items.is_empty() {
        return Err(ApiError::bad_request("batch is empty"));
    }
    if items.len() > MAX_BATCH {
        return Err(ApiError::bad_request(format!("at most {MAX_BATCH} requests in a batch")));
    }
    // Every item is read before any is applied, so a malformed one changes nothing. Items are then
    // applied in order: one the series refuses (time going backwards) stops the batch there, and
    // the ones before it stay: the error says which.
    let reqs: Vec<AppendReq> = items
        .into_iter()
        .enumerate()
        .map(|(i, v)| AppendReq::from_json(v).map_err(|e| in_item(e, i, v.get("series").and_then(Value::as_str), 0)))
        .collect::<Result<_, _>>()?;
    let mut reports = vec![];
    for (i, r) in reqs.into_iter().enumerate() {
        let name = r.name.clone();
        match state.data.append(state, pid, r) {
            Ok(rep) => reports.push(rep),
            Err(e) => return Err(in_item(e, i, Some(&name), reports.len())),
        }
    }
    Ok(json!({ "appended": reports }))
}

/// An error of one item of a batch, naming it (and how many items before it were applied).
fn in_item(e: ApiError, index: usize, name: Option<&str>, applied: usize) -> ApiError {
    let name = name.unwrap_or("?");
    let tail = if applied > 0 { format!(" ({applied} earlier item(s) were applied)") } else { String::new() };
    ApiError::new(e.status, e.code, format!("item {} ({name}): {}{tail}", index + 1, e.message))
}

async fn append(State(state): State<AppState>, Path(pid): Path<String>, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    Ok(Json(append_all(&state, &pid, &body)?))
}

/// A script in a hosted session posts samples as it captures them. The route is outside the device
/// guard (agent tokens authenticate in their handlers), so the body is taken as bytes and parsed only
/// after the token has been checked: an unauthenticated post costs a buffer, not a document tree.
async fn hook_append(State(state): State<AppState>, Path(tid): Path<String>, headers: HeaderMap, body: Bytes) -> ApiResult<Json<Value>> {
    if state.auth.agent_from_headers(&headers).as_deref() != Some(tid.as_str()) && !state.auth.is_master_bearer(&headers) {
        return Err(ApiError::unauthorized("invalid agent token"));
    }
    let pid = state
        .terminals
        .info(&tid)
        .and_then(|i| i.project_id)
        .ok_or_else(|| ApiError::not_found("this terminal has no project"))?;
    project(&state, &pid)?;
    let body: Value = serde_json::from_slice(&body).map_err(|e| ApiError::bad_request(format!("the body is JSON: {e}")))?;
    Ok(Json(append_all(&state, &pid, &body)?))
}

async fn view(State(state): State<AppState>, Path(pid): Path<String>, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    let names = names_of(&body, "series")?;
    let (from, to) = (num(&body, "from")?.unwrap_or(f64::NEG_INFINITY), num(&body, "to")?.unwrap_or(f64::INFINITY));
    let buckets = body.get("buckets").and_then(Value::as_u64).unwrap_or(1000) as usize;
    Ok(Json(json!({ "views": state.data.views(&state, &pid, &names, from, to, buckets) })))
}

async fn stats(State(state): State<AppState>, Path(pid): Path<String>, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    let names = names_of(&body, "series")?;
    Ok(Json(json!({ "stats": state.data.stats(&state, &pid, &names, num(&body, "from")?, num(&body, "to")?) })))
}

async fn export(State(state): State<AppState>, Path(pid): Path<String>, Json(body): Json<Value>) -> ApiResult<impl IntoResponse> {
    project(&state, &pid)?;
    let names = names_of(&body, "series")?;
    if names.is_empty() {
        return Err(ApiError::bad_request("series: the series to export"));
    }
    let csv = state.data.export_csv(&state, &pid, &names, num(&body, "from")?, num(&body, "to")?)?;
    Ok(([(header::CONTENT_TYPE, "text/csv; charset=utf-8"), (header::CONTENT_DISPOSITION, "attachment; filename=\"workbench-data.csv\"")], csv))
}

/// What an I/Q analysis is asked: the plot's kind, signals and options (checked as a plot's are),
/// the window and the size it is drawn at.
pub(super) fn iq_ask(body: &Value) -> ApiResult<(iq::Ask, Vec<Signal>)> {
    let kind = match body.get("kind").and_then(Value::as_str) {
        Some(k) => PlotKind::parse(k).ok_or_else(|| ApiError::bad_request(format!("kind: constellation, spectrum, waterfall or eye, not {k:?}")))?,
        None => return Err(ApiError::bad_request("kind: constellation, spectrum, waterfall or eye")),
    };
    if kind == PlotKind::Time {
        return Err(ApiError::bad_request("a time plot is drawn from `view`, not `iq`"));
    }
    let signals: Vec<Signal> = serde_json::from_value(body.get("signals").cloned().unwrap_or(Value::Null)).map_err(|_| ApiError::bad_request("signals: [{i, q?}]"))?;
    let opts: IqOpts = match body.get("iq") {
        Some(v) if !v.is_null() => serde_json::from_value(v.clone()).map_err(|e| ApiError::bad_request(format!("iq: {e}")))?,
        _ => IqOpts::default(),
    };
    // Held to the rules of a plot of this kind.
    let checked = PlotConfig { id: "iq".into(), kind, signals, iq: opts, ..PlotConfig::default() }.validated()?;
    let size = |k: &str, d: u64| body.get(k).and_then(Value::as_u64).unwrap_or(d).clamp(16, 4096) as usize;
    let ask = iq::Ask {
        kind,
        opts: checked.iq,
        from: num(body, "from")?.unwrap_or(f64::NEG_INFINITY),
        to: num(body, "to")?.unwrap_or(f64::INFINITY),
        width: size("width", 600),
        height: size("height", 400),
    };
    Ok((ask, checked.signals))
}

/// Analyse I/Q signals as `iq_ask` says: the samples are copied out of the store, then worked on
/// off the async workers.
pub(super) async fn iq_run(state: &AppState, pid: &str, ask: iq::Ask, signals: &[Signal]) -> ApiResult<Value> {
    let (budget, chunk) = ask.extraction();
    let inputs = state.data.iq_inputs(state, pid, signals, ask.from, ask.to, budget, chunk);
    tokio::task::spawn_blocking(move || iq::analyze(&ask, inputs)).await.map_err(|_| ApiError::internal("the analysis failed"))
}

async fn iq_view(State(state): State<AppState>, Path(pid): Path<String>, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    let (ask, signals) = iq_ask(&body)?;
    Ok(Json(iq_run(&state, &pid, ask, &signals).await?))
}

// ---------------------------------------------------------------- plots

async fn plots_list(State(state): State<AppState>, Path(pid): Path<String>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    Ok(Json(json!({ "plots": state.data.plots(&state, &pid) })))
}

fn lane_from(l: &Value) -> ApiResult<Lane> {
    let mut lane = Lane { title: l.get("title").and_then(Value::as_str).unwrap_or("").to_string(), ..Lane::default() };
    let trace_of = |t: &Value| -> ApiResult<Trace> {
        match t {
            Value::String(s) => Ok(Trace { series: s.clone(), ..Trace::default() }),
            Value::Object(_) => Ok(Trace {
                series: t.get("series").and_then(Value::as_str).ok_or_else(|| ApiError::bad_request("a trace is {series, color?, hidden?, style?}"))?.to_string(),
                color: t.get("color").and_then(Value::as_u64).unwrap_or(0).min(255) as u8,
                hidden: t.get("hidden").and_then(Value::as_bool).unwrap_or(false),
                style: t.get("style").and_then(Value::as_str).unwrap_or("").to_string(),
            }),
            _ => Err(ApiError::bad_request("a trace is a series name or {series, color?, hidden?, style?}")),
        }
    };
    for key in ["series", "traces"] {
        if let Some(Value::Array(list)) = l.get(key) {
            for t in list {
                lane.traces.push(trace_of(t)?);
            }
        } else if let Some(Value::String(s)) = l.get(key) {
            lane.traces.push(Trace { series: s.clone(), ..Trace::default() });
        }
    }
    lane.min = num(l, "min")?;
    lane.max = num(l, "max")?;
    lane.log = l.get("log").and_then(Value::as_bool).unwrap_or(false);
    lane.weight = l.get("weight").and_then(Value::as_f64).unwrap_or(0.0);
    Ok(lane)
}

/// A plot from what a sender gave, over `base` when it changes an existing one. `series` alone
/// makes lanes by unit and kind; `lanes` says them; `add` and `remove` change a plot's series.
pub(super) fn plot_from_spec(state: &AppState, pid: &str, id: &str, spec: &Value, base: Option<PlotConfig>) -> ApiResult<PlotConfig> {
    let existed = base.is_some();
    let mut p = base.unwrap_or_else(|| PlotConfig { id: id.to_string(), ..PlotConfig::default() });
    p.id = id.to_string();
    if let Some(t) = spec.get("title").and_then(Value::as_str) {
        p.title = t.to_string();
    }
    if let Some(k) = spec.get("kind").and_then(Value::as_str) {
        let kind = PlotKind::parse(k).ok_or_else(|| ApiError::bad_request(format!("kind: time, constellation, spectrum, waterfall or eye, not {k:?}")))?;
        if kind != p.kind {
            // Between lanes and I/Q signals what the old plot drew goes; between I/Q kinds the
            // signals stay (a waterfall keeps the first), as the plot's own kind menu does.
            if kind == PlotKind::Time || p.kind == PlotKind::Time {
                p.lanes.clear();
                p.markers.clear();
                p.signals.clear();
            } else if kind == PlotKind::Waterfall {
                p.signals.truncate(1);
            }
            p.kind = kind;
        }
    }
    iq_spec(spec, &mut p.iq)?;
    if p.kind != PlotKind::Time {
        if spec.get("lanes").is_some() || spec.get("markers").is_some() {
            return Err(ApiError::bad_request(format!("a {} plot has signals (i and q), not lanes or markers", p.kind.word())));
        }
        if let Some(Value::Array(list)) = spec.get("signals") {
            p.signals = list.iter().map(signal_from).collect::<ApiResult<_>>()?;
        } else if let Some(i) = spec.get("i").and_then(Value::as_str) {
            p.signals = vec![Signal { i: i.to_string(), q: spec.get("q").and_then(Value::as_str).unwrap_or("").to_string(), ..Signal::default() }];
        } else if spec.get("series").is_some() {
            p.signals = vec![signal_of_names(&names_of(spec, "series")?)?];
        }
        let remove = names_of(spec, "remove")?;
        p.signals.retain(|sg| !remove.contains(&sg.i) && !remove.contains(&sg.q));
        let add = names_of(spec, "add")?;
        if !add.is_empty() {
            p.signals.push(signal_of_names(&add)?);
        }
        if let Some(v) = num(spec, "span")? {
            p.span = v;
        }
        if let Some(b) = spec.get("follow").and_then(Value::as_bool) {
            p.follow = b;
        }
        if let Some(b) = spec.get("linked").and_then(Value::as_bool) {
            p.linked = b;
        }
        if !existed && p.signals.is_empty() {
            return Err(ApiError::bad_request(format!("a {} plot needs a signal: `i` and `q` (series names), or `signals: [{{i, q}}]`", p.kind.word())));
        }
        return Ok(p);
    }
    let info = |n: &str| state.data.kind_and_unit(state, pid, n);
    if let Some(Value::Array(lanes)) = spec.get("lanes") {
        p.lanes = lanes.iter().map(lane_from).collect::<ApiResult<_>>()?;
    } else if spec.get("series").is_some() {
        p.lanes = plots::auto_lanes(&names_of(spec, "series")?, &info);
    }
    let remove = names_of(spec, "remove")?;
    if !remove.is_empty() {
        for l in &mut p.lanes {
            l.traces.retain(|t| !remove.contains(&t.series));
        }
        p.lanes.retain(|l| !l.traces.is_empty());
        p.markers.retain(|m| !remove.contains(m));
    }
    let add = names_of(spec, "add")?;
    if !add.is_empty() {
        let have: Vec<String> = p.lanes.iter().flat_map(|l| l.traces.iter().map(|t| t.series.clone())).collect();
        let fresh: Vec<String> = add.into_iter().filter(|n| !have.contains(n)).collect();
        p.lanes.extend(plots::auto_lanes(&fresh, &info));
    }
    if let Some(s) = num(spec, "span")? {
        p.span = s;
    }
    if let Some(b) = spec.get("follow").and_then(Value::as_bool) {
        p.follow = b;
    }
    if let Some(b) = spec.get("linked").and_then(Value::as_bool) {
        p.linked = b;
    }
    if spec.get("markers").is_some() {
        p.markers = names_of(spec, "markers")?;
    }
    if !existed && p.lanes.is_empty() {
        return Err(ApiError::bad_request("a plot needs series: pass `series` (names) or `lanes`"));
    }
    Ok(p)
}

/// A signal as a sender gives it: `{i, q?}`, `[i, q]` or a series name (a real signal).
fn signal_from(v: &Value) -> ApiResult<Signal> {
    match v {
        Value::String(s) => Ok(Signal { i: s.clone(), ..Signal::default() }),
        Value::Array(l) => signal_of_names(&l.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>()),
        Value::Object(_) => Ok(Signal {
            i: v.get("i").and_then(Value::as_str).ok_or_else(|| ApiError::bad_request("a signal is {i, q?}: the in-phase series and the quadrature one"))?.to_string(),
            q: v.get("q").and_then(Value::as_str).unwrap_or("").to_string(),
            color: v.get("color").and_then(Value::as_u64).unwrap_or(0).min(255) as u8,
            hidden: v.get("hidden").and_then(Value::as_bool).unwrap_or(false),
        }),
        _ => Err(ApiError::bad_request("a signal is {i, q?}")),
    }
}

/// One name: a real signal; two: in-phase and quadrature.
fn signal_of_names(names: &[String]) -> ApiResult<Signal> {
    match names {
        [i] => Ok(Signal { i: i.clone(), ..Signal::default() }),
        [i, q] => Ok(Signal { i: i.clone(), q: q.clone(), ..Signal::default() }),
        _ => Err(ApiError::bad_request("an I/Q signal is two series (in-phase, quadrature) or one real series")),
    }
}

/// The analysis options a sender gives, flat (`fft`, `centerHz`, …) or under `iq`, over `o`. A key
/// given as null goes back to its default.
pub(super) fn iq_spec(spec: &Value, o: &mut IqOpts) -> ApiResult<()> {
    let nested = spec.get("iq").filter(|v| v.is_object());
    for src in [Some(spec), nested].into_iter().flatten() {
        let opt = |keys: &[&str]| -> ApiResult<Option<Option<f64>>> {
            for k in keys {
                match src.get(*k) {
                    None => continue,
                    Some(Value::Null) => return Ok(Some(None)),
                    Some(x) => return x.as_f64().map(|f| Some(Some(f))).ok_or_else(|| ApiError::bad_request(format!("{k} is a number"))),
                }
            }
            Ok(None)
        };
        let text = |k: &str| src.get(k).map(|v| v.as_str().unwrap_or("").to_string());
        if let Some(v) = opt(&["fft", "fftSize"])? {
            o.fft = v.map_or(0, |f| f.clamp(0.0, 1e9) as u32);
        }
        if let Some(w) = text("window") {
            o.window = w;
        }
        if let Some(v) = opt(&["centerHz", "center", "centerFrequency"])? {
            o.center = v.unwrap_or(0.0);
        }
        if let Some(v) = opt(&["sampleRate", "rate"])? {
            o.rate = v;
        }
        if let Some(v) = opt(&["symbolRate"])? {
            o.symbol_rate = v;
        }
        if let Some(m) = text("modulation") {
            o.modulation = m;
        }
        if let Some(v) = opt(&["dbMin"])? {
            o.db_min = v;
        }
        if let Some(v) = opt(&["dbMax"])? {
            o.db_max = v;
        }
        if let Some(v) = opt(&["scale"])? {
            o.scale = v;
        }
        if let Some(Value::String(st)) = src.get("style") {
            o.style = st.clone();
        }
        if let Some(v) = opt(&["points"])? {
            o.points = v.map_or(0, |f| f.clamp(0.0, 1e9) as u32);
        }
    }
    Ok(())
}

async fn plots_create(State(state): State<AppState>, Path(pid): Path<String>, Json(body): Json<Value>) -> ApiResult<Json<PlotConfig>> {
    project(&state, &pid)?;
    let mut spec = body.as_object().cloned().map(Value::Object).ok_or_else(|| ApiError::bad_request("the body is an object: {title?, series?, lanes?, …}"))?;
    let title = spec.get("title").and_then(Value::as_str).unwrap_or("Plot").to_string();
    let id = match spec.get("id").and_then(Value::as_str) {
        Some(i) => {
            if state.data.plot(&state, &pid, i).is_some_and(|p| p.id == i) {
                return Err(ApiError::conflict(format!("a plot {i} exists: change it with PUT plots/{i}")));
            }
            i.to_string()
        }
        None => state.data.free_plot_id(&state, &pid, &title),
    };
    spec["title"] = json!(title);
    let plot = plot_from_spec(&state, &pid, &id, &spec, None)?;
    Ok(Json(state.data.put_plot(&state, &pid, plot)?))
}

async fn plots_put(State(state): State<AppState>, Path((pid, id)): Path<(String, String)>, Json(mut plot): Json<PlotConfig>) -> ApiResult<Json<PlotConfig>> {
    project(&state, &pid)?;
    plot.id = id;
    Ok(Json(state.data.put_plot(&state, &pid, plot)?))
}

async fn plots_delete(State(state): State<AppState>, Path((pid, id)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    if !state.data.delete_plot(&state, &pid, &id) {
        return Err(ApiError::not_found(format!("no plot {id}")));
    }
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- sources

async fn sources_list(State(state): State<AppState>, Path(pid): Path<String>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    Ok(Json(json!({ "sources": state.data.sources.list(&pid) })))
}

async fn sources_start(State(state): State<AppState>, Path(pid): Path<String>, Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    Ok(Json(sources::start(&state, &pid, sources::StartReq::from_json(&body)?)?))
}

async fn sources_stop(State(state): State<AppState>, Path((pid, id)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    if !state.data.sources.stop(&pid, &id) {
        return Err(ApiError::not_found(format!("no source {id}")));
    }
    Ok(Json(json!({ "ok": true })))
}

async fn sources_remove(State(state): State<AppState>, Path((pid, id)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    project(&state, &pid)?;
    if !state.data.sources.remove(&pid, &id) {
        return Err(ApiError::not_found(format!("no source {id}")));
    }
    state.events.emit("data.sources", Some(&pid), json!({ "projectId": pid, "sources": state.data.sources.list(&pid) }));
    Ok(Json(json!({ "ok": true })))
}
