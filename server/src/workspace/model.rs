//! The registry model: what a `workspace.json` holds and how we read it.
//!
//! A registry is shared with agents and with a repository's own tooling, so reading
//! forgives a lot (an entity we cannot use is skipped and counted, a value of the wrong
//! type counts as missing) and writing changes as little as possible. Writes go through
//! [`Doc`], a JSON tree that keeps key order, unknown keys and every entity, whether we
//! understand it or not. (This crate's serde_json sorts object keys: it is built
//! without `preserve_order`.) [`Card`] is the typed, read-only view of one entity.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt;

use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// A card nobody touched for this many days counts as archived (unless pinned or a sample).
pub const ARCHIVE_DAYS: i64 = 7;
/// What a step may name as its viewer. `auto` picks one by the file's extension.
pub const VIEWERS: &[&str] = &["auto", "html", "markdown", "image", "gallery", "compare3d", "pdf", "video", "audio", "text"];
pub const STATUSES: &[&str] = &["active", "done", "archived"];

/// Longest card slug (ids and folder names), in bytes.
const MAX_SLUG: usize = 60;

// ---------------------------------------------------------------- the tree

/// A JSON value that remembers the order of object keys. `Scalar` is null, a
/// bool, a number or a string, never an array or object.
#[derive(Debug, Clone, PartialEq)]
pub enum Doc {
    Object(Vec<(String, Doc)>),
    Array(Vec<Doc>),
    Scalar(Value),
}

impl Doc {
    /// Parse any JSON value. A key that appears twice in one object keeps the last
    /// value (as `JSON.parse` does) at the place it first appeared. A UTF-8 byte order
    /// mark in front is ignored.
    pub fn parse(bytes: &[u8]) -> Result<Doc, serde_json::Error> {
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        serde_json::from_slice(bytes)
    }

    /// Two-space indented JSON with a final newline: what `JSON.stringify(v, null, 2)`
    /// gives, so a file written by Node tooling round-trips unchanged.
    pub fn to_pretty(&self) -> Vec<u8> {
        let mut out = serde_json::to_vec_pretty(self).unwrap_or_else(|_| b"{}".to_vec());
        out.push(b'\n');
        out
    }

    pub fn str(s: impl Into<String>) -> Doc {
        Doc::Scalar(Value::String(s.into()))
    }

    pub fn bool(b: bool) -> Doc {
        Doc::Scalar(Value::Bool(b))
    }

    pub fn int(i: i64) -> Doc {
        Doc::Scalar(Value::from(i))
    }

