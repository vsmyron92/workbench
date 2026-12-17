//! Saved logins and addresses of the user's Chrome, filled into pages (`[browser] autofill`).
//!
//! **Where from.** The Chrome profile Settings › Browser names (`chrome_profile`, default the one
//! Chrome used last), read when they are wanted and never copied: `Login Data` and
//! `Login Data For Account` (usernames, encrypted passwords) and `Web Data` (addresses). Chrome
//! keeps those files open and locked, so they are read as immutable SQLite files.
//!
//! **Passwords.** Chrome on Linux encrypts each one with AES-128-CBC under a key made from a
//! secret: the one it keeps in the desktop keyring (`v11`; the Secret Service item of schema
//! `chrome_libsecret_os_crypt_password_v2` with `application = chrome`), or a fixed word when it
//! had no keyring (`v10`). Workbench decrypts one password at a time, only to fill it, and it goes
//! nowhere but into the page: not to the web client, not to agents, not to logs. The keyring is
//! never unlocked from here (that would prompt on the desktop): a locked one is reported. KWallet
//! and macOS's Keychain are not read.
//!
//! **Who fills.** The user, from a page's key menu: any saved login (those of the page's site
//! first) and any address. Agents (`browser_fill`): a login saved for the page's own site, or an
//! address, once the user allowed it in the page (`agent_autofill = "ask"`, the default; the user
//! also chooses which one), `always`, or `never`; the password is never in what an agent gets
//! back. In the page a filled password reads as •••• to agents, stays masked when the page's
//! "show password" turns it into text, and cannot be copied out (page.js).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::tab::Tab;
use super::{AgentFill, BrowserConfig, chrome, session_title};
use crate::app::AppState;
use crate::error::ApiError;
use crate::mcp::McpCtx;

pub const OFF: &str = "filling from Chrome is off: the user turns it on in Settings › Browser (Fill in from Chrome)";
/// How long an agent's request waits for the user's answer.
pub const ASK_WAIT: Duration = Duration::from_secs(120);

// ---------------------------------------------------------------- the profile

/// The Chrome profile saved logins and addresses come from.
#[derive(Debug, Clone)]
pub struct Source {
    /// The profile's folder.
    pub dir: PathBuf,
    /// The name the user gave the profile.
    pub profile_name: String,
    /// The `application` of the browser's key in the desktop keyring.
    pub app: &'static str,
    /// `[browser] password_store`.
    pub store: Option<String>,
}

/// Tests read a made-up user data folder instead of this computer's Chrome.
#[cfg(test)]
pub static TEST_USER_DATA: parking_lot::Mutex<Option<PathBuf>> = parking_lot::Mutex::new(None);

pub fn source(cfg: &BrowserConfig) -> Result<Source, String> {
    if cfg.autofill != Some(true) {
        return Err(OFF.into());
    }
    #[cfg(test)]
    let found = TEST_USER_DATA.lock().clone().map(|d| (d, "Google Chrome"));
    #[cfg(not(test))]
    let found = None;
    let found = found.or_else(|| chrome::installed().into_iter().find_map(|i| i.user_data.map(|d| (d, i.name))));
    let Some((ud, name)) = found else {
        return Err("no Chrome profile was found on this computer to fill from".into());
    };
    let (profiles, last) = chrome::profiles(&ud);
    let wanted = cfg.chrome_profile.clone().or(last).unwrap_or_else(|| "Default".into());
    let Some(p) = profiles.iter().find(|p| p.dir == wanted) else {
        return Err(format!("the Chrome profile {wanted:?} was not found (Settings › Browser)"));
    };
    Ok(Source { dir: ud.join(&wanted), profile_name: p.name.clone(), app: keyring_app(name), store: cfg.password_store.clone() })
}

/// The `application` attribute each browser gives its key in the keyring (Chromium's
/// `os_crypt`); Chrome's and Chromium's seen here, Brave's and Edge's as they are documented.
fn keyring_app(browser: &str) -> &'static str {
    match browser {
        "Chromium" => "chromium",
        "Brave" => "brave",
        "Microsoft Edge" => "microsoft-edge",
        _ => "chrome",
    }
}

