//! Parsers for `klacko` CLI output. Each one applies the byte caps documented on it, so the
//! same output always yields the same entries.

/// Longest prefix of `s` that is at most `max` bytes and ends on a char boundary.
pub fn cap(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Text before the first newline, without a cap.
fn up_to_newline(s: &str) -> &str {
    s.split('\n').next().unwrap_or("")
}

/// First output line, capped at 199 bytes.
pub fn first_line(out: &str) -> &str {
    cap(up_to_newline(out), 199)
}

/// `<folder> <title…>`: folder is a non-space run capped at 255 bytes, title is the rest
/// of the line after leading whitespace, capped at 255 bytes. Empty title is valid.
fn token_and_title(rest: &str) -> Option<(String, String)> {
    let rest = rest.trim_start();
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    let folder = cap(&rest[..end], 255);
    if folder.is_empty() {
        return None;
    }
    let after = rest[folder.len()..].trim_start();
    let title = cap(up_to_newline(after), 255);
    Some((folder.to_string(), title.to_string()))
}

/// One `packs` line. A leading `*` (marks the active pack) is tried first.
fn parse_inst(p: &str) -> Option<(String, String)> {
    if let Some(entry) = p.strip_prefix('*').and_then(token_and_title) {
        return Some(entry);
    }
    token_and_title(p)
}

/// Installed packs: at most 64 entries, one per line.
pub fn installed(out: &str) -> Vec<(String, String)> {
    let mut v = Vec::new();
    let mut p = out;
    while !p.is_empty() && v.len() < 64 {
        if let Some(entry) = parse_inst(p) {
            v.push(entry);
        }
        match p.find('\n') {
            Some(i) => p = &p[i + 1..],
            None => break,
        }
    }
    v
}

/// One `download --list` line: `<folder>\t<title>`. Folder and title are each capped at 63.
fn parse_online_line(p: &str) -> Option<(String, String)> {
    let t = p.find('\t')?;
    let folder = &p[..t];
    if folder.is_empty() || folder.len() > 63 {
        return None;
    }
    let rest = p[t + 1..].trim_start();
    let title = cap(up_to_newline(rest), 63);
    if title.is_empty() {
        return None;
    }
    Some((folder.to_string(), title.to_string()))
}

/// Downloadable packs: at most 32 entries, one per line.
pub fn online(out: &str) -> Vec<(String, String)> {
    let mut v = Vec::new();
    let mut p = out;
    while !p.is_empty() && v.len() < 32 {
        if let Some(entry) = parse_online_line(p) {
            v.push(entry);
        }
        match p.find('\n') {
            Some(i) => p = &p[i + 1..],
            None => break,
        }
    }
    v
}

/// Value of `key=` in `status -m` output. Only the first occurrence of the key counts,
/// and it must be followed by `=`. The value runs to the newline, capped at 255 bytes.
pub fn status_value<'a>(out: &'a str, key: &str) -> Option<&'a str> {
    let at = out.find(key)?;
    let rest = out[at + key.len()..].strip_prefix('=')?;
    Some(cap(up_to_newline(rest), 255))
}

/// Integer prefix of `s`: optional leading whitespace and sign, then digits. Garbage yields 0.
pub fn atoi(s: &str) -> i32 {
    let t = s.trim_start();
    let (neg, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let n = digits
        .bytes()
        .take_while(u8::is_ascii_digit)
        .fold(0i64, |acc, b| {
            acc.saturating_mul(10).saturating_add(i64::from(b - b'0'))
        });
    let v = if neg { -n } else { n };
    i32::try_from(v).unwrap_or(if v < 0 { i32::MIN } else { i32::MAX })
}

/// Version after the first `newest=` in `update --check` output, capped at 63 bytes.
/// Empty when absent.
pub fn newest_from(out: &str) -> &str {
    match out.find("newest=") {
        Some(at) => cap(up_to_newline(&out[at + "newest=".len()..]), 63),
        None => "",
    }
}
