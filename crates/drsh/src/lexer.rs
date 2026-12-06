//! Split a line into tokens. The lexer is a loop with no recursion, so any
//! input gives tokens or an error that points at its place.
//!
//! Most text is a bare word: `echo`, `--flag`, `1kb`, `>=`, `notes.txt`. The
//! parser decides what a word means. Operators are words too, so they need
//! spaces around them (`size > 1kb`), as in Nushell.

use crate::error::{Error, Span, name};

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
    /// `;` at the top of the line or inside `( )` or a block `{ }`: it ends
    /// a statement. Inside `[ ]` or a record `{k: v}` the lexer leaves it as
    /// part of a word, as it always was.
    Semi,
}

/// A token and where it is in the line.
#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub tok: Tok,
    pub span: Span,
}

/// Characters that end a bare word.
/// `semi` is true where `;` separates statements, where it ends a word too.
fn is_delimiter(c: char, semi: bool) -> bool {
    c.is_whitespace()
        || (semi && c == ';')
        || matches!(
            c,
            '|' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ':' | '"' | '\''
        )
}

/// Characters of a variable name.
fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// What an open bracket holds, which decides what `;` means inside it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    /// `( … )` or a block `{ … }`: statements, split by `;`.
    Statements,
    /// `[ … ]` or a record `{k: v}`: `;` is part of a word.
    Values,
}

/// Does the `{` just before `chars[i]` open a record? The parser's rule
/// ([`crate::parser`], `block_next`): `{}` and `{key: …}`, a word or a
/// string and then `:`, are records; anything else is a block.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn opens_record(chars: &[char], mut i: usize) -> bool {
    let skip = |i: &mut usize| {
        while chars.get(*i).is_some_and(|c| c.is_whitespace()) {
            *i += 1;
        }
    };
    skip(&mut i);
    match chars.get(i) {
        None | Some('}') => return true,
        Some(&q @ ('"' | '\'')) => {
            i += 1;
            while let Some(&c) = chars.get(i) {
                i += 1;
                if c == q {
                    break;
                }
                if c == '\\' && q == '"' {
                    i += 1;
                }
            }
        }
        Some(&c) if c != '$' && !is_delimiter(c, false) => {
            while chars.get(i).is_some_and(|&c| !is_delimiter(c, false)) {
                i += 1;
            }
        }
        Some(_) => return false,
    }
    skip(&mut i);
    chars.get(i) == Some(&':')
}

pub fn lex(line: &str) -> Result<Vec<Token>, Error> {
    lex_at(line, 0, true)
}