// ---------------------------------------------------------------- reading Chrome's files

#[derive(Debug, Clone)]
enum Cell {
    Null,
    Int(i64),
    Text(String),
    Blob(Vec<u8>),
}

impl Cell {
    fn text(&self) -> String {
        match self {
            Cell::Text(s) => s.clone(),
            Cell::Blob(b) => String::from_utf8_lossy(b).into_owned(),
            Cell::Int(n) => n.to_string(),
            Cell::Null => String::new(),
        }
    }
    fn int(&self) -> i64 {
        match self {
            Cell::Int(n) => *n,
            _ => 0,
        }
    }
    fn bytes(&self) -> &[u8] {
        match self {
            Cell::Blob(b) => b,
            Cell::Text(s) => s.as_bytes(),
            _ => &[],
        }
    }
}

/// `path` for an SQLite URI: everything but unreserved characters and `/` percent-encoded.
fn uri_path(path: &Path) -> String {
    let mut o = String::new();
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

/// The rows of `sql` over the SQLite file `path`, read as an immutable file (Chrome holds it open
/// with an exclusive lock). A read Chrome tore by writing at that moment is tried again once.
#[cfg(unix)]
fn query(path: &Path, sql: &str, args: &[i64]) -> Result<Vec<Vec<Cell>>, String> {
    use rusqlite::types::ValueRef;
    use rusqlite::{Connection, OpenFlags};
    let uri = format!("file:{}?immutable=1", uri_path(path));
    let once = || -> rusqlite::Result<Vec<Vec<Cell>>> {
        let c = Connection::open_with_flags(&uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        let mut st = c.prepare(sql)?;
        let n = st.column_count();
        let rows = st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
            (0..n)
                .map(|i| {
                    Ok(match r.get_ref(i)? {
                        ValueRef::Null => Cell::Null,
                        ValueRef::Integer(v) => Cell::Int(v),
                        ValueRef::Real(v) => Cell::Int(v as i64),
                        ValueRef::Text(t) => Cell::Text(String::from_utf8_lossy(t).into_owned()),
                        ValueRef::Blob(b) => Cell::Blob(b.to_vec()),
                    })
                })
                .collect::<rusqlite::Result<Vec<Cell>>>()
        })?;
        rows.collect()
    };
    let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    once()
        .or_else(|_| {
            std::thread::sleep(Duration::from_millis(250));
            once()
        })
        .map_err(|e| format!("Chrome's {file:?} could not be read: {e}"))
}

#[cfg(not(unix))]
fn query(_: &Path, _: &str, _: &[i64]) -> Result<Vec<Vec<Cell>>, String> {
    Err("Workbench's browser does not run on this system".into())
}

fn tables(path: &Path) -> Result<Vec<String>, String> {
    Ok(query(path, "SELECT name FROM sqlite_master WHERE type = 'table'", &[])?.into_iter().map(|r| r[0].text()).collect())
}

// ---------------------------------------------------------------- logins

/// A saved login, without its password.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Login {
    /// `p12` (the profile's `Login Data`, row 12) or `a3` (`Login Data For Account`).
    pub id: String,
    pub username: String,
    /// Where it was saved: `https://github.com/`.
    pub realm: String,
    /// The same for people: `github.com`.
    pub site: String,
    #[serde(skip)]
    rank: (i64, i64),
}

const LOGIN_FILES: [(&str, &str); 2] = [("p", "Login Data"), ("a", "Login Data For Account")];
const LOGIN_ROWS: &str = "FROM logins WHERE blacklisted_by_user = 0 AND scheme = 0 \
     AND (signon_realm LIKE 'https://%' OR signon_realm LIKE 'http://%')";

