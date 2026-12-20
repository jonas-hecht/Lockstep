//! File name rules and ignored local files, see docs/protocol.md.

pub fn is_valid_file_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 200 {
        return false;
    }
    if name == "." || name == ".." || name.starts_with('.') {
        return false;
    }
    if name.ends_with('~') || name.ends_with(' ') || name.ends_with('.') {
        return false;
    }
    !name.chars().any(|c| c == '/' || c == '\\' || (c as u32) < 0x20 || c as u32 == 0x7f)
}

/// Local files that are never synced (temp files of editors, KeePassXC save files, …).
pub fn is_ignored(name: &str) -> bool {
    if !is_valid_file_name(name) {
        return true;
    }
    let lower = name.to_lowercase();
    if [".tmp", ".part", ".swp", ".lock"].iter().any(|s| lower.ends_with(s)) {
        return true;
    }
    // Qt QSaveFile temp files: "Passwords.kdbx.AbC123"
    if let Some(idx) = lower.rfind(".kdbx.") {
        let suffix = &name[idx + 6..];
        if suffix.len() == 6 && suffix.chars().all(|c| c.is_ascii_alphanumeric()) {
            return true;
        }
    }
    false
}

/// `<stem> (conflict <device> <YYYY-MM-DD HHMMSS>)<ext>`
pub fn conflict_name(name: &str, device: &str, time: chrono::DateTime<chrono::Local>) -> String {
    let device: String = device.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    let stamp = time.format("%Y-%m-%d %H%M%S");
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    format!("{stem} (conflict {device} {stamp}){ext}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        for ok in ["Passwords.kdbx", "a", "Über Datei (1).txt"] {
            assert!(is_valid_file_name(ok), "{ok}");
        }
        for bad in ["", ".", "..", ".hidden", "a/b", "a\\b", "tab\there", "end~", "end.", "end "] {
            assert!(!is_valid_file_name(bad), "{bad}");
        }
    }

    #[test]
    fn ignored() {
        assert!(is_ignored("Passwords.kdbx.aB3xYz"));
        assert!(is_ignored(".Passwords.kdbx"));
        assert!(is_ignored("x.tmp"));
        assert!(!is_ignored("Passwords.kdbx"));
        assert!(!is_ignored("Passwords.kdbx.backup1"));
    }

    #[test]
    fn conflict_names() {
        use chrono::TimeZone;
        let t = chrono::Local.with_ymd_and_hms(2026, 12, 20, 9, 5, 7).unwrap();
        assert_eq!(conflict_name("Passwords.kdbx", "my laptop", t), "Passwords (conflict my-laptop 2026-12-20 090507).kdbx");
        assert_eq!(conflict_name("README", "pc", t), "README (conflict pc 2026-12-20 090507)");
    }
}
