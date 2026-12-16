//! Keys an agent names (`Enter`, `Control+A`, `Shift+Tab`) as the DevTools key events need them:
//! the DOM `key` and `code`, the Windows virtual key code Chrome's editing commands go by, and the
//! text a printable key types.

pub const ALT: u32 = 1;
pub const CTRL: u32 = 2;
pub const META: u32 = 4;
pub const SHIFT: u32 = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    pub key: String,
    pub code: String,
    pub key_code: u32,
    pub text: Option<String>,
}

fn named(name: &str) -> Option<(&'static str, &'static str, u32, Option<&'static str>)> {
    let lower = name.to_ascii_lowercase();
    Some(match lower.as_str() {
        "enter" | "return" => ("Enter", "Enter", 13, Some("\r")),
        "tab" => ("Tab", "Tab", 9, None),
        "escape" | "esc" => ("Escape", "Escape", 27, None),
        "backspace" => ("Backspace", "Backspace", 8, None),
        "delete" | "del" => ("Delete", "Delete", 46, None),
        "space" | " " => (" ", "Space", 32, Some(" ")),
        "arrowup" | "up" => ("ArrowUp", "ArrowUp", 38, None),
        "arrowdown" | "down" => ("ArrowDown", "ArrowDown", 40, None),
        "arrowleft" | "left" => ("ArrowLeft", "ArrowLeft", 37, None),
        "arrowright" | "right" => ("ArrowRight", "ArrowRight", 39, None),
        "home" => ("Home", "Home", 36, None),
        "end" => ("End", "End", 35, None),
        "pageup" => ("PageUp", "PageUp", 33, None),
        "pagedown" => ("PageDown", "PageDown", 34, None),
        "insert" => ("Insert", "Insert", 45, None),
        "f1" => ("F1", "F1", 112, None),
        "f2" => ("F2", "F2", 113, None),
        "f3" => ("F3", "F3", 114, None),
        "f4" => ("F4", "F4", 115, None),
        "f5" => ("F5", "F5", 116, None),
        "f6" => ("F6", "F6", 117, None),
        "f7" => ("F7", "F7", 118, None),
        "f8" => ("F8", "F8", 119, None),
        "f9" => ("F9", "F9", 120, None),
        "f10" => ("F10", "F10", 121, None),
        "f11" => ("F11", "F11", 122, None),
        "f12" => ("F12", "F12", 123, None),
        _ => return None,
    })
}

/// The key `name`: a named key or one character.
pub fn key(name: &str, shift: bool) -> Result<Key, String> {
    if let Some((key, code, key_code, text)) = named(name) {
        return Ok(Key { key: key.into(), code: code.into(), key_code, text: text.map(str::to_string) });
    }
    let mut chars = name.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return Err(format!("unknown key {name:?}: use a name such as Enter, Tab, Escape, Backspace, ArrowDown, PageDown, F5, or one character"));
    };
    let (code, key_code) = if c.is_ascii_alphabetic() {
        (format!("Key{}", c.to_ascii_uppercase()), c.to_ascii_uppercase() as u32)
    } else if c.is_ascii_digit() {
        (format!("Digit{c}"), c as u32)
    } else {
        let (code, vk) = match c {
            '-' | '_' => ("Minus", 189),
            '=' | '+' => ("Equal", 187),
            '[' | '{' => ("BracketLeft", 219),
            ']' | '}' => ("BracketRight", 221),
            '\\' | '|' => ("Backslash", 220),
            ';' | ':' => ("Semicolon", 186),
            '\'' | '"' => ("Quote", 222),
            ',' | '<' => ("Comma", 188),
            '.' | '>' => ("Period", 190),
            '/' | '?' => ("Slash", 191),
            '`' | '~' => ("Backquote", 192),
            _ => ("", 0),
        };
        (code.to_string(), vk)
    };
    let typed = if shift && c.is_ascii_alphabetic() { c.to_ascii_uppercase() } else { c };
    Ok(Key { key: typed.to_string(), code, key_code, text: Some(typed.to_string()) })
}

/// `Control+Shift+K`, `Meta+A`, `Enter`: the key and the modifier bits.
pub fn parse_combo(combo: &str) -> Result<(Key, u32), String> {
    let combo = combo.trim();
    if combo.is_empty() {
        return Err("no key named".into());
    }
    // "+" alone, or ending in "++", is the plus key.
    let (mods_part, last) = match combo.strip_suffix("++") {
        Some(rest) => (rest, "+"),
        None if combo == "+" => ("", "+"),
        None => match combo.rsplit_once('+') {
            Some((m, k)) => (m, k),
            None => ("", combo),
        },
    };
    let mut mods = 0;
    for m in mods_part.split('+').filter(|m| !m.is_empty()) {
        mods |= match m.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" => CTRL,
            "shift" => SHIFT,
            "alt" | "option" => ALT,
            "meta" | "cmd" | "command" | "super" => META,
            other => return Err(format!("unknown modifier {other:?}: use Control, Shift, Alt or Meta")),
        };
    }
    Ok((key(last, mods & SHIFT != 0)?, mods))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combos_parse() {
        let (k, m) = parse_combo("Enter").unwrap();
        assert_eq!((k.key.as_str(), k.key_code, k.text.as_deref(), m), ("Enter", 13, Some("\r"), 0));
        let (k, m) = parse_combo("Control+a").unwrap();
        assert_eq!((k.key.as_str(), k.code.as_str(), k.key_code, m), ("a", "KeyA", 65, CTRL));
        let (k, m) = parse_combo("ctrl+shift+k").unwrap();
        assert_eq!((k.key.as_str(), m), ("K", CTRL | SHIFT));
        let (k, m) = parse_combo("Shift+Tab").unwrap();
        assert_eq!((k.key.as_str(), m), ("Tab", SHIFT));
        let (k, _) = parse_combo("Control++").unwrap();
        assert_eq!(k.key, "+");
        assert_eq!(parse_combo("PageDown").unwrap().0.key_code, 34);
        assert_eq!(parse_combo("7").unwrap().0.code, "Digit7");
        assert!(parse_combo("Hyper+x").is_err());
        assert!(parse_combo("Bogus").is_err());
        assert!(parse_combo("").is_err());
    }
}