/// The tokens of `text`, which starts at byte `offset` of its line: every
/// span, an error's too, is a place in that line. `top` is false for text
/// that was inside a list or a record, where `;` is no separator.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
pub fn lex_at(text: &str, offset: usize, top: bool) -> Result<Vec<Token>, Error> {
    let line = text;
    let indices: Vec<(usize, char)> = line.char_indices().collect();
    let chars: Vec<char> = indices.iter().map(|&(_, c)| c).collect();
    // The byte offset in the line of character `i`, or of the text's end.
    let byte = |i: usize| offset + indices.get(i).map_or(line.len(), |&(b, _)| b);
    let span = |from: usize, to: usize| Span::new(byte(from), byte(to));
    let mut toks = Vec::new();
    let mut push = |tok: Tok, from: usize, to: usize| {
        toks.push(Token {
            tok,
            span: span(from, to),
        });
    };
    let mut i = 0;
    // The brackets that are open, innermost last. `;` is a separator at the
    // top and in statements.
    let mut open: Vec<Open> = if top { Vec::new() } else { vec![Open::Values] };
    while i < chars.len() {
        let c = chars[i];
        let top = open.last() != Some(&Open::Values);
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
            ';' if top => Some(Tok::Semi),
            _ => None,
        };
        if let Some(tok) = single {
            match tok {
                Tok::LParen => open.push(Open::Statements),
                Tok::LBracket => open.push(Open::Values),
                Tok::LBrace if opens_record(&chars, i + 1) => open.push(Open::Values),
                Tok::LBrace => open.push(Open::Statements),
                Tok::RBrace | Tok::RBracket => {
                    open.pop();
                }
                _ => {}
            }
            push(tok, i, i + 1);
            i += 1;
            continue;
        }
        let start = i;
        match c {
            ')' => {
                push(Tok::RParen, i, i + 1);
                open.pop();
                let top = open.last() != Some(&Open::Values);
                i += 1;
                if chars.get(i) == Some(&'.') {
                    let from = i;
                    let path =
                        lex_path(&chars, &mut i, top).map_err(|(e, at)| e.at(span(at, at + 1)))?;
                    push(Tok::PathTail(path), from, i);
                }
            }
            '"' | '\'' => {
                let text =
                    lex_string(&chars, &mut i).map_err(|(e, from, to)| e.at(span(from, to)))?;
                push(Tok::Str(text), start, i);
            }
            '$' => {
                i += 1;
                while i < chars.len() && is_name_char(chars[i]) {
                    i += 1;
                }
                if start + 1 == i {
                    return Err(
                        Error::new(name::SYNTAX, "`$` needs a variable name, like `$x`")
                            .label("no name")
                            .at(span(start, start + 1)),
                    );
                }
                let var: String = chars[start + 1..i].iter().collect();
                let path = if chars.get(i) == Some(&'.') {
                    lex_path(&chars, &mut i, top).map_err(|(e, at)| e.at(span(at, at + 1)))?
                } else {
                    Vec::new()
                };
                if i < chars.len() && !is_delimiter(chars[i], top) {
                    return Err(Error::new(
                        name::SYNTAX,
                        format!(
                            "`{}` is not a variable name",
                            crate::eval::shown(&format!("${var}{}", chars[i]))
                        ),
                    )
                    .label("not a variable name")
                    .at(span(start, i + 1)));
                }
                push(Tok::Var { name: var, path }, start, i);
            }
            _ => {
                while i < chars.len() && !is_delimiter(chars[i], top) {
                    i += 1;
                }
                push(Tok::Word(chars[start..i].iter().collect()), start, i);
            }
        }
    }
    Ok(toks)
}

/// A column path that starts at `chars[*i] == '.'`: `.name.0`. An error
/// comes with the character index of the bad `.`.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn lex_path(chars: &[char], i: &mut usize, semi: bool) -> Result<Vec<Member>, (Error, usize)> {
    let mut path = Vec::new();
    while chars.get(*i) == Some(&'.') {
        let dot = *i;
        *i += 1;
        let start = *i;
        while *i < chars.len() && !is_delimiter(chars[*i], semi) && chars[*i] != '.' {
            *i += 1;
        }
        let member: String = chars[start..*i].iter().collect();
        if member.is_empty() {
            return Err((
                Error::new(
                    name::SYNTAX,
                    "a column path needs a name or a number after `.`",
                )
                .label("nothing after this `.`"),
                dot,
            ));
        }
        path.push(match member.parse::<usize>() {
            Ok(n) if member.bytes().all(|b| b.is_ascii_digit()) => Member::Index(n),
            _ => Member::Name(member),
        });
    }
    Ok(path)
}

/// A string that starts at `chars[*i]`, a quote. Double quotes take the
/// escapes `\"`, `\\`, `\n`, `\t` and `\r`. Single quotes take none. An
/// error comes with the character range it is about.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn lex_string(chars: &[char], i: &mut usize) -> Result<String, (Error, usize, usize)> {
    let open = *i;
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
                    return Err((
                        Error::new(
                            name::SYNTAX,
                            format!(
                                "`\\{}` is not an escape; use `\\\"`, `\\\\`, `\\n`, `\\t` or `\\r`",
                                crate::eval::shown(&other.to_string())
                            ),
                        )
                        .label("not an escape"),
                        *i - 2,
                        *i,
                    ));
                }
                None => break,
            });
        } else {
            out.push(c);
        }
    }
    Err((
        Error::new(name::UNCLOSED, format!("a string has no closing `{quote}`"))
            .label("this string is not closed"),
        open,
        open + 1,
    ))
}