/// The profile's saved web logins (form logins of http(s) sites), the most used first.
pub fn logins(src: &Source) -> Result<Vec<Login>, String> {
    let mut all = vec![];
    for (tag, file) in LOGIN_FILES {
        let path = src.dir.join(file);
        if !path.is_file() {
            continue;
        }
        for r in query(&path, &format!("SELECT id, signon_realm, username_value, times_used, date_created {LOGIN_ROWS}"), &[])? {
            let realm = r[1].text();
            all.push(Login { id: format!("{tag}{}", r[0].int()), username: r[2].text(), site: site_label(&realm), realm, rank: (r[3].int(), r[4].int()) });
        }
    }
    all.sort_by(|a, b| b.rank.cmp(&a.rank));
    Ok(all)
}

/// Login `id` and its password. Blocking: the keyring is asked over D-Bus.
pub fn login_with_password(src: &Source, id: &str) -> Result<(Login, Zeroizing<String>), String> {
    let gone = || "that saved login is no longer in Chrome".to_string();
    let (tag, n) = id.split_at(id.len().min(1));
    let file = LOGIN_FILES.iter().find(|(t, _)| *t == tag).map(|(_, f)| *f).ok_or_else(gone)?;
    let n: i64 = n.parse().map_err(|_| gone())?;
    let row = query(&src.dir.join(file), &format!("SELECT signon_realm, username_value, password_value {LOGIN_ROWS} AND id = ?1"), &[n])?
        .into_iter()
        .next()
        .ok_or_else(gone)?;
    let realm = row[0].text();
    let password = decrypt(row[2].bytes(), || secret(src))?;
    Ok((Login { id: id.to_string(), username: row[1].text(), site: site_label(&realm), realm, rank: (0, 0) }, password))
}

/// A password as Chrome on Linux keeps it: `v10` or `v11`, then AES-128-CBC (IV of 16 spaces,
/// PKCS#7) under PBKDF2-HMAC-SHA1(secret, "saltysalt", 1 round). `v10`'s secret is "peanuts";
/// `v11`'s comes from the keyring (`secret`, asked only then).
pub fn decrypt(blob: &[u8], secret: impl FnOnce() -> Result<Zeroizing<Vec<u8>>, String>) -> Result<Zeroizing<String>, String> {
    use aes::cipher::{BlockModeDecrypt, KeyIvInit, block_padding::Pkcs7};
    if blob.is_empty() {
        return Ok(Zeroizing::new(String::new()));
    }
    let pass = match blob.get(..3) {
        Some(b"v10") => Zeroizing::new(b"peanuts".to_vec()),
        Some(b"v11") => secret()?,
        _ => return Err("the password is kept in a form Workbench cannot read (it reads Chrome's v10 and v11)".into()),
    };
    let key = derive_key(&pass);
    let mut buf = Zeroizing::new(blob[3..].to_vec());
    let plain = cbc::Decryptor::<aes::Aes128>::new_from_slices(&key[..], &[b' '; 16])
        .map_err(|_| "bad key length".to_string())?
        .decrypt_padded::<Pkcs7>(&mut buf)
        .map_err(|_| "Chrome's key here does not open the password (another keyring entry or password store)".to_string())?;
    let text = std::str::from_utf8(plain).map_err(|_| "the password did not decrypt to text".to_string())?;
    Ok(Zeroizing::new(text.to_string()))
}

fn derive_key(secret: &[u8]) -> Zeroizing<[u8; 16]> {
    use hmac::{Hmac, Mac};
    // PBKDF2 with one round is its first block: HMAC(secret, salt || 1).
    let mut mac = <Hmac<sha1::Sha1> as Mac>::new_from_slice(secret).expect("HMAC takes keys of any length");
    mac.update(b"saltysalt");
    mac.update(&1u32.to_be_bytes());
    let out = mac.finalize().into_bytes();
    let mut key = Zeroizing::new([0u8; 16]);
    key.copy_from_slice(&out[..16]);
    key
}

