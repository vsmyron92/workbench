//! Finding Chrome and its profiles on this computer, copying a profile's sign-ins, and starting
//! the headless browser on a pipe.
//!
//! **Sign-ins.** Chrome refuses remote control of its default user data folder (Chrome 136 and
//! later), and the user's Chrome usually has it open anyway. With `signins = "chrome"`, each
//! start copies what keeps the user signed in (cookies, local storage, IndexedDB) from the chosen
//! profile into a folder of Workbench's own (`data_dir/browser/chrome-copy`), and the copy is
//! deleted when the browser stops. On Linux the cookies are encrypted with a key from the
//! desktop's keyring, which the same Chrome program started by the same user reads again; with
//! the wrong password store it loads none of them, which `launch` reports.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

/// A Chromium browser installed here, with the folder its profiles live in.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    /// Display name: "Google Chrome", "Chromium"…
    pub name: &'static str,
    pub program: PathBuf,
    /// The user data folder, when it exists (the browser has been used here).
    pub user_data: Option<PathBuf>,
}

/// A profile of the user's browser, from its `Local State`.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    /// The folder name: `Default`, `Profile 1`.
    pub dir: String,
    /// The name the user gave it.
    pub name: String,
    /// Whether it is signed in to an account (the account is not named).
    pub signed_in: bool,
}

struct Candidate {
    name: &'static str,
    programs: &'static [&'static str],
    /// The user data folder under the platform's config folder.
    user_data: &'static str,
}

#[cfg(target_os = "macos")]
const CANDIDATES: &[Candidate] = &[
    Candidate { name: "Google Chrome", programs: &["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"], user_data: "Google/Chrome" },
    Candidate { name: "Chromium", programs: &["/Applications/Chromium.app/Contents/MacOS/Chromium"], user_data: "Chromium" },
    Candidate { name: "Brave", programs: &["/Applications/Brave Browser.app/Contents/MacOS/Brave Browser"], user_data: "BraveSoftware/Brave-Browser" },
    Candidate { name: "Microsoft Edge", programs: &["/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"], user_data: "Microsoft Edge" },
];

#[cfg(not(target_os = "macos"))]
const CANDIDATES: &[Candidate] = &[
    Candidate { name: "Google Chrome", programs: &["google-chrome", "google-chrome-stable", "/opt/google/chrome/chrome"], user_data: "google-chrome" },
    Candidate { name: "Chromium", programs: &["chromium", "chromium-browser"], user_data: "chromium" },
    Candidate { name: "Brave", programs: &["brave-browser", "brave"], user_data: "BraveSoftware/Brave-Browser" },
    Candidate { name: "Microsoft Edge", programs: &["microsoft-edge", "microsoft-edge-stable"], user_data: "microsoft-edge" },
];

fn config_home() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        dirs::home_dir().map(|h| h.join("Library/Application Support"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        dirs::config_dir()
    }
}

fn find_program(names: &[&str]) -> Option<PathBuf> {
    names.iter().find_map(|n| {
        let p = Path::new(n);
        if p.is_absolute() { p.is_file().then(|| p.to_path_buf()) } else { crate::util::os::exe::which(n) }
    })
}

/// The Chromium browsers installed here, Google Chrome first.
pub fn installed() -> Vec<Installed> {
    let home = config_home();
    CANDIDATES
        .iter()
        .filter_map(|c| {
            let program = find_program(c.programs)?;
            let user_data = home.as_ref().map(|h| h.join(c.user_data)).filter(|d| d.join("Local State").is_file());
            Some(Installed { name: c.name, program, user_data })
        })
        .collect()
}

/// The profiles listed in a user data folder's `Local State`, and the one used last.
pub fn profiles(user_data: &Path) -> (Vec<Profile>, Option<String>) {
    let Some(state) = std::fs::read(user_data.join("Local State")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
        return (vec![], None);
    };
    profiles_of(&state, |dir| user_data.join(dir).is_dir())
}

