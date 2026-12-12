//! Just enough JSON to read scalar settings without a JSON library in every
//! guest: the host hands settings over as JSON text.

/// A JSON string literal's value (`"a\nb"` → `a⏎b`); `None` for anything else.
pub fn string(json: &str) -> Option<String> {
    let inner = json.trim().strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return None,
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    let hi = hex4(&mut chars)?;
                    let code = if (0xd800..0xdc00).contains(&hi) {
                        if chars.next()? != '\\' || chars.next()? != 'u' {
                            return None;
                        }
                        let lo = hex4(&mut chars)?;
                        if !(0xdc00..0xe000).contains(&lo) {
                            return None;
                        }
                        0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00)
                    } else {
                        hi
                    };
                    out.push(char::from_u32(code)?);
                }
                _ => return None,
            },
            c => out.push(c),
        }
    }
    Some(out)
}

fn hex4(chars: &mut std::str::Chars<'_>) -> Option<u32> {
    let digits: String = chars.take(4).collect();
    if digits.len() != 4 {
        return None;
    }
    u32::from_str_radix(&digits, 16).ok()
}

/// `true` / `false`.
pub fn boolean(json: &str) -> Option<bool> {
    match json.trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scalars() {
        assert_eq!(string(r#""abc""#).as_deref(), Some("abc"));
        assert_eq!(
            string(r#""a\"b\\c\n\u00e9\ud83c\udf89""#).as_deref(),
            Some("a\"b\\c\né🎉")
        );
        assert_eq!(string("42"), None);
        assert_eq!(string(r#""a"b""#), None);
        assert_eq!(string(r#""\x""#), None);
        assert_eq!(boolean(" true "), Some(true));
        assert_eq!(boolean("\"true\""), None);
    }
}
