//! Claude Code sessions of different accounts see and message each other.
//!
//! Claude Code's own messaging (`ListAgents`, `SendMessage`, `notify_when_idle`) finds the
//! other sessions of this computer in `<CLAUDE_CONFIG_DIR>/sessions/`: a record
//! (`<pid>.json`) and a key (`<pid>.<hash>.key`) per live session. The sockets are in one
//! folder for all accounts, so only that lookup keeps accounts apart. An account's
//! `sessions` therefore becomes a link to the default account's, and Claude Code does the
//! rest itself, its rules for messages between permission modes included. A link per record
//! does not work: Claude Code (2.1.346) leaves linked records out.
//!
//! The records and keys are moved by name and never opened here. Windows needs a privilege
//! to make links, so there each account's sessions keep to themselves.

use std::path::Path;

/// The folder of an account that lists its live sessions.
const SESSIONS: &str = "sessions";

/// Whether two account folders list their live sessions in one place.
#[cfg(test)]
pub fn together(a: &Path, b: &Path) -> bool {
    a == b || same(&a.join(SESSIONS), &b.join(SESSIONS))
}

fn same(a: &Path, b: &Path) -> bool {
    matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// List `account`'s live sessions with `default`'s (both are `transcript::claude_dir`s).
/// `Ok(true)` when the link was made now. A link the user made, and a folder holding
/// anything but session records, stay as they are.
#[cfg(unix)]
pub fn join(account: &Path, default: &Path) -> std::io::Result<bool> {
    use std::io::{Error, ErrorKind};
    use std::os::unix::fs::{DirBuilderExt, symlink};

    let (mine, shared) = (account.join(SESSIONS), default.join(SESSIONS));
    if account == default {
        return Ok(false);
    }
    // Workbench starts several sessions of an account at once after a restart.
    static ONE_AT_A_TIME: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock();
    let private = |d: &Path| std::fs::DirBuilder::new().recursive(true).mode(0o700).create(d);
    let had = match std::fs::symlink_metadata(&mine) {
        Ok(m) if m.is_dir() => true,
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    private(&shared)?;
    private(account)?;
    // One folder under two names (an account folder that is itself a link): a link would
    // point at itself.
    if same(account, default) || same(&mine, &shared) {
        return Ok(false);
    }
    if had && !only_records(&mine)? {
        return Ok(false);
    }
    // Sessions of the account may be running and rewrite their records at any moment, so
    // the folder is swapped for the link first, and what it held moves after.
    let tag = crate::util::random_token(6);
    let (link, old) = (account.join(format!(".{SESSIONS}-link-{tag}")), account.join(format!(".{SESSIONS}-old-{tag}")));
    symlink(&shared, &link)?;
    let swapped = (|| {
        if had {
            std::fs::rename(&mine, &old)?;
        }
        std::fs::rename(&link, &mine).inspect_err(|_| {
            if had {
                let _ = std::fs::rename(&old, &mine);
            }
        })
    })();
    if let Err(e) = swapped {
        let _ = std::fs::remove_file(&link);
        return Err(e);
    }
    if had {
        for e in std::fs::read_dir(&old)? {
            let e = e?;
            // A pid belongs to one live process, so a record of that name in the shared
            // folder is either newer (written through the link just now) or left by a
            // process that is gone.
            let to = shared.join(e.file_name());
            let newer = |a: &Path, b: &Path| Some(a.metadata().ok()?.modified().ok()? > b.metadata().ok()?.modified().ok()?);
            if newer(&to, &e.path()) == Some(true) {
                std::fs::remove_file(e.path())?;
            } else if let Err(err) = std::fs::rename(e.path(), &to) {
                return Err(Error::new(err.kind(), format!("moving a session record out of {}: {err}", old.display())));
            }
        }
        std::fs::remove_dir(&old)?;
    }
    Ok(true)
}

/// Give `account` a list of its own again, if its list is the link `join` makes. Claude Code
/// makes the folder at its next start.
#[cfg(unix)]
pub fn leave(account: &Path, default: &Path) -> std::io::Result<bool> {
    let mine = account.join(SESSIONS);
    let ours = account != default && std::fs::read_link(&mine).is_ok_and(|to| to == default.join(SESSIONS));
    if ours {
        std::fs::remove_file(&mine)?;
    }
    Ok(ours)
}

/// Whether a folder holds nothing but session records and their keys.
#[cfg(unix)]
fn only_records(dir: &Path) -> std::io::Result<bool> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        let (pid, rest) = name.split_once('.').unwrap_or((&name, ""));
        let record = !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && (rest.ends_with("json") || rest.ends_with("key") || rest.ends_with("tmp"));
        if !record || !e.file_type()?.is_file() {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(not(unix))]
pub fn join(_: &Path, _: &Path) -> std::io::Result<bool> {
    Ok(false)
}

#[cfg(not(unix))]
pub fn leave(_: &Path, _: &Path) -> std::io::Result<bool> {
    Ok(false)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    fn record(account: &Path, name: &str, text: &str) -> PathBuf {
        let dir = account.join("sessions");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
        dir.join(name)
    }

    #[test]
    fn accounts_list_their_sessions_in_one_place() {
        let t = tempfile::tempdir().unwrap();
        let (default, a, b) = (t.path().join("default"), t.path().join("a"), t.path().join("b"));
        // Accounts that never ran: the folders are made, the shared one for the user only.
        assert!(!together(&a, &default));
        assert!(join(&a, &default).unwrap());
        assert!(!join(&a, &default).unwrap(), "already joined");
        assert_eq!(std::fs::metadata(default.join("sessions")).unwrap().permissions().mode() & 0o777, 0o700);
        // An account with running sessions keeps them, keys included, with their modes.
        record(&b, "41.json", "b41");
        let key = record(&b, "41.abc.key", "secret");
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        record(&default, "7.json", "d7");
        assert!(join(&b, &default).unwrap());
        assert_eq!(names(&default.join("sessions")), ["41.abc.key", "41.json", "7.json"]);
        assert_eq!(std::fs::metadata(default.join("sessions/41.abc.key")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(names(&b), ["sessions"], "nothing is left behind");
        // A record is written and removed under the account's own path, as its session does.
        std::fs::write(b.join("sessions/41.json"), "busy").unwrap();
        assert_eq!(std::fs::read_to_string(a.join("sessions/41.json")).unwrap(), "busy");
        assert!(together(&a, &b) && together(&b, &default) && together(&default, &default));
    }

    #[test]
    fn what_is_not_a_list_of_sessions_stays() {
        let t = tempfile::tempdir().unwrap();
        let (default, a, b, c) = (t.path().join("default"), t.path().join("a"), t.path().join("b"), t.path().join("c"));
        for odd in ["notes.txt", "41.json.d", "sessions"] {
            let f = record(&a, odd, "mine");
            assert!(!join(&a, &default).unwrap(), "{odd}");
            assert_eq!(std::fs::read_to_string(&f).unwrap(), "mine");
            std::fs::remove_file(f).unwrap();
        }
        // A link of the user's own.
        std::fs::create_dir_all(&b).unwrap();
        std::fs::create_dir_all(t.path().join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(t.path().join("elsewhere"), b.join("sessions")).unwrap();
        assert!(!join(&b, &default).unwrap() && !leave(&b, &default).unwrap());
        assert_eq!(std::fs::read_link(b.join("sessions")).unwrap(), t.path().join("elsewhere"));
        // The default account, also under another name.
        record(&default, "7.json", "d7");
        std::os::unix::fs::symlink(&default, &c).unwrap();
        assert!(!join(&default, &default).unwrap() && !join(&c, &default).unwrap());
        assert_eq!(names(&default.join("sessions")), ["7.json"]);
        // The default account's list is a link to the account's: one folder already.
        let (d2, e) = (t.path().join("d2"), t.path().join("e"));
        record(&e, "9.json", "e9");
        std::fs::create_dir_all(&d2).unwrap();
        std::os::unix::fs::symlink(e.join("sessions"), d2.join("sessions")).unwrap();
        assert!(!join(&e, &d2).unwrap() && together(&e, &d2));
        assert_eq!(names(&e.join("sessions")), ["9.json"]);
    }

    #[test]
    fn an_old_record_never_replaces_a_newer_one_of_that_pid() {
        let t = tempfile::tempdir().unwrap();
        let (default, a) = (t.path().join("default"), t.path().join("a"));
        let at = |p: &Path, secs: u64| std::fs::File::options().write(true).open(p).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)).unwrap();
        at(&record(&default, "41.json", "gone"), 100);
        at(&record(&a, "41.json", "live"), 200);
        at(&record(&default, "42.json", "live"), 200);
        at(&record(&a, "42.json", "gone"), 100);
        assert!(join(&a, &default).unwrap());
        for pid in ["41.json", "42.json"] {
            assert_eq!(std::fs::read_to_string(default.join("sessions").join(pid)).unwrap(), "live", "{pid}");
        }
    }

    #[test]
    fn sessions_started_at_once_join_once() {
        let t = tempfile::tempdir().unwrap();
        let (default, a) = (t.path().join("default"), t.path().join("a"));
        for pid in 1..=40 {
            record(&a, &format!("{pid}.json"), "x");
        }
        let made: usize = std::thread::scope(|s| {
            let all: Vec<_> = (0..8).map(|_| s.spawn(|| usize::from(join(&a, &default).unwrap()))).collect();
            all.into_iter().map(|h| h.join().unwrap()).sum()
        });
        assert_eq!((made, names(&default.join("sessions")).len(), names(&a)), (1, 40, vec!["sessions".to_string()]));
    }

    #[test]
    fn an_account_can_leave_again() {
        let t = tempfile::tempdir().unwrap();
        let (default, a) = (t.path().join("default"), t.path().join("a"));
        assert!(!leave(&a, &default).unwrap());
        record(&default, "7.json", "d7");
        join(&a, &default).unwrap();
        assert!(leave(&a, &default).unwrap());
        assert!(!together(&a, &default) && !a.join("sessions").exists());
        assert_eq!(names(&default.join("sessions")), ["7.json"]);
        // A real folder is not ours to remove.
        record(&a, "41.json", "x");
        assert!(!leave(&a, &default).unwrap() && a.join("sessions/41.json").is_file());
    }
}
