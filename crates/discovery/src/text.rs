//! Text rules shared by the analyzers. They follow CPython, because the
//! reference engine's output (line counts, docstrings, string values) does.

/// What `open(path, encoding="utf-8").read()` returns: universal newlines.
pub fn universal_newlines(text: &str) -> String {
    if !text.contains('\r') {
        return text.to_owned();
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn is_line_boundary(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// `len(text.splitlines())`.
pub fn line_count(text: &str) -> usize {
    let mut count = 0;
    let mut pending = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if is_line_boundary(c) {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            count += 1;
            pending = false;
        } else {
            pending = true;
        }
    }
    count + usize::from(pending)
}

/// A decoded Python string literal.
pub struct PyLiteral {
    pub bytes: bool,
    pub formatted: bool,
    pub value: String,
}

/// Decodes one string token (prefix, quotes and body) the way CPython does.
pub fn py_literal(token: &str) -> Option<PyLiteral> {
    let quote_at = token.find(['"', '\''])?;
    let prefix = token[..quote_at].to_ascii_lowercase();
    let rest = &token[quote_at..];
    let quote = &rest[..1];
    let triple = quote.repeat(3);
    let body = if rest.len() >= 6 && rest.starts_with(&triple) && rest.ends_with(&triple) {
        &rest[3..rest.len() - 3]
    } else if rest.len() >= 2 && rest.ends_with(quote) {
        &rest[1..rest.len() - 1]
    } else {
        return None;
    };
    let bytes = prefix.contains('b');
    let value = if prefix.contains('r') { body.to_owned() } else { unescape(body, bytes) };
    Some(PyLiteral { bytes, formatted: prefix.contains('f') || prefix.contains('t'), value })
}

fn unescape(body: &str, bytes: bool) -> String {
    let chars: Vec<char> = body.chars().collect();
    let mut out = String::with_capacity(body.len());
    let mut i = 0;
    let hex = |from: usize, len: usize| -> Option<char> {
        let digits: String = chars.get(from..from + len)?.iter().collect();
        char::from_u32(u32::from_str_radix(&digits, 16).ok()?)
    };
    while i < chars.len() {
        let c = chars[i];
        if c != '\\' || i + 1 >= chars.len() {
            out.push(c);
            i += 1;
            continue;
        }
        let next = chars[i + 1];
        i += 2;
        match next {
            '\n' => {}
            '\\' | '\'' | '"' => out.push(next),
            'a' => out.push('\x07'),
            'b' => out.push('\x08'),
            'f' => out.push('\x0c'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'v' => out.push('\x0b'),
            '0'..='7' => {
                let mut value = next.to_digit(8).unwrap_or(0);
                let mut used = 1;
                while used < 3 && i < chars.len() && chars[i].is_digit(8) {
                    value = value * 8 + chars[i].to_digit(8).unwrap_or(0);
                    i += 1;
                    used += 1;
                }
                out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
            }
            'x' => match hex(i, 2) {
                Some(ch) => {
                    out.push(ch);
                    i += 2;
                }
                None => out.push_str("\\x"),
            },
            'u' if !bytes => match hex(i, 4) {
                Some(ch) => {
                    out.push(ch);
                    i += 4;
                }
                None => out.push_str("\\u"),
            },
            'U' if !bytes => match hex(i, 8) {
                Some(ch) => {
                    out.push(ch);
                    i += 8;
                }
                None => out.push_str("\\U"),
            },
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    out
}

fn expand_tabs(line: &str) -> String {
    let mut out = String::new();
    let mut column = 0;
    for c in line.chars() {
        if c == '\t' {
            let pad = 8 - column % 8;
            out.extend(std::iter::repeat_n(' ', pad));
            column += pad;
        } else {
            out.push(c);
            column += 1;
        }
    }
    out
}

fn py_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// `str.strip()`.
pub fn py_strip(text: &str) -> &str {
    text.trim_matches(py_space)
}

/// `str.rstrip()`.
pub fn py_strip_end(text: &str) -> &str {
    text.trim_end_matches(py_space)
}

/// `inspect.cleandoc(doc).strip().split("\n", 1)[0]`.
pub fn doc_first_line(doc: &str) -> String {
    let mut lines: Vec<String> = doc.split('\n').map(expand_tabs).collect();
    let margin = lines
        .iter()
        .skip(1)
        .filter_map(|line| {
            let content = line.trim_start_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c));
            (!content.is_empty()).then(|| line.chars().count() - content.chars().count())
        })
        .min();
    if let Some(first) = lines.first_mut() {
        *first = first.trim_start_matches(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)).to_owned();
    }
    if let Some(margin) = margin {
        for line in lines.iter_mut().skip(1) {
            *line = line.chars().skip(margin).collect();
        }
    }
    let cleaned = lines.join("\n");
    py_strip(&cleaned).split('\n').next().unwrap_or("").to_owned()
}

fn py_printable(c: char) -> bool {
    // Close to str.isprintable(): controls, separators other than the ASCII
    // space, format characters and surrogates are not printable.
    if c == ' ' {
        return true;
    }
    if c.is_control() || c.is_whitespace() {
        return false;
    }
    !matches!(
        c,
        '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{180e}'
            | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
            | '\u{e000}'..='\u{f8ff}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}'
    )
}

fn unicode_escape(c: char, out: &mut String) {
    match c {
        '\\' => out.push_str("\\\\"),
        '\t' => out.push_str("\\t"),
        '\n' => out.push_str("\\n"),
        '\r' => out.push_str("\\r"),
        c if (c as u32) < 0x100 => out.push_str(&format!("\\x{:02x}", c as u32)),
        c if (c as u32) < 0x10000 => out.push_str(&format!("\\u{:04x}", c as u32)),
        c => out.push_str(&format!("\\U{:08x}", c as u32)),
    }
}

/// `repr(str)`.
pub fn py_repr(value: &str) -> String {
    let quote = if value.contains('\'') && !value.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(value.len() + 2);
    out.push(quote);
    for c in value.chars() {
        if c == quote {
            out.push('\\');
            out.push(c);
        } else if c == '\\' || !py_printable(c) {
            unicode_escape(c, &mut out);
        } else {
            out.push(c);
        }
    }
    out.push(quote);
    out
}

/// `repr(bytes)`, given one char per byte.
pub fn py_repr_bytes(value: &str) -> String {
    let quote = if value.contains('\'') && !value.contains('"') { '"' } else { '\'' };
    let mut out = String::from("b");
    out.push(quote);
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            ' '..='~' => out.push(c),
            c => out.push_str(&format!("\\x{:02x}", (c as u32) & 0xff)),
        }
    }
    out.push(quote);
    out
}