    pub fn object(fields: Vec<(&str, Doc)>) -> Doc {
        Doc::Object(fields.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    /// The value of `key`; `None` when it is missing or this is not an object.
    pub fn get(&self, key: &str) -> Option<&Doc> {
        match self {
            Doc::Object(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Doc> {
        match self {
            Doc::Object(fields) => fields.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Doc::Scalar(Value::String(s)) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Doc::Scalar(Value::Bool(b)) => Some(*b),
            _ => None,
        }
    }

    /// A whole number (`3`, or `3.0` as some tools write it) that fits an i64.
    pub fn as_i64(&self) -> Option<i64> {
        let Doc::Scalar(Value::Number(n)) = self else { return None };
        if let Some(i) = n.as_i64() {
            return Some(i);
        }
        let f = n.as_f64()?;
        (f.fract() == 0.0 && f >= i64::MIN as f64 && f < i64::MAX as f64).then_some(f as i64)
    }

    pub fn as_array(&self) -> Option<&Vec<Doc>> {
        match self {
            Doc::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_array_mut(&mut self) -> Option<&mut Vec<Doc>> {
        match self {
            Doc::Array(items) => Some(items),
            _ => None,
        }
    }

    /// Replace the value of `key` where it stands, or add the key at the end. Does
    /// nothing unless this is an object.
    pub fn set(&mut self, key: &str, value: Doc) {
        let Doc::Object(fields) = self else { return };
        match fields.iter_mut().find(|(k, _)| k == key) {
            Some((_, slot)) => *slot = value,
            None => fields.push((key.to_string(), value)),
        }
    }

    /// Like [`Doc::set`], but a new key goes right after the first of `after` that the
    /// object has (tried in `after`'s order), so it lands where a person would put it.
    pub fn set_after(&mut self, key: &str, value: Doc, after: &[&str]) {
        let Doc::Object(fields) = self else { return };
        if let Some((_, slot)) = fields.iter_mut().find(|(k, _)| k == key) {
            *slot = value;
            return;
        }
        let at = after.iter().find_map(|a| fields.iter().position(|(k, _)| k == a)).map(|i| i + 1).unwrap_or(fields.len());
        fields.insert(at, (key.to_string(), value));
    }

    pub fn remove(&mut self, key: &str) -> Option<Doc> {
        let Doc::Object(fields) = self else { return None };
        let i = fields.iter().position(|(k, _)| k == key)?;
        Some(fields.remove(i).1)
    }
}

impl Serialize for Doc {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Doc::Object(fields) => {
                let mut map = s.serialize_map(Some(fields.len()))?;
                for (k, v) in fields {
                    map.serialize_entry(k, v)?;
                }
                map.end()
            }
            Doc::Array(items) => s.collect_seq(items),
            Doc::Scalar(v) => v.serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for Doc {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Doc, D::Error> {
        d.deserialize_any(DocVisitor)
    }
}

struct DocVisitor;

impl<'de> Visitor<'de> for DocVisitor {
    type Value = Doc;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> Result<Doc, E> {
        Ok(Doc::bool(v))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<Doc, E> {
        Ok(Doc::Scalar(Value::from(v)))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<Doc, E> {
        Ok(Doc::Scalar(Value::from(v)))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> Result<Doc, E> {
        Ok(Doc::Scalar(serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)))
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<Doc, E> {
        Ok(Doc::str(v))
    }

    fn visit_string<E: de::Error>(self, v: String) -> Result<Doc, E> {
        Ok(Doc::str(v))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Doc, E> {
        Ok(Doc::Scalar(Value::Null))
    }

    fn visit_none<E: de::Error>(self) -> Result<Doc, E> {
        Ok(Doc::Scalar(Value::Null))
    }

    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Doc, D::Error> {
        Doc::deserialize(d)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Doc, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(Doc::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Doc, A::Error> {
        let mut fields: Vec<(String, Doc)> = Vec::new();
        // Key → position, so a file with many keys (it may come from a repository)
        // costs no more than one pass.
        let mut seen: HashMap<String, usize> = HashMap::new();
        while let Some(key) = map.next_key::<String>()? {
            let value: Doc = map.next_value()?;
            match seen.get(&key) {
                Some(&i) => fields[i].1 = value,
                None => {
                    seen.insert(key.clone(), fields.len());
                    fields.push((key, value));
                }
            }
        }
        Ok(Doc::Object(fields))
    }
}

// ---------------------------------------------------------------- registries

/// A registry without cards.
pub fn empty_registry() -> Doc {
    Doc::object(vec![("entities", Doc::Array(vec![]))])
}

/// The registry's `entities` array, made an empty one first when it is missing or
/// not an array. `None` when the document is not an object at all.
pub fn entities_mut(doc: &mut Doc) -> Option<&mut Vec<Doc>> {
    if !matches!(doc, Doc::Object(_)) {
        return None;
    }
    if doc.get("entities").and_then(Doc::as_array).is_none() {
        doc.set("entities", Doc::Array(vec![]));
    }
    doc.get_mut("entities").and_then(Doc::as_array_mut)
}

/// Position in `entities` of the entity whose `id` is `id`.
pub fn find_entity(doc: &Doc, id: &str) -> Option<usize> {
    doc.get("entities")?.as_array()?.iter().position(|e| e.get("id").and_then(Doc::as_str) == Some(id))
}

// ---------------------------------------------------------------- typed view

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub name: String,
    pub path: String,
    pub viewer: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub id: String,
    pub title: String,
    pub description: String,
    pub icon: Option<String>,
    /// The entity's `type` (`standalone`, `group`…).
    pub kind: String,
    pub category: String,
    pub created: String,
    pub updated: Option<String>,
    pub folder: String,
    pub steps: Vec<Step>,
    pub default_step: Option<i64>,
    pub status: String,
    pub pinned: bool,
    pub sample: bool,
}

/// `key` as a string; any other type counts as missing.
fn text<'a>(e: &'a Doc, key: &str) -> Option<&'a str> {
    e.get(key).and_then(Doc::as_str)
}

fn not_blank(s: &str) -> bool {
    !s.trim().is_empty()
}

fn not_empty(s: &str) -> bool {
    !s.is_empty()
}

impl Step {
    /// `n` is the step's 0-based position (for the fallback name). Every array item
    /// makes a step, readable or not, so indexes match the registry's.
    fn from_doc(n: usize, s: &Doc) -> Step {
        Step {
            name: text(s, "name").filter(|v| not_blank(v)).map(str::to_string).unwrap_or_else(|| format!("Step {}", n + 1)),
            path: text(s, "path").unwrap_or_default().to_string(),
            viewer: text(s, "viewer").filter(|v| not_empty(v)).map(str::to_string),
        }
    }
}

impl Card {
    /// Read one entity. `None` without a usable `id` or `folder`; everything else has
    /// a default.
    pub fn from_doc(e: &Doc) -> Option<Card> {
        let id = text(e, "id").filter(|v| not_blank(v))?;
        let folder = text(e, "folder").filter(|v| not_blank(v))?;
        let steps = match e.get("steps").and_then(Doc::as_array) {
            Some(list) => list.iter().enumerate().map(|(n, s)| Step::from_doc(n, s)).collect(),
            None => vec![],
        };
        Some(Card {
            id: id.to_string(),
            title: text(e, "title").filter(|v| not_blank(v)).unwrap_or(id).to_string(),
            description: text(e, "description").unwrap_or_default().to_string(),
            icon: text(e, "icon").filter(|v| not_empty(v)).map(str::to_string),
            kind: text(e, "type").unwrap_or("standalone").to_string(),
            category: text(e, "category").unwrap_or_default().to_string(),
            created: text(e, "created").unwrap_or_default().to_string(),
            updated: text(e, "updated").filter(|v| not_empty(v)).map(str::to_string),
            folder: folder.to_string(),
            steps,
            default_step: e.get("defaultStep").and_then(Doc::as_i64),
            status: text(e, "status").filter(|v| not_empty(v)).unwrap_or("active").to_string(),
            pinned: e.get("pinned").and_then(Doc::as_bool) == Some(true),
            sample: e.get("sample").and_then(Doc::as_bool) == Some(true),
        })
    }

    /// Every usable card in file order, and how many entities were not usable.
    pub fn all_from(doc: &Doc) -> (Vec<Card>, usize) {
        let Some(list) = doc.get("entities").and_then(Doc::as_array) else { return (vec![], 0) };
        let cards: Vec<Card> = list.iter().filter_map(Card::from_doc).collect();
        let skipped = list.len() - cards.len();
        (cards, skipped)
    }

    /// When the card last changed, in ms: `updated`, else `created`, else 0.
    pub fn touched_ms(&self) -> i64 {
        self.updated.as_deref().and_then(parse_date_ms).or_else(|| parse_date_ms(&self.created)).unwrap_or(0)
    }

    /// Archived on purpose, or (unless pinned or a sample) not touched since `cutoff_ms`.
    pub fn archived(&self, cutoff_ms: i64) -> bool {
        if self.status == "archived" {
            return true;
        }
        if self.pinned || self.sample {
            return false;
        }
        self.touched_ms() < cutoff_ms
    }

    /// The step a card opens on: `defaultStep` when it names a step, else the newest.
    pub fn default_index(&self) -> Option<usize> {
        let last = self.steps.len().checked_sub(1)?;
        match self.default_step.and_then(|i| usize::try_from(i).ok()) {
            Some(i) if i <= last => Some(i),
            _ => Some(last),
        }
    }
}

/// List order: pinned cards, then the most recently touched, then active before
/// done or archived, then by title (ignoring case).
pub fn compare_cards(a: &Card, b: &Card) -> Ordering {
    b.pinned
        .cmp(&a.pinned)
        .then_with(|| b.touched_ms().cmp(&a.touched_ms()))
        .then_with(|| (b.status == "active").cmp(&(a.status == "active")))
        .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
}

// ---------------------------------------------------------------- dates

/// A local wall-clock time in ms. In a DST overlap the earlier instant wins; a time
/// that a DST jump skips is read an hour later.
fn local_ms(naive: NaiveDateTime) -> Option<i64> {
    Local
        .from_local_datetime(&naive)
        .earliest()
        .or_else(|| Local.from_local_datetime(&(naive + chrono::TimeDelta::hours(1))).earliest())
        .map(|t| t.timestamp_millis())
}

/// `YYYY-MM-DD` exactly (four, two and two digits).
fn ymd(s: &str) -> Option<NaiveDate> {
    let b = s.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' || !digits(0..4) || !digits(5..7) || !digits(8..10) {
        return None;
    }
    NaiveDate::from_ymd_opt(s[0..4].parse().ok()?, s[5..7].parse().ok()?, s[8..10].parse().ok()?)
}

/// A registry date in ms since the epoch. RFC 3339 is exact; a date and time without
/// an offset is local time; anything that starts with `YYYY-MM-DD` is at least that
/// day's local midnight.
pub fn parse_date_ms(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(t.timestamp_millis());
    }
    for format in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S"] {
        if let Some(ms) = NaiveDateTime::parse_from_str(s, format).ok().and_then(local_ms) {
            return Some(ms);
        }
    }
    let day = ymd(s.get(..10)?)?;
    local_ms(day.and_time(NaiveTime::MIN))
}

/// Cards touched before this instant (local midnight, [`ARCHIVE_DAYS`] days ago)
/// count as archived.
pub fn archive_cutoff_ms() -> i64 {
    let day = Local::now().date_naive() - chrono::TimeDelta::days(ARCHIVE_DAYS);
    local_ms(day.and_time(NaiveTime::MIN)).unwrap_or(0)
}

/// Now, as Workbench stamps its own registries: UTC, to the second.
pub fn now_stamp() -> String {
    Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Today's local date, as a repository's registry has it.
pub fn local_day() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

// ---------------------------------------------------------------- names

/// The slug a card's id and folder are made from: at most [`MAX_SLUG`] bytes, `card`
/// when the title has no letters or digits.
pub fn card_slug(title: &str) -> String {
    let mut slug = crate::util::slug(title);
    // Slugs are ASCII, so any byte count is a character boundary.
    slug.truncate(MAX_SLUG);
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() { "card".to_string() } else { slug.to_string() }
}

/// `base`, or `base-2`, `base-3`… (up to 9999), whichever `taken` says is free; after
/// that a random suffix.
pub fn unique(base: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(base) {
        return base.to_string();
    }
    (2..=9999)
        .map(|n| format!("{base}-{n}"))
        .find(|c| !taken(c))
        .unwrap_or_else(|| format!("{base}-{}", crate::util::random_token(4)))
}

/// Whether `folder` can name a card folder: one plain, visible path component that is
/// not the shared assets folder.
pub fn valid_folder(folder: &str) -> bool {
    !folder.is_empty()
        && folder.len() <= 200
        && !folder.starts_with('.')
        && !folder.contains(['/', '\\', '\0'])
        && folder != super::store::SHARED_DIR
        && crate::util::os::path::check_component(folder).is_ok()
}

/// How a step is shown: its own viewer when it names a known one (other than
/// `auto`), else a gallery for a folder, else by extension.
pub fn step_kind(viewer: Option<&str>, path: &str, is_dir: bool) -> &'static str {
    if let Some(known) = viewer.and_then(|v| VIEWERS.iter().copied().find(|k| *k == v && *k != "auto")) {
        return known;
    }
    if is_dir { "gallery" } else { kind_for_path(path) }
}

/// The viewer a file gets by its extension; `file` means download only.
pub fn kind_for_path(path: &str) -> &'static str {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext.to_ascii_lowercase(),
        _ => return "file",
    };
    match ext.as_str() {
        "html" | "htm" => "html",
        "md" | "markdown" => "markdown",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "avif" | "ico" => "image",
        "pdf" => "pdf",
        "mp4" | "webm" | "mov" | "m4v" | "ogv" => "video",
        "mp3" | "wav" | "ogg" | "oga" | "m4a" | "flac" | "aac" | "opus" => "audio",
        "glb" | "gltf" => "compare3d",
        "txt" | "log" | "json" | "jsonl" | "csv" | "tsv" | "yaml" | "yml" | "toml" | "xml" | "ini" | "cfg" | "conf" | "rs" | "ts" | "tsx" | "js"
        | "mjs" | "jsx" | "py" | "sh" | "css" | "sql" | "diff" | "patch" | "cs" | "go" | "java" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "hh"
        | "hxx" | "v" | "vh" | "sv" | "svh" | "vhd" | "vhdl" => "text",
        _ => "file",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unknown keys everywhere, a float, a null, an entity without an id and a
    /// top-level key after `entities`.
    const REGISTRY: &str = r#"{
  "version": 2,
  "entities": [
    {
      "id": "load-report",
      "title": "Load report",
      "description": "Peak loads",
      "type": "group",
      "category": "analytics",
      "created": "2026-09-01",
      "updated": "2026-09-02",
      "folder": "2026-09-01_load-report",
      "steps": [
        { "name": "Report", "path": "report.html", "viewer": "html", "note": null }
      ],
      "status": "active",
      "defaultStep": 0,
      "x-tool": { "b": 1, "a": [0.25, null, true] }
    },
    { "note": "no id", "weight": 1.5 }
  ],
  "trailer": { "z": "last" }
}"#;

    fn value(bytes: &[u8]) -> Value {
        serde_json::from_slice(bytes).unwrap()
    }

    fn pos(text: &str, needle: &str) -> usize {
        text.find(needle).unwrap_or_else(|| panic!("{needle} missing in {text}"))
    }

    #[test]
    fn a_registry_round_trips_with_its_order_and_unknown_keys() {
        let doc = Doc::parse(REGISTRY.as_bytes()).unwrap();
        let out = doc.to_pretty();
        assert_eq!(value(&out), value(REGISTRY.as_bytes()));
        let text = String::from_utf8(out).unwrap();
        assert!(text.ends_with("}\n"));
        assert!(pos(&text, "\"title\"") < pos(&text, "\"description\""));
        assert!(pos(&text, "\"defaultStep\"") < pos(&text, "\"x-tool\""));
        assert!(pos(&text, "\"b\"") < pos(&text, "\"a\""));
        assert!(pos(&text, "\"entities\"") < pos(&text, "\"trailer\""));
        assert!(text.contains("0.25") && text.contains("\"weight\": 1.5") && text.contains("\"version\": 2"));
        // What JSON.stringify(v, null, 2) would write.
        assert!(text.starts_with("{\n  \"version\": 2,\n  \"entities\": [\n    {\n      \"id\": \"load-report\","), "{text}");
    }

    #[test]
    fn edits_keep_everything_else_in_place() {
        let mut doc = Doc::parse(REGISTRY.as_bytes()).unwrap();
        let i = find_entity(&doc, "load-report").unwrap();
        let e = &mut entities_mut(&mut doc).unwrap()[i];
        e.set("status", Doc::str("done"));
        assert!(e.remove("updated").is_some());
        assert!(e.remove("updated").is_none());
        e.set_after("updated", Doc::str("2026-09-20T08:00:00Z"), &["modified", "created"]);
        e.set_after("pinned", Doc::bool(true), &["nowhere"]);
        let text = String::from_utf8(doc.to_pretty()).unwrap();
        assert!(pos(&text, "\"created\"") < pos(&text, "\"updated\"") && pos(&text, "\"updated\"") < pos(&text, "\"folder\""));
        assert!(pos(&text, "\"steps\"") < pos(&text, "\"status\": \"done\"") && pos(&text, "\"status\"") < pos(&text, "\"defaultStep\""));
        assert!(pos(&text, "\"x-tool\"") < pos(&text, "\"pinned\""), "a key with no anchor goes last");
        assert!(text.contains("\"note\": \"no id\""), "the entity without an id stays");
        // Edits on something that is not an object do nothing.
        let mut scalar = Doc::int(1);
        scalar.set("x", Doc::int(2));
        scalar.set_after("x", Doc::int(2), &[]);
        assert_eq!(scalar.get("x"), None);
        assert_eq!(scalar.remove("x"), None);
        assert_eq!(scalar, Doc::int(1));
    }

    #[test]
    fn duplicate_keys_keep_the_last_value_at_the_first_place() {
        let doc = Doc::parse(br#"{"a": 1, "b": 2, "a": 3}"#).unwrap();
        assert_eq!(doc, Doc::object(vec![("a", Doc::int(3)), ("b", Doc::int(2))]));
        // A BOM is not part of the JSON; numbers keep their kind.
        let doc = Doc::parse(b"\xEF\xBB\xBF{\"i\": 18446744073709551615, \"n\": -4, \"f\": 2.5}").unwrap();
        assert_eq!(doc.get("n").and_then(Doc::as_i64), Some(-4));
        assert_eq!(doc.get("f").and_then(Doc::as_i64), None);
        assert!(String::from_utf8(doc.to_pretty()).unwrap().contains("18446744073709551615"));
        assert!(Doc::parse(b"{\"a\": }").is_err());
    }

    #[test]
    fn registry_helpers() {
        let mut doc = Doc::parse(br#"{"entities": {"not": "an array"}, "keep": 1}"#).unwrap();
        entities_mut(&mut doc).unwrap().push(Doc::object(vec![("id", Doc::str("x"))]));
        assert_eq!(find_entity(&doc, "x"), Some(0));
        assert_eq!(find_entity(&doc, "y"), None);
        let text = String::from_utf8(doc.to_pretty()).unwrap();
        assert!(pos(&text, "\"entities\"") < pos(&text, "\"keep\""), "fixed in place");
        let mut missing = Doc::parse(b"{}").unwrap();
        assert!(entities_mut(&mut missing).unwrap().is_empty());
        assert!(entities_mut(&mut Doc::Array(vec![])).is_none());
        assert_eq!(empty_registry().to_pretty(), b"{\n  \"entities\": []\n}\n");
    }

    #[test]
    fn cards_are_read_leniently() {
        let e = Doc::parse(br#"{"id":"x","folder":"f","title":5,"steps":[{"path":7}],"pinned":"yes","defaultStep":9}"#).unwrap();
        let c = Card::from_doc(&e).unwrap();
        assert_eq!((c.title.as_str(), c.steps[0].name.as_str(), c.steps[0].path.as_str()), ("x", "Step 1", ""));
        assert!(!c.pinned && !c.sample);
        assert_eq!(c.default_index(), Some(0));
        assert_eq!((c.status.as_str(), c.kind.as_str(), c.updated.as_deref()), ("active", "standalone", None));

        let doc = Doc::parse(br#"{"entities":[{"id":"a","folder":"f"},{"folder":"g"},{"id":"  ","folder":"h"},{"id":"b"},7]}"#).unwrap();
        let (cards, skipped) = Card::all_from(&doc);
        assert_eq!((cards.len(), skipped), (1, 4));
        assert_eq!(Card::all_from(&Doc::parse(b"{}").unwrap()), (vec![], 0));

        let e = Doc::parse(br#"{"id":"c","folder":"f","sample":true,"defaultStep":1.0,"icon":"","steps":[{"name":" "},{"name":"Two","viewer":""}]}"#).unwrap();
        let c = Card::from_doc(&e).unwrap();
        assert!(c.sample && c.icon.is_none() && c.steps[1].viewer.is_none());
        assert_eq!((c.steps[0].name.as_str(), c.steps[1].name.as_str()), ("Step 1", "Two"));
        assert_eq!(c.default_index(), Some(1));
        assert_eq!(Card::from_doc(&Doc::parse(br#"{"id":"d","folder":"f","defaultStep":-1,"steps":[{},{}]}"#).unwrap()).unwrap().default_index(), Some(1));
        assert_eq!(Card::from_doc(&Doc::parse(br#"{"id":"d","folder":"f"}"#).unwrap()).unwrap().default_index(), None);
    }

    fn card(title: &str, touched: &str, status: &str, pinned: bool) -> Card {
        Card {
            id: title.to_lowercase(),
            title: title.into(),
            description: String::new(),
            icon: None,
            kind: "standalone".into(),
            category: String::new(),
            created: "2019-01-01".into(),
            updated: Some(touched.into()),
            folder: "f".into(),
            steps: vec![],
            default_step: None,
            status: status.into(),
            pinned,
            sample: false,
        }
    }

    #[test]
    fn lists_sort_pinned_then_fresh() {
        let pinned = card("Pinned", "2019-03-01", "active", true);
        let fresh = card("Fresh", &now_stamp(), "done", false);
        let old = card("Old", "2020-05-01", "active", false);
        let mut list = vec![old.clone(), fresh.clone(), pinned.clone()];
        list.sort_by(compare_cards);
        let titles: Vec<&str> = list.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Pinned", "Fresh", "Old"]);
        // Ties: active first, then title regardless of case.
        let mut same = vec![card("b", "2020-05-01", "done", false), card("C", "2020-05-01", "active", false), card("a", "2020-05-01", "active", false)];
        same.sort_by(compare_cards);
        let titles: Vec<&str> = same.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["a", "C", "b"]);
    }

    #[test]
    fn cards_archive_after_a_week_unless_kept() {
        let cutoff = archive_cutoff_ms();
        assert!(card("Old", "2020-05-01", "active", false).archived(cutoff));
        assert!(!card("Fresh", &now_stamp(), "active", false).archived(cutoff));
        assert!(!card("Pinned", "2020-05-01", "active", true).archived(cutoff));
        assert!(card("Pinned", &now_stamp(), "archived", true).archived(cutoff), "archived on purpose");
        let mut sample = card("Sample", "2020-05-01", "done", false);
        sample.sample = true;
        assert!(!sample.archived(cutoff));
        let day = |ago: i64| (Local::now().date_naive() - chrono::TimeDelta::days(ago)).format("%Y-%m-%d").to_string();
        assert!(!card("Edge", &day(ARCHIVE_DAYS), "active", false).archived(cutoff), "exactly a week ago");
        assert!(card("Older", &day(ARCHIVE_DAYS + 1), "active", false).archived(cutoff));
        // No usable date at all: as old as it gets.
        let mut undated = card("Undated", "someday", "active", false);
        undated.created = String::new();
        assert_eq!(undated.touched_ms(), 0);
    }

    #[test]
    fn dates() {
        assert_eq!(parse_date_ms("2026-09-15T10:00:00Z"), Some(1_789_466_400_000));
        assert_eq!(parse_date_ms(" 2026-09-15T12:00:00+02:00 "), Some(1_789_466_400_000));
        let midnight = parse_date_ms("2026-09-15").unwrap();
        assert_eq!(parse_date_ms("2026-09-15T10:00").unwrap() - midnight, 10 * 3600 * 1000);
        assert_eq!(parse_date_ms("2026-09-15T10:00:00.250").unwrap() - midnight, 10 * 3600 * 1000 + 250);
        assert_eq!(parse_date_ms("2026-09-15 10:00:00").unwrap() - midnight, 10 * 3600 * 1000);
        assert_eq!(parse_date_ms("2026-09-15 whenever"), Some(midnight));
        for bad in ["soon", "", "   ", "2026-9-15", "2026-13-01", "15.09.2026"] {
            assert_eq!(parse_date_ms(bad), None, "{bad}");
        }
        assert!(parse_date_ms(&now_stamp()).unwrap() > parse_date_ms("2026-01-01").unwrap());
        assert_eq!(parse_date_ms(&local_day()), parse_date_ms(&Local::now().format("%Y-%m-%d").to_string()));
    }

    #[test]
    fn names() {
        assert_eq!(card_slug("  Q3 Load Report!  "), "q3-load-report");
        assert_eq!(card_slug("!!!"), "card");
        let long = card_slug(&"word ".repeat(30));
        assert!(long.len() <= 60 && !long.ends_with('-'), "{long}");
        assert_eq!(unique("a", |c| c == "a" || c == "a-2"), "a-3");
        assert_eq!(unique("a", |_| false), "a");
        assert!(unique("a", |_| true).starts_with("a-"));
        assert!(valid_folder("2026-09-15_x"));
        for bad in ["", ".hidden", "a/b", "..", "_shared", "a\\b", "a\0b"] {
            assert!(!valid_folder(bad), "{bad:?}");
        }
        assert!(!valid_folder(&"x".repeat(201)));
    }

    #[test]
    fn kinds() {
        assert_eq!(step_kind(None, "a/Report.HTML", false), "html");
        assert_eq!(step_kind(Some("compare3d"), "tests.json", false), "compare3d");
        assert_eq!(step_kind(Some("auto"), "x.json", false), "text");
        assert_eq!(step_kind(Some("bogus"), "x.png", false), "image");
        assert_eq!(step_kind(None, "shots", true), "gallery");
        assert_eq!(step_kind(Some("pdf"), "shots", true), "pdf");
        assert_eq!(kind_for_path("model.glb"), "compare3d");
        assert_eq!(kind_for_path("archive.zip"), "file");
        assert_eq!(kind_for_path("notes.MD"), "markdown");
        assert_eq!(kind_for_path("clip.webm"), "video");
        assert_eq!(kind_for_path("take.flac"), "audio");
        assert_eq!(kind_for_path("top.vhd"), "text");
        assert_eq!(kind_for_path("dir.v2/README"), "file");
        assert_eq!(kind_for_path(".html"), "file");
    }
}
