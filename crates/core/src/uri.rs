//! File URI decoding shared by clipboard and folder input.

use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// Decode percent-encoded bytes in a file URI as UTF-8.
pub fn percent_decode(s: &str) -> String {
    String::from_utf8_lossy(&decode_bytes(s)).into_owned()
}

fn decode_bytes(s: &str) -> Vec<u8> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        // Two hex digits after `%`, looked at as bytes: slicing the string
        // there would split a multi-byte letter ("100%ок") and panic.
        if bytes[i] == b'%'
            && let Some(hex) = bytes.get(i + 1..i + 3)
            && let Ok(hex) = std::str::from_utf8(hex)
            && let Ok(b) = u8::from_str_radix(hex, 16)
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// A path as the path part of a `file://` address: everything but letters,
/// digits and `/-._~` becomes `%XX`.
pub fn percent_encode(path: &str) -> String {
    encode_bytes(path.as_bytes())
}

fn encode_bytes(path: &[u8]) -> String {
    let mut out = String::with_capacity(path.len());
    for &b in path {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// URI transport preserves Unix paths byte for byte, including non-UTF-8 names.
pub fn file_uri(path: &Path) -> String {
    format!("file://{}", encode_bytes(path.as_os_str().as_bytes()))
}

/// Files as a `text/uri-list`: one `file://` address per line, lines ended
/// by CR LF.
pub fn uri_list(paths: &[std::path::PathBuf]) -> String {
    paths
        .iter()
        .map(|p| format!("{}\r\n", file_uri(p)))
        .collect()
}

/// The local files of a `text/uri-list`: `file:///path` and
/// `file://localhost/path`; comments (`#`), other schemes and other hosts'
/// files are left out.
pub fn paths_of_uri_list(text: &str) -> Vec<std::path::PathBuf> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| {
            let rest = line.strip_prefix("file://")?;
            let path = rest
                .strip_prefix("localhost")
                .filter(|p| p.starts_with('/'))
                .unwrap_or(rest);
            path.starts_with('/')
                .then(|| PathBuf::from(std::ffi::OsString::from_vec(decode_bytes(path))))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::percent_decode;

    #[test]
    fn file_uris_keep_distinct_unix_names() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::PathBuf};
        let files = [
            PathBuf::from(OsStr::from_bytes(b"/legacy-\xff.txt")),
            PathBuf::from("/legacy-�.txt"),
        ];
        let uris = super::uri_list(&files);
        assert!(uris.contains("legacy-%FF.txt"));
        assert_eq!(super::paths_of_uri_list(&uris), files);
    }

    #[test]
    fn a_uri_list_and_back() {
        use std::path::PathBuf;
        let paths = [
            PathBuf::from("/home/ded/Рабочий стол/a b.txt"),
            PathBuf::from("/tmp/100%"),
        ];
        let list = super::uri_list(&paths);
        assert!(list.starts_with("file:///home/ded/%D0%A0"));
        assert!(list.ends_with("/tmp/100%25\r\n"));
        assert_eq!(super::paths_of_uri_list(&list), paths);
        assert_eq!(
            super::paths_of_uri_list(
                "# a comment\r\nfile://localhost/tmp/x\r\nfile://other.host/tmp/y\r\n\
                 https://example.org/z\r\nfile:relative\r\n\r\n"
            ),
            [PathBuf::from("/tmp/x")]
        );
    }

    #[test]
    fn file_uri_bytes() {
        assert_eq!(percent_decode("/tmp/a%20b"), "/tmp/a b");
        assert_eq!(percent_decode("%D0%9F"), "П");
        assert_eq!(percent_decode("a+b%2Fc"), "a+b/c");
        assert_eq!(percent_decode("%ZZ%2%"), "%ZZ%2%");
        assert_eq!(percent_decode("%FF"), "�");
        // A two-byte letter right after `%` or after its first digit stays
        // as it is (slicing the string there used to panic).
        assert_eq!(percent_decode("/tmp/100%ок"), "/tmp/100%ок");
        assert_eq!(percent_decode("/tmp/50%aй"), "/tmp/50%aй");
        assert_eq!(percent_decode("%1ё%D0%9F"), "%1ёП");
        assert_eq!(percent_decode("a%4"), "a%4");
        assert_eq!(percent_decode("%41"), "A");
    }
}