/// The secret behind `v11` passwords.
fn secret(src: &Source) -> Result<Zeroizing<Vec<u8>>, String> {
    match src.store.as_deref() {
        Some("basic") => Err("the password was kept with the desktop keyring, but [browser] password_store is basic".into()),
        Some(s) if s.starts_with("kwallet") => Err("Workbench does not read KWallet: it fills passwords Chrome keeps with the GNOME keyring (Secret Service)".into()),
        _ => keyring_secret(src.app),
    }
}

#[cfg(target_os = "linux")]
fn keyring_secret(app: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    use secret_service::EncryptionType;
    use secret_service::blocking::SecretService;
    let ss = SecretService::connect(EncryptionType::Dh).map_err(|e| format!("the desktop keyring could not be reached: {e}"))?;
    let attrs = std::collections::HashMap::from([("xdg:schema", "chrome_libsecret_os_crypt_password_v2"), ("application", app)]);
    let found = ss.search_items(attrs).map_err(|e| format!("the desktop keyring could not be searched: {e}"))?;
    let Some(item) = found.unlocked.first() else {
        return Err(if found.locked.is_empty() {
            format!("the desktop keyring holds no key of {app}: Chrome may keep its passwords elsewhere ([browser] password_store)")
        } else {
            "the desktop keyring is locked: unlock it on the desktop, then fill again".into()
        });
    };
    item.get_secret().map(Zeroizing::new).map_err(|e| format!("Chrome's key could not be read from the desktop keyring: {e}"))
}

#[cfg(not(target_os = "linux"))]
fn keyring_secret(_: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    Err("Workbench reads Chrome's saved passwords on Linux only".into())
}

// ---------------------------------------------------------------- addresses

/// A saved address. Only its id and label reach the web client; its fields go into pages.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Address {
    /// Chrome's guid.
    pub id: String,
    /// "Jane Doe, 1 Main Street".
    pub label: String,
    #[serde(skip)]
    pub fields: BTreeMap<&'static str, String>,
}

/// Chrome's field types (`components/autofill/core/browser/field_types.h`) that are filled, by
/// the names page.js knows.
const FIELD_TYPES: &[(i64, &str)] = &[
    (3, "givenName"),
    (4, "additionalName"),
    (5, "familyName"),
    (7, "name"),
    (9, "email"),
    (14, "tel"),
    (30, "line1"),
    (31, "line2"),
    (33, "city"),
    (34, "region"),
    (35, "postalCode"),
    (36, "country"),
    (60, "organization"),
    (77, "street"),
];

/// The profile's saved addresses, the most used first.
pub fn addresses(src: &Source) -> Result<Vec<Address>, String> {
    let path = src.dir.join("Web Data");
    if !path.is_file() {
        return Ok(vec![]);
    }
    let have = tables(&path)?;
    let has = |t: &str| have.iter().any(|h| h == t);
    let (main, tokens) = if has("addresses") && has("address_type_tokens") {
        ("addresses", "address_type_tokens")
    } else if has("local_addresses") && has("local_addresses_type_tokens") {
        ("local_addresses", "local_addresses_type_tokens")
    } else {
        return Ok(vec![]);
    };
    let rows = query(
        &path,
        &format!("SELECT a.guid, t.type, t.value FROM {main} a JOIN {tokens} t ON t.guid = a.guid WHERE t.value != '' ORDER BY a.use_count DESC, a.use_date DESC, a.guid"),
        &[],
    )?;
    let mut list: Vec<Address> = vec![];
    for r in rows {
        let (id, ty, value) = (r[0].text(), r[1].int(), r[2].text());
        let Some(name) = FIELD_TYPES.iter().find(|(t, _)| *t == ty).map(|(_, n)| *n) else { continue };
        if list.last().is_none_or(|a| a.id != id) {
            list.push(Address { id, label: String::new(), fields: BTreeMap::new() });
        }
        list.last_mut().expect("pushed").fields.insert(name, value.trim().to_string());
    }
    for a in &mut list {
        complete(&mut a.fields);
        a.label = address_label(&a.fields);
    }
    list.retain(|a| !a.label.is_empty());
    Ok(list)
}

