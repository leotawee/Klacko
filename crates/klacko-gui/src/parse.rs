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

/// `<star>\t<folder>\t<title>` from `packs -m`: the star is `*` for the active pack. The folder
/// may hold spaces, so it is split on tabs, not whitespace. Folder and title are each capped at
/// 255 bytes.
fn parse_inst(p: &str) -> Option<(String, String)> {
    let mut fields = up_to_newline(p).splitn(3, '\t');
    let _star = fields.next()?;
    let folder = cap(fields.next()?, 255);
    if folder.is_empty() {
        return None;
    }
    let title = cap(fields.next().unwrap_or(""), 255);
    Some((folder.to_string(), title.to_string()))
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

/// Last non-blank output line, capped at 199 bytes. `klacko update` ends with the line the user
/// must read (for example a helper that still needs installing), so that is the one to show.
pub fn last_line(out: &str) -> &str {
    cap(
        out.lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or(""),
        199,
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_reads_tab_fields_and_keeps_spaces() {
        let out = "*\tmy pack\tMy Pack\n\tnk creams\t\n";
        assert_eq!(
            installed(out),
            vec![
                ("my pack".to_string(), "My Pack".to_string()),
                ("nk creams".to_string(), String::new()),
            ]
        );
    }

    #[test]
    fn installed_skips_lines_without_a_folder() {
        assert!(installed("*\t\tTitle\n").is_empty());
    }

    #[test]
    fn last_line_skips_trailing_blank_lines() {
        assert_eq!(last_line("a\nb\n\n"), "b");
        assert_eq!(last_line(""), "");
    }
}
