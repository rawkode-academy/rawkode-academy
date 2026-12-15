//! Safe file names for files Dern writes.
//!
//! An attachment's stored name comes from whoever wrote the item, who may be
//! another member of a shared vault. It is used as a file name only after
//! stripping every path component, characters Windows forbids, leading dots
//! and trailing dots or spaces, and after renaming Windows device names.

/// The name used when nothing safe is left.
pub const FALLBACK_FILE_NAME: &str = "attachment";

/// The longest name kept, in characters.
pub const MAX_FILE_NAME_CHARS: usize = 200;

/// A single, safe file name for an attachment stored as `stored`.
#[must_use]
pub fn attachment_file_name(stored: &str) -> String {
    let last_component = stored.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = last_component
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*'))
        .take(MAX_FILE_NAME_CHARS)
        .collect();
    let trimmed = cleaned
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' '])
        .trim();
    if trimmed.is_empty() {
        FALLBACK_FILE_NAME.to_owned()
    } else if is_windows_device_name(trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

/// Whether Windows treats `file_name` as a device such as `NUL` or `COM1`,
/// whatever its case and with or without an extension.
#[must_use]
pub fn is_windows_device_name(file_name: &str) -> bool {
    let stem = file_name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    match stem.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        _ => stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|number| {
                let mut digits = number.chars();
                matches!(
                    (digits.next(), digits.next()),
                    (Some('0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None)
                )
            }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from the desktop backend's tests.
    #[test]
    fn attachment_file_name_keeps_one_safe_component() {
        assert_eq!(attachment_file_name("cert.pub"), "cert.pub");
        assert_eq!(
            attachment_file_name("../home/victim/.ssh/authorized_keys"),
            "authorized_keys"
        );
        assert_eq!(
            attachment_file_name("..\\..\\AppData\\evil.bat"),
            "evil.bat"
        );
        assert_eq!(attachment_file_name("/etc/passwd"), "passwd");
        assert_eq!(attachment_file_name(".bashrc"), "bashrc");
        assert_eq!(attachment_file_name(".."), "attachment");
        assert_eq!(attachment_file_name("dir/"), "attachment");
        assert_eq!(attachment_file_name("C:evil\u{0}.txt"), "Cevil.txt");
        assert_eq!(attachment_file_name("a<b>c:d\"e|f?g*h.txt"), "abcdefgh.txt");
    }

    #[test]
    fn attachment_file_name_never_names_a_windows_device() {
        assert_eq!(attachment_file_name("CON"), "_CON");
        assert_eq!(attachment_file_name("nul.txt"), "_nul.txt");
        assert_eq!(attachment_file_name("Aux.tar.gz"), "_Aux.tar.gz");
        assert_eq!(attachment_file_name("com1.log"), "_com1.log");
        assert_eq!(attachment_file_name("LPT9"), "_LPT9");
        assert_eq!(attachment_file_name("COM\u{b9}.txt"), "_COM\u{b9}.txt");
        assert_eq!(attachment_file_name("CONOUT$"), "_CONOUT$");
        assert_eq!(attachment_file_name("PRN .txt"), "_PRN .txt");
        assert_eq!(attachment_file_name("console.txt"), "console.txt");
        assert_eq!(attachment_file_name("com10.txt"), "com10.txt");
        assert_eq!(attachment_file_name("COM"), "COM");
        assert_eq!(attachment_file_name("nulls.csv"), "nulls.csv");
        assert_eq!(attachment_file_name("\u{e9}\u{e9}.txt"), "\u{e9}\u{e9}.txt");
    }

    #[test]
    fn attachment_file_name_drops_trailing_dots_and_spaces() {
        assert_eq!(attachment_file_name("report.pdf. . "), "report.pdf");
        assert_eq!(attachment_file_name("notes..."), "notes");
        assert_eq!(attachment_file_name(". . ."), "attachment");
        assert_eq!(attachment_file_name("nul. "), "_nul");
    }

    #[test]
    fn blank_and_long_names_are_handled() {
        assert_eq!(attachment_file_name("   "), "attachment");
        let long = "a".repeat(500);
        assert_eq!(
            attachment_file_name(&long).chars().count(),
            MAX_FILE_NAME_CHARS
        );
        assert!(!is_windows_device_name("COM10"));
        assert!(!is_windows_device_name("console.txt"));
    }
}