pub fn profiles_of(state: &Value, exists: impl Fn(&str) -> bool) -> (Vec<Profile>, Option<String>) {
    let mut list: Vec<Profile> = state
        .pointer("/profile/info_cache")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter(|(dir, _)| valid_profile_dir(dir) && exists(dir))
                .map(|(dir, v)| Profile {
                    dir: dir.clone(),
                    name: v.get("name").and_then(Value::as_str).unwrap_or(dir).to_string(),
                    signed_in: v.get("user_name").and_then(Value::as_str).is_some_and(|u| !u.is_empty()),
                })
                .collect()
        })
        .unwrap_or_default();
    list.sort_by(|a, b| (a.dir != "Default", &a.dir).cmp(&(b.dir != "Default", &b.dir)));
    let last = state.pointer("/profile/last_used").and_then(Value::as_str).filter(|d| list.iter().any(|p| p.dir == *d)).map(str::to_string);
    (list, last)
}

/// A profile folder name as Chrome makes them (`Default`, `Profile 3`, `Guest Profile`): one
/// plain name, never a path.
pub fn valid_profile_dir(dir: &str) -> bool {
    !dir.is_empty()
        && dir.len() <= 64
        && dir != "."
        && dir != ".."
        && dir.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '-' || c == '_')
}

/// What a copy of a profile takes: the files that keep the user signed in to sites. Passwords,
/// history, autofill and extensions stay behind.
const COPY_FILES: &[&str] = &["Cookies", "Cookies-journal", "Network/Cookies", "Network/Cookies-journal", "Preferences"];
const COPY_DIRS: &[&str] = &["Local Storage", "IndexedDB"];
/// IndexedDB beyond this is left out (some sites keep whole offline caches there).
const MAX_INDEXEDDB: u64 = 256 * 1024 * 1024;

/// What `copy_profile` did.
#[derive(Debug, Default)]
pub struct Copied {
    /// The source had a cookie store of some size, so a browser that loads no cookie from the
    /// copy could not decrypt them.
    pub cookie_bytes: u64,
    /// What was left out, for the status.
    pub skipped: Vec<String>,
}

/// Copy the sign-ins of `user_data/<profile>` into `dest` (a fresh folder) as its `Default`
/// profile, with the `Local State` the encryption settings live in.
pub fn copy_profile(user_data: &Path, profile: &str, dest: &Path) -> std::io::Result<Copied> {
    if !valid_profile_dir(profile) {
        return Err(std::io::Error::other(format!("{profile:?} is not a profile folder name")));
    }
    let src = user_data.join(profile);
    if !src.is_dir() {
        return Err(std::io::Error::other(format!("there is no profile {profile:?} in {}", user_data.display())));
    }
    let _ = std::fs::remove_dir_all(dest);
    crate::util::os::perm::create_dir_private(dest)?;
    let to = dest.join("Default");
    std::fs::create_dir_all(&to)?;
    std::fs::copy(user_data.join("Local State"), dest.join("Local State"))?;
    let mut copied = Copied::default();
    for f in COPY_FILES {
        let from = src.join(f);
        if from.is_file() {
            if let Some(parent) = Path::new(f).parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(to.join(parent))?;
            }
            let n = std::fs::copy(&from, to.join(f))?;
            if f.ends_with("Cookies") {
                copied.cookie_bytes += n;
            }
        }
    }
    for d in COPY_DIRS {
        let from = src.join(d);
        if !from.is_dir() {
            continue;
        }
        if *d == "IndexedDB" {
            let size = dir_size(&from);
            if size > MAX_INDEXEDDB {
                copied.skipped.push(format!("IndexedDB ({} MB)", size / (1024 * 1024)));
                continue;
            }
        }
        copy_dir(&from, &to.join(d))?;
    }
    Ok(copied)
}

fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(e.path());
            } else if ft.is_file() {
                total += e.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    total
}