/// The fields Chrome derives from others: the full name, the street address and its lines.
pub fn complete(f: &mut BTreeMap<&'static str, String>) {
    let get = |f: &BTreeMap<&str, String>, k: &str| f.get(k).filter(|v| !v.is_empty()).cloned();
    if get(f, "name").is_none() {
        let n: Vec<String> = ["givenName", "additionalName", "familyName"].iter().filter_map(|k| get(f, k)).collect();
        if !n.is_empty() {
            f.insert("name", n.join(" "));
        }
    }
    match get(f, "street") {
        Some(street) => {
            let mut lines = street.lines().map(str::trim).filter(|l| !l.is_empty());
            if get(f, "line1").is_none()
                && let Some(l) = lines.next()
            {
                f.insert("line1", l.to_string());
                let rest: Vec<&str> = lines.collect();
                if get(f, "line2").is_none() && !rest.is_empty() {
                    f.insert("line2", rest.join(", "));
                }
            }
        }
        None => {
            let lines: Vec<String> = ["line1", "line2"].iter().filter_map(|k| get(f, k)).collect();
            if !lines.is_empty() {
                f.insert("street", lines.join("\n"));
            }
        }
    }
}

fn address_label(f: &BTreeMap<&'static str, String>) -> String {
    let first = |k: &str| f.get(k).map(|v| v.lines().next().unwrap_or_default().trim().to_string()).filter(|v| !v.is_empty());
    let parts: Vec<String> = [first("name").or_else(|| first("organization")), first("line1").or_else(|| first("email")), first("city")].into_iter().flatten().collect();
    parts.join(", ")
}

// ---------------------------------------------------------------- sites

/// Scheme, host without a leading `www.`, and port of an http(s) URL.
fn site_key(url: &str) -> Option<(String, String, u16)> {
    let u = reqwest::Url::parse(url).ok()?;
    if u.scheme() != "https" && u.scheme() != "http" {
        return None;
    }
    let host = u.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").map(str::to_string).unwrap_or(host);
    Some((u.scheme().to_string(), host, u.port_or_known_default()?))
}

/// Whether a login saved for `realm` belongs to the page at `page`: the same host (`www.` aside)
/// and port, with the same scheme, or saved for http and used on https.
pub fn matches(realm: &str, page: &str) -> bool {
    let (Some((rs, rh, rp)), Some((ps, ph, pp))) = (site_key(realm), site_key(page)) else { return false };
    rh == ph && ((rs == ps && rp == pp) || (rs == "http" && ps == "https" && rp == 80 && pp == 443))
}

/// `github.com`, `localhost:8080`.
pub fn site_label(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(u) => match (u.host_str(), u.port()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            (Some(h), None) => h.to_string(),
            _ => url.to_string(),
        },
        Err(_) => url.to_string(),
    }
}

/// The origin of an http(s) page, as `location.origin` gives it.
pub fn origin_of(url: &str) -> Option<String> {
    let u = reqwest::Url::parse(url).ok()?;
    matches!(u.scheme(), "http" | "https").then(|| u.origin().ascii_serialization())
}

// ---------------------------------------------------------------- filling

/// What to fill.
#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    Login(String),
    Address(String),
}

/// A choice offered to the user when an agent asks.
#[derive(Debug, Clone, Serialize)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

/// An agent's request to fill the page, waiting for the user (`agent_autofill = "ask"`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FillAsk {
    pub id: String,
    pub terminal_id: Option<String>,
    /// The session's title.
    pub agent: Option<String>,
    /// `login` or `address`.
    pub kind: &'static str,
    pub site: String,
    pub choices: Vec<Choice>,
    /// The page's origin when the agent asked: the fill happens only there.
    #[serde(skip)]
    pub origin: String,
}

/// The user's answer to a `FillAsk`, for the agent.
#[derive(Debug)]
pub enum Answer {
    Filled(String),
    Failed(String),
    Denied,
}