/// `repr(float)`.
pub fn py_repr_float(value: f64) -> String {
    if value.is_infinite() {
        return "1e309".to_owned();
    }
    let scientific = format!("{value:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    if (-4..16).contains(&exponent) {
        let point = exponent + 1;
        if point <= 0 {
            format!("0.{}{digits}", "0".repeat(point.unsigned_abs() as usize))
        } else if point as usize >= digits.len() {
            format!("{digits}{}.0", "0".repeat(point as usize - digits.len()))
        } else {
            format!("{}.{}", &digits[..point as usize], &digits[point as usize..])
        }
    } else {
        let sign = if exponent < 0 { '-' } else { '+' };
        format!("{mantissa}e{sign}{:02}", exponent.abs())
    }
}

/// A numeric literal as `repr` prints its value; the source text when unsure.
pub fn py_repr_number(token: &str) -> String {
    let clean = token.replace('_', "");
    let lower = clean.to_ascii_lowercase();
    let radix = |prefix: &str, radix: u32| {
        lower.strip_prefix(prefix).and_then(|digits| u128::from_str_radix(digits, radix).ok())
    };
    if let Some(value) = radix("0x", 16).or_else(|| radix("0o", 8)).or_else(|| radix("0b", 2)) {
        return value.to_string();
    }
    if lower.ends_with('j') {
        return token.to_owned();
    }
    if lower.bytes().all(|b| b.is_ascii_digit()) {
        let trimmed = lower.trim_start_matches('0');
        return if trimmed.is_empty() { "0".to_owned() } else { trimmed.to_owned() };
    }
    match lower.parse::<f64>() {
        Ok(value) => py_repr_float(value),
        Err(_) => token.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_lines_like_splitlines() {
        assert_eq!(line_count(""), 0);
        assert_eq!(line_count("a\nb"), 2);
        assert_eq!(line_count("a\nb\n"), 2);
        assert_eq!(line_count("a\x0cb\r\nc"), 3);
    }

    #[test]
    fn decodes_literals() {
        assert_eq!(py_literal(r#""a\n\x41\u00e9""#).unwrap().value, "a\nA\u{e9}");
        assert_eq!(py_literal(r"r'^\d+/$'").unwrap().value, r"^\d+/$");
        assert_eq!(py_literal("'''x'y'''").unwrap().value, "x'y");
        assert_eq!(py_literal(r"'\d'").unwrap().value, r"\d");
        assert!(py_literal("b'x'").unwrap().bytes);
        assert!(py_literal("f'x'").unwrap().formatted);
    }

    #[test]
    fn first_doc_line() {
        assert_eq!(doc_first_line("\n    First.\n\n    More.\n    "), "First.");
        assert_eq!(doc_first_line("One  \n   two"), "One  ");
    }
}