/// Copy plain files and folders; links and the stores' lock files are left behind.
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)?.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name();
        if name == "LOCK" {
            continue;
        }
        if ft.is_dir() {
            copy_dir(&e.path(), &to.join(&name))?;
        } else if ft.is_file() {
            // A store being written can lose a file between the listing and the copy.
            match std::fs::copy(e.path(), to.join(&name)) {
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
    }
    Ok(())
}

/// The arguments the browser starts with (besides the pipe itself).
pub fn args(user_data: &Path, password_store: Option<&str>) -> Vec<String> {
    let mut a = vec![
        "--headless".to_string(),
        "--remote-debugging-pipe".to_string(),
        format!("--user-data-dir={}", user_data.display()),
        "--profile-directory=Default".to_string(),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--disable-sync".to_string(),
        "--mute-audio".to_string(),
        "--window-size=1280,800".to_string(),
        "--disable-features=Translate,MediaRouter".to_string(),
    ];
    if let Some(store) = password_store {
        a.push(format!("--password-store={store}"));
    }
    a.push("about:blank".to_string());
    a
}

/// Password stores Chrome knows on Linux.
pub const PASSWORD_STORES: &[&str] = &["basic", "gnome-libsecret", "kwallet", "kwallet5", "kwallet6"];

/// A running browser process and the two ends of its pipe.
#[cfg(unix)]
pub struct Launched {
    pub child: tokio::process::Child,
    pub group: crate::util::os::proc::ProcGroup,
    pub read: tokio::net::unix::pipe::Receiver,
    pub write: tokio::net::unix::pipe::Sender,
}