/// The user answers an agent's request `ask_id` on `tab`: `deny`, or fill `pick` (one of the
/// choices offered). The agent's call gets the outcome; the user gets what was filled.
pub async fn answer(state: &AppState, tab: &Tab, ask_id: &str, pick: Option<Pick>, deny: bool) -> Result<Option<String>, ApiError> {
    let (ask, tx) = tab.take_ask(ask_id).ok_or_else(|| ApiError::not_found("that request was already answered, or it expired"))?;
    if deny {
        let _ = tx.send(Answer::Denied);
        tab.note_agent(ask.terminal_id.as_deref(), ask.agent.clone(), &format!("was not allowed to fill a saved {}", ask.kind));
        return Ok(None);
    }
    let chosen = match &pick {
        Some(Pick::Login(c)) if ask.kind == "login" => c,
        Some(Pick::Address(c)) if ask.kind == "address" => c,
        _ => {
            let _ = tx.send(Answer::Failed("the user's answer named nothing to fill".into()));
            return Err(ApiError::bad_request(format!("choose the {} to fill", ask.kind)));
        }
    };
    if !ask.choices.iter().any(|c| c.id == *chosen) {
        let _ = tx.send(Answer::Failed("the user's answer named something that was not offered".into()));
        return Err(ApiError::bad_request("that is not one of the choices offered"));
    }
    let r = fill(state, tab, &ask.origin, pick.as_ref().expect("checked")).await;
    let _ = tx.send(match &r {
        Ok(t) => Answer::Filled(t.clone()),
        Err(e) => Answer::Failed(e.message.clone()),
    });
    if r.is_ok() {
        tab.note_agent(ask.terminal_id.as_deref(), ask.agent.clone(), &format!("filled a saved {}", ask.kind));
    }
    r.map(Some)
}

/// What a page's key menu offers: the logins saved for its site, the addresses, how many logins
/// there are in all. `enabled: false` when filling from Chrome is off.
pub async fn menu(state: &AppState, tab: &Tab) -> Value {
    let cfg = state.config.read().browser.clone();
    let url = tab.info().url;
    let src = match source(&cfg) {
        Ok(s) => s,
        Err(e) => return json!({ "enabled": cfg.autofill == Some(true), "error": e }),
    };
    let r = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let all = logins(&src)?;
        let here: Vec<&Login> = all.iter().filter(|l| matches(&l.realm, &url)).collect();
        Ok(json!({
            "enabled": true,
            "profile": src.profile_name,
            "site": site_label(&url),
            "origin": origin_of(&url),
            "logins": here,
            "addresses": addresses(&src)?,
            "allLogins": all.len(),
        }))
    })
    .await;
    match r {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => json!({ "enabled": true, "error": e }),
        Err(_) => json!({ "enabled": true, "error": "reading Chrome's data failed" }),
    }
}

/// All saved logins whose site or username holds `q`, at most 50: for the user to fill a login
/// saved for another site (a sign-in shared by several sites).
pub async fn search(state: &AppState, q: &str) -> Result<Vec<Login>, ApiError> {
    let src = source(&state.config.read().browser).map_err(ApiError::not_configured)?;
    let q = q.trim().to_lowercase();
    let all = tokio::task::spawn_blocking(move || logins(&src)).await.map_err(|e| ApiError::internal(e.to_string()))?.map_err(ApiError::upstream)?;
    Ok(all.into_iter().filter(|l| q.is_empty() || l.site.to_lowercase().contains(&q) || l.username.to_lowercase().contains(&q)).take(50).collect())
}

