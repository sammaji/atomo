//! Tokenizer. Positions are byte offsets into the source, reported in [`WhenError`].

use crate::WhenError;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tok {
    Key(String),
    True,
    False,
    Num(f64),
    Str(String),
    /// `/pattern/flags`, pattern with `\/` already unescaped.
    Regex(String, String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Not,
    And,
    Or,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Match,
    In,
    NotIn,
    End,
}

#[derive(Debug, Clone)]
pub(crate) struct Token {
    pub tok: Tok,
    pub pos: usize,
}

fn is_key_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

/// Keys are dotted identifiers that may contain `-`; there is no arithmetic, so
/// `config.acme.image-tools.enabled` is one key.
fn is_key_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'.' | b'-')
}

pub(crate) fn tokenize(src: &str) -> Result<Vec<Token>, WhenError> {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        let start = i;
        let simple = |tok, len: usize, i: &mut usize, out: &mut Vec<Token>| {
            out.push(Token { tok, pos: start });
            *i += len;
        };
        let next = bytes.get(i + 1).copied();
        match b {
            b' ' | b'\t' | b'\n' | b'\r' => i += 1,
            b'(' => simple(Tok::LParen, 1, &mut i, &mut out),
            b')' => simple(Tok::RParen, 1, &mut i, &mut out),
            b'[' => simple(Tok::LBracket, 1, &mut i, &mut out),
            b']' => simple(Tok::RBracket, 1, &mut i, &mut out),
            b',' => simple(Tok::Comma, 1, &mut i, &mut out),
            b'&' if next == Some(b'&') => simple(Tok::And, 2, &mut i, &mut out),
            b'|' if next == Some(b'|') => simple(Tok::Or, 2, &mut i, &mut out),
            b'=' if next == Some(b'=') => simple(Tok::Eq, 2, &mut i, &mut out),
            b'=' if next == Some(b'~') => simple(Tok::Match, 2, &mut i, &mut out),
            b'!' if next == Some(b'=') => simple(Tok::Ne, 2, &mut i, &mut out),
            b'!' if src[i + 1..].starts_with("in")
                && !bytes.get(i + 3).is_some_and(|&c| is_key_continue(c)) =>
            {
                simple(Tok::NotIn, 3, &mut i, &mut out)
            }
            b'!' => simple(Tok::Not, 1, &mut i, &mut out),
            b'<' if next == Some(b'=') => simple(Tok::Le, 2, &mut i, &mut out),
            b'<' => simple(Tok::Lt, 1, &mut i, &mut out),
            b'>' if next == Some(b'=') => simple(Tok::Ge, 2, &mut i, &mut out),
            b'>' => simple(Tok::Gt, 1, &mut i, &mut out),
            b'\'' | b'"' => {
                let (s, end) = lex_string(src, i)?;
                out.push(Token {
                    tok: Tok::Str(s),
                    pos: start,
                });
                i = end;
            }
            b'/' => {
                let (pattern, flags, end) = lex_regex(src, i)?;
                out.push(Token {
                    tok: Tok::Regex(pattern, flags),
                    pos: start,
                });
                i = end;
            }
            b'0'..=b'9' | b'-' | b'.' => {
                let (n, end) = lex_number(src, i)?;
                out.push(Token {
                    tok: Tok::Num(n),
                    pos: start,
                });
                i = end;
            }
            _ if is_key_start(b) => {
                while i < bytes.len() && is_key_continue(bytes[i]) {
                    i += 1;
                }
                let word = &src[start..i];
                if word.ends_with('.') || word.contains("..") {
                    return Err(WhenError::new(start, format!("malformed key '{word}'")));
                }
                let tok = match word {
                    "true" => Tok::True,
                    "false" => Tok::False,
                    "in" => Tok::In,
                    _ => Tok::Key(word.to_owned()),
                };
                out.push(Token { tok, pos: start });
            }
            _ => {
                let ch = src[i..].chars().next().unwrap_or('?');
                return Err(WhenError::new(i, format!("unexpected character '{ch}'")));
            }
        }
    }
    out.push(Token {
        tok: Tok::End,
        pos: src.len(),
    });
    Ok(out)
}

/// Single- or double-quoted, with `\n \t \r \0 \\ \' \"` escapes; any other
/// escaped character stands for itself.
fn lex_string(src: &str, start: usize) -> Result<(String, usize), WhenError> {
    let quote = src.as_bytes()[start] as char;
    let mut out = String::new();
    let mut chars = src[start + 1..].char_indices();
    while let Some((off, c)) = chars.next() {
        match c {
            c if c == quote => return Ok((out, start + 1 + off + 1)),
            '\\' => match chars.next() {
                Some((_, 'n')) => out.push('\n'),
                Some((_, 't')) => out.push('\t'),
                Some((_, 'r')) => out.push('\r'),
                Some((_, '0')) => out.push('\0'),
                Some((_, e)) => out.push(e),
                None => break,
            },
            c => out.push(c),
        }
    }
    Err(WhenError::new(start, "unterminated string"))
}

/// `/pattern/flags`. `\/` is an escaped slash; every other escape is passed to
/// the regex engine untouched.
fn lex_regex(src: &str, start: usize) -> Result<(String, String, usize), WhenError> {
    let bytes = src.as_bytes();
    let mut pattern = String::new();
    let mut i = start + 1;
    loop {
        let Some(c) = src[i..].chars().next() else {
            return Err(WhenError::new(start, "unterminated regex literal"));
        };
        match c {
            '/' => break,
            '\\' if bytes.get(i + 1) == Some(&b'/') => {
                pattern.push('/');
                i += 2;
                continue;
            }
            '\\' if i + 1 < bytes.len() => {
                let e = src[i + 1..].chars().next().unwrap_or('\\');
                pattern.push('\\');
                pattern.push(e);
                i += 1 + e.len_utf8();
                continue;
            }
            c => pattern.push(c),
        }
        i += c.len_utf8();
    }
    i += 1;
    let flags_start = i;
    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
        i += 1;
    }
    Ok((pattern, src[flags_start..i].to_owned(), i))
}

/// `-?digits[.digits][e[+-]digits]`, or `-?.digits`.
fn lex_number(src: &str, start: usize) -> Result<(f64, usize), WhenError> {
    let bytes = src.as_bytes();
    let mut i = start;
    if bytes[i] == b'-' {
        i += 1;
    }
    let digits = |i: &mut usize| {
        let s = *i;
        while *i < bytes.len() && bytes[*i].is_ascii_digit() {
            *i += 1;
        }
        *i > s
    };
    let int = digits(&mut i);
    let mut frac = false;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        frac = digits(&mut i);
    }
    if !int && !frac {
        return Err(WhenError::new(start, "expected a number"));
    }
    if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
        let save = i;
        i += 1;
        if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
            i += 1;
        }
        if !digits(&mut i) {
            i = save;
        }
    }
    if i < bytes.len() && is_key_start(bytes[i]) {
        return Err(WhenError::new(start, "malformed number"));
    }
    src[start..i]
        .parse::<f64>()
        .map(|n| (n, i))
        .map_err(|_| WhenError::new(start, "malformed number"))
}