/// Start `program` with `args` and the DevTools pipe on fds 3 (Chrome reads) and 4 (Chrome
/// writes). Its output goes to `log`.
#[cfg(unix)]
pub fn spawn(program: &Path, args: &[String], log: &Path) -> std::io::Result<Launched> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::process::Stdio;

    fn pipe() -> std::io::Result<(OwnedFd, OwnedFd)> {
        let mut fds = [0; 2];
        // SAFETY: pipe2 fills two new descriptors, which become owned here.
        if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
    }
    let (chrome_reads, we_write) = pipe()?;
    let (we_read, chrome_writes) = pipe()?;
    let (r, w) = (chrome_reads.as_raw_fd(), chrome_writes.as_raw_fd());

    let log = crate::util::os::perm::open_new(log, 0o600, true).or_else(|_| {
        let _ = std::fs::remove_file(log);
        crate::util::os::perm::open_new(log, 0o600, true)
    })?;
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::from(log)).kill_on_drop(true);
    crate::util::proc::clean_env(&mut cmd);
    // Workbench's own variables are not the browser's business.
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("WORKBENCH_") {
            cmd.env_remove(&k);
        }
    }
    crate::util::os::proc::ProcGroup::prepare(&mut cmd);
    crate::util::os::proc::ProcGroup::prepare_dies_with_parent(&mut cmd);
    // SAFETY: fcntl and dup2 are async-signal-safe. The pipe ends are first moved above 10, so
    // putting them on 3 and 4 cannot overwrite one with the other; dup2 clears close-on-exec on
    // the copies, which Chrome then inherits.
    unsafe {
        cmd.pre_exec(move || {
            let a = libc::fcntl(r, libc::F_DUPFD_CLOEXEC, 10);
            let b = libc::fcntl(w, libc::F_DUPFD_CLOEXEC, 10);
            if a < 0 || b < 0 || libc::dup2(a, 3) < 0 || libc::dup2(b, 4) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = cmd.spawn()?;
    let group = crate::util::os::proc::ProcGroup::attach(&child);
    drop(chrome_reads);
    drop(chrome_writes);
    Ok(Launched {
        child,
        group,
        read: tokio::net::unix::pipe::Receiver::from_owned_fd(we_read)?,
        write: tokio::net::unix::pipe::Sender::from_owned_fd(we_write)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn profiles_come_from_local_state_default_first() {
        let state = json!({ "profile": {
            "last_used": "Profile 1",
            "info_cache": {
                "Profile 1": { "name": "Work", "user_name": "someone@example.com" },
                "Default": { "name": "Me", "user_name": "" },
                "../etc": { "name": "bad" },
                "Gone": { "name": "Gone" },
            }
        }});
        let (list, last) = profiles_of(&state, |d| d != "Gone");
        assert_eq!(
            list,
            vec![
                Profile { dir: "Default".into(), name: "Me".into(), signed_in: false },
                Profile { dir: "Profile 1".into(), name: "Work".into(), signed_in: true },
            ]
        );
        assert_eq!(last.as_deref(), Some("Profile 1"));
        assert_eq!(profiles_of(&json!({}), |_| true), (vec![], None));
    }

    #[test]
    fn profile_dirs_are_plain_names() {
        for ok in ["Default", "Profile 1", "Guest Profile", "System_Profile"] {
            assert!(valid_profile_dir(ok), "{ok}");
        }
        for bad in ["", ".", "..", "../x", "a/b", "a\\b", "C:"] {
            assert!(!valid_profile_dir(bad), "{bad}");
        }
    }

    /// The copy takes the cookie stores, local storage and a small IndexedDB, leaves passwords,
    /// history and lock files behind, and replaces an earlier copy.
    #[test]
    fn a_profile_copy_takes_the_sign_ins_only() {
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path();
        let ud = tmp.join("ud");
        let p = ud.join("Profile 1");
        std::fs::create_dir_all(p.join("Local Storage/leveldb")).unwrap();
        std::fs::create_dir_all(p.join("IndexedDB/https_x_0.indexeddb.leveldb")).unwrap();
        std::fs::create_dir_all(p.join("Network")).unwrap();
        std::fs::write(ud.join("Local State"), "{}").unwrap();
        std::fs::write(p.join("Cookies"), vec![1u8; 4096]).unwrap();
        std::fs::write(p.join("Network/Cookies"), vec![1u8; 100]).unwrap();
        std::fs::write(p.join("Login Data"), "secret").unwrap();
        std::fs::write(p.join("History"), "h").unwrap();
        std::fs::write(p.join("Local Storage/leveldb/000003.log"), "ls").unwrap();
        std::fs::write(p.join("Local Storage/leveldb/LOCK"), "").unwrap();
        std::fs::write(p.join("IndexedDB/https_x_0.indexeddb.leveldb/000001.log"), "idb").unwrap();

        let dest = tmp.join("copy");
        std::fs::create_dir_all(dest.join("Default")).unwrap();
        std::fs::write(dest.join("Default/stale"), "old").unwrap();
        let c = copy_profile(&ud, "Profile 1", &dest).unwrap();
        assert_eq!(c.cookie_bytes, 4196);
        assert!(c.skipped.is_empty());
        let d = dest.join("Default");
        assert!(dest.join("Local State").is_file());
        assert!(d.join("Cookies").is_file() && d.join("Network/Cookies").is_file());
        assert!(d.join("Local Storage/leveldb/000003.log").is_file());
        assert!(d.join("IndexedDB/https_x_0.indexeddb.leveldb/000001.log").is_file());
        assert!(!d.join("Local Storage/leveldb/LOCK").exists());
        assert!(!d.join("Login Data").exists() && !d.join("History").exists() && !d.join("stale").exists());

        assert!(copy_profile(&ud, "../ud", &dest).is_err());
        assert!(copy_profile(&ud, "Profile 9", &dest).is_err());
    }

    #[test]
    fn the_browser_starts_headless_on_the_pipe_with_its_own_folder() {
        let a = args(Path::new("/data/browser/own"), Some("gnome-libsecret"));
        for want in ["--headless", "--remote-debugging-pipe", "--user-data-dir=/data/browser/own", "--password-store=gnome-libsecret"] {
            assert!(a.iter().any(|x| x == want), "{want} in {a:?}");
        }
        assert!(!a.iter().any(|x| x.starts_with("--remote-debugging-port")));
        assert!(!args(Path::new("/x"), None).iter().any(|x| x.starts_with("--password-store")));
    }
}