/// For Settings: how many logins and addresses the profile has, and whether its passwords can be
/// read here (one is decrypted to see, and forgotten).
pub async fn summary(state: &AppState) -> Value {
    let cfg = state.config.read().browser.clone();
    let src = match source(&cfg) {
        Ok(s) => s,
        Err(e) => return json!({ "enabled": cfg.autofill == Some(true), "error": e }),
    };
    let r = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let all = logins(&src)?;
        let readable = all.first().map(|l| login_with_password(&src, &l.id).map(|_| ()));
        Ok(json!({
            "enabled": true,
            "profile": src.profile_name,
            "logins": all.len(),
            "addresses": addresses(&src)?.len(),
            "readable": readable.as_ref().map(|r| r.is_ok()),
            "error": readable.and_then(|r| r.err()),
        }))
    })
    .await;
    match r {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => json!({ "enabled": true, "error": e }),
        Err(_) => json!({ "enabled": true, "error": "reading Chrome's data failed" }),
    }
}

/// Fill `pick` into the page, if it is still at `origin` (what the user or the agent saw).
/// Answers what was filled, in words.
pub async fn fill(state: &AppState, tab: &Tab, origin: &str, pick: &Pick) -> Result<String, ApiError> {
    let src = source(&state.config.read().browser).map_err(ApiError::not_configured)?;
    let joined = |e: tokio::task::JoinError| ApiError::internal(e.to_string());
    let (result, what) = match pick {
        Pick::Login(id) => {
            let id = id.clone();
            let (login, password) = tokio::task::spawn_blocking(move || login_with_password(&src, &id)).await.map_err(joined)?.map_err(ApiError::upstream)?;
            let r = tab.fill_login(origin, &login.username, &password).await;
            drop(password);
            let who = if login.username.is_empty() { String::new() } else { format!(" ({})", login.username) };
            (r, format!("the saved login{who} for {}", login.site))
        }
        Pick::Address(id) => {
            let all = tokio::task::spawn_blocking(move || addresses(&src)).await.map_err(joined)?.map_err(ApiError::upstream)?;
            let a = all.into_iter().find(|a| a.id == *id).ok_or_else(|| ApiError::not_found("that saved address is no longer in Chrome"))?;
            (tab.fill_address(origin, &a.fields).await, format!("the saved address “{}”", a.label))
        }
    };
    let r = result.map_err(|e| ApiError::upstream(format!("the page: {e}")))?;
    match r.get("error").and_then(Value::as_str) {
        Some("origin") => Err(ApiError::conflict("the page went to another site: nothing was filled")),
        Some("none") => Err(ApiError::not_found(match pick {
            Pick::Login(_) => "no username or password field is on this page (fields inside frames are not filled)",
            Pick::Address(_) => "no address field is on this page (fields inside frames are not filled)",
        })),
        Some(e) => Err(ApiError::upstream(e.to_string())),
        None => {
            let mut into = vec![];
            for (k, name) in [("user", "username"), ("pass", "password")] {
                if let Some(l) = r.get(k).and_then(Value::as_str) {
                    into.push(format!("{name} into {l}"));
                }
            }
            if let Some(f) = r.get("filled").and_then(Value::as_array) {
                let mut words: Vec<&str> = vec![];
                for w in f.iter().filter_map(Value::as_str).map(field_words) {
                    if !words.contains(&w) {
                        words.push(w);
                    }
                }
                into.push(words.join(", "));
            }
            Ok(format!("Filled {what}: {}.", into.join("; ")))
        }
    }
}

/// An address field page.js filled, for people.
fn field_words(kind: &str) -> &'static str {
    match kind {
        "givenName" => "first name",
        "additionalName" => "middle name",
        "familyName" => "last name",
        "name" => "name",
        "email" => "email",
        "tel" => "phone",
        "organization" => "company",
        "street" => "street address",
        "line1" => "address line 1",
        "line2" => "address line 2",
        "city" => "city",
        "region" => "state or region",
        "postalCode" => "postcode",
        "country" | "countryName" => "country",
        _ => "other fields",
    }
}

