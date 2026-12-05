//! Split a line into tokens. The lexer is a loop with no recursion, so any
//! input gives tokens or a one-line error.
//!
//! Most text is a bare word: `echo`, `--flag`, `1kb`, `>=`, `notes.txt`. The
//! parser decides what a word means. Operators are words too, so they need
//! spaces around them (`size > 1kb`), as in Nushell.

/// One part of a column path: `.name` or `.0`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Member {
    Name(String),
    Index(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tok {
    /// A bare word.
    Word(String),
    /// A quoted string, with escapes already applied.
    Str(String),
    /// `$name`, with its column path.
    Var {
        name: String,
        path: Vec<Member>,
    },
    /// A column path right after `)`, as in `(ls).name`.
    PathTail(Vec<Member>),
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Pipe,
}

/// Characters that end a bare word.
fn is_delimiter(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '|' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ':' | '"' | '\''
        )
}

/// Characters of a variable name.
fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

pub fn lex(line: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = line.chars().collect();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        let single = match c {
            '|' => Some(Tok::Pipe),
            '(' => Some(Tok::LParen),
            '[' => Some(Tok::LBracket),
            ']' => Some(Tok::RBracket),
            '{' => Some(Tok::LBrace),
            '}' => Some(Tok::RBrace),
            ',' => Some(Tok::Comma),
            ':' => Some(Tok::Colon),
            _ => None,
        };
        if let Some(tok) = single {
            toks.push(tok);
            i += 1;
            continue;
        }
        match c {
            ')' => {
                toks.push(Tok::RParen);
                i += 1;
                if chars.get(i) == Some(&'.') {
                    let path = lex_path(&chars, &mut i)?;
                    toks.push(Tok::PathTail(path));
                }
            }
            '"' | '\'' => toks.push(Tok::Str(lex_string(&chars, &mut i)?)),
            '$' => {
                i += 1;
                let start = i;
                while i < chars.len() && is_name_char(chars[i]) {
                    i += 1;
                }
                if start == i {
                    return Err("`$` needs a variable name, like `$x`".to_owned());
                }
                let name: String = chars[start..i].iter().collect();
                let path = if chars.get(i) == Some(&'.') {
                    lex_path(&chars, &mut i)?
                } else {
                    Vec::new()
                };
                if i < chars.len() && !is_delimiter(chars[i]) {
                    return Err(format!(
                        "`{}` is not a variable name",
                        crate::eval::shown(&format!("${name}{}", chars[i]))
                    ));
                }
                toks.push(Tok::Var { name, path });
            }
            _ => {
                let start = i;
                while i < chars.len() && !is_delimiter(chars[i]) {
                    i += 1;
                }
                toks.push(Tok::Word(chars[start..i].iter().collect()));
            }
        }
    }
    Ok(toks)
}

/// A column path that starts at `chars[*i] == '.'`: `.name.0`.
fn lex_path(chars: &[char], i: &mut usize) -> Result<Vec<Member>, String> {
    let mut path = Vec::new();
    while chars.get(*i) == Some(&'.') {
        *i += 1;
        let start = *i;
        while *i < chars.len() && !is_delimiter(chars[*i]) && chars[*i] != '.' {
            *i += 1;
        }
        let member: String = chars[start..*i].iter().collect();
        if member.is_empty() {
            return Err("a column path needs a name or a number after `.`".to_owned());
        }
        path.push(match member.parse::<usize>() {
            Ok(n) if member.bytes().all(|b| b.is_ascii_digit()) => Member::Index(n),
            _ => Member::Name(member),
        });
    }
    Ok(path)
}

/// A string that starts at `chars[*i]`, a quote. Double quotes take the
/// escapes `\"`, `\\`, `\n`, `\t` and `\r`. Single quotes take none.
fn lex_string(chars: &[char], i: &mut usize) -> Result<String, String> {
    let quote = chars[*i];
    *i += 1;
    let mut out = String::new();
    while let Some(&c) = chars.get(*i) {
        *i += 1;
        if c == quote {
            return Ok(out);
        }
        if c == '\\' && quote == '"' {
            let escaped = chars.get(*i).copied();
            *i += 1;
            out.push(match escaped {
                Some('"') => '"',
                Some('\\') => '\\',
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some(other) => {
                    return Err(format!(
                        "`\\{}` is not an escape; use `\\\"`, `\\\\`, `\\n`, `\\t` or `\\r`",
                        crate::eval::shown(&other.to_string())
                    ));
                }
                None => break,
            });
        } else {
            out.push(c);
        }
    }
    Err(format!("a string has no closing `{quote}`"))
}