/// An agent fills the page (`browser_fill`): a login saved for the page's site (`username` picks
/// one), or an address (`address`: part of its label). With `agent_autofill = "ask"` the user
/// allows it in the page and chooses which one; the call waits up to `ASK_WAIT`.
pub async fn agent_fill(state: &AppState, ctx: &McpCtx, tab: &Arc<Tab>, kind: &str, username: Option<&str>, address: Option<&str>) -> Result<String, ApiError> {
    let cfg = state.config.read().browser.clone();
    let mode = cfg.agent_autofill.unwrap_or_default();
    if mode == AgentFill::Never {
        return Err(ApiError::forbidden("the user does not let agents fill saved logins and addresses (Settings › Browser)"));
    }
    let src = source(&cfg).map_err(ApiError::not_configured)?;
    let url = tab.info().url;
    let origin = origin_of(&url).ok_or_else(|| ApiError::bad_request("the page is not a web page"))?;
    let site = site_label(&url);
    let kind: &'static str = match kind {
        "login" => "login",
        "address" => "address",
        _ => return Err(ApiError::bad_request("what must be \"login\" or \"address\"")),
    };
    let (u, a, page) = (username.map(str::to_lowercase), address.map(str::to_lowercase), url.clone());
    let choices = tokio::task::spawn_blocking(move || -> Result<Vec<Choice>, String> {
        Ok(match kind {
            "login" => logins(&src)?
                .into_iter()
                .filter(|l| matches(&l.realm, &page) && u.as_ref().is_none_or(|u| l.username.to_lowercase() == *u))
                .map(|l| Choice { label: if l.username.is_empty() { "(no username)".into() } else { l.username }, id: l.id })
                .collect(),
            _ => addresses(&src)?
                .into_iter()
                .filter(|x| a.as_ref().is_none_or(|a| x.label.to_lowercase().contains(a)))
                .map(|x| Choice { id: x.id, label: x.label })
                .collect(),
        })
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(ApiError::upstream)?;
    if choices.is_empty() {
        return Err(ApiError::not_found(match (kind, username, address) {
            ("login", Some(u), _) => format!("no login with the username {u:?} is saved for {site} in the user's Chrome"),
            ("login", None, _) => format!("no login is saved for {site} in the user's Chrome"),
            (_, _, Some(a)) => format!("no saved address of the user's Chrome matches {a:?}"),
            _ => "the user's Chrome has no saved address".into(),
        }));
    }
    let title = session_title(state, ctx.terminal_id.as_deref());
    match mode {
        AgentFill::Always => {
            if kind == "login" && choices.len() > 1 {
                let names: Vec<&str> = choices.iter().map(|c| c.label.as_str()).collect();
                return Err(ApiError::bad_request(format!("{} logins are saved for {site}: name one with `username` ({})", choices.len(), names.join(", "))));
            }
            let pick = if kind == "login" { Pick::Login(choices[0].id.clone()) } else { Pick::Address(choices[0].id.clone()) };
            let text = fill(state, tab, &origin, &pick).await?;
            tab.note_agent(ctx.terminal_id.as_deref(), title, &format!("filled a saved {kind}"));
            Ok(text)
        }
        _ => {
            let ask = FillAsk {
                id: format!("f{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
                terminal_id: ctx.terminal_id.clone(),
                agent: title.clone(),
                kind,
                site,
                choices,
                origin,
            };
            let rx = tab.begin_ask(ask.clone()).map_err(ApiError::conflict)?;
            tab.note_agent(ctx.terminal_id.as_deref(), title, &format!("asks to fill a saved {kind}"));
            super::ui_open(state, tab);
            let answer = tokio::select! {
                a = rx => a.unwrap_or(Answer::Failed("the page was closed".into())),
                _ = tokio::time::sleep(ASK_WAIT) => {
                    tab.take_ask(&ask.id);
                    return Err(ApiError::conflict("the user did not answer within 2 minutes: nothing was filled"));
                }
            };
            match answer {
                Answer::Filled(text) => Ok(text),
                Answer::Failed(e) => Err(ApiError::upstream(e)),
                Answer::Denied => Err(ApiError::forbidden(format!("the user did not allow filling a saved {kind}: do not ask again unless they say so"))),
            }
        }
    }
}
