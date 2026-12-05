//! The parser: tokens to a syntax tree, by recursive descent.
//!
//! Every construct that nests (`( … )`, `[ … ]`, `{ … }`, a block, `not`, and
//! each binary operator in a chain) goes through [`Parser::enter`], which
//! counts the depth and fails past [`MAX_DEPTH`]. So the parser's recursion,
//! the evaluator's recursion and the depth of the tree are all bounded, for
//! any input. The grammar is in "The pipeline language" in `docs/repo/drsh.md`.

use crate::eval::shown;
use crate::lexer::{Member, Tok};
use crate::value::Value;

/// The deepest nesting a line may have.
pub const MAX_DEPTH: usize = 128;

/// A whole line.
#[derive(Debug)]
pub enum Line {
    Empty,
    /// `let name = <pipeline>`
    Let {
        name: String,
        pipeline: Pipeline,
    },
    Run(Pipeline),
}

/// `a | b | c`
#[derive(Debug)]
pub struct Pipeline(pub Vec<Element>);

#[derive(Debug)]
pub enum Element {
    /// A value, as in `$x | …` or `[1, 2] | …`.
    Expr(Expr),
    Call(Call),
}

/// A call to a builtin.
#[derive(Debug)]
pub enum Call {
    Echo(Vec<Expr>),
    Sleep(Vec<Expr>),
    Where(Expr),
    Each { block: Block, keep_empty: bool },
}

/// `{ |it| <pipeline> }`
#[derive(Debug)]
pub struct Block {
    pub param: String,
    pub body: Pipeline,
}

#[derive(Debug)]
pub enum Expr {
    Lit(Value),
    Var {
        name: String,
        path: Vec<Member>,
    },
    /// A bare identifier in a row condition: a column of the current row.
    Column(Vec<Member>),
    Sub {
        pipeline: Box<Pipeline>,
        path: Vec<Member>,
    },
    List(Vec<Expr>),
    Record(Vec<(String, Expr)>),
    Not(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Add,
    Sub,
    Mul,
    Div,
}

impl Op {
    fn from_word(word: &str) -> Option<Op> {
        Some(match word {
            "==" => Op::Eq,
            "!=" => Op::Ne,
            "<" => Op::Lt,
            "<=" => Op::Le,
            ">" => Op::Gt,
            ">=" => Op::Ge,
            "and" => Op::And,
            "or" => Op::Or,
            "+" => Op::Add,
            "-" => Op::Sub,
            "*" => Op::Mul,
            "/" => Op::Div,
            _ => return None,
        })
    }

    fn is_comparison(self) -> bool {
        matches!(self, Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge)
    }
}

/// How a bare word reads in a value position.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// A bare word is a string: `echo hello`, `[a, b]`.
    Normal,
    /// A bare identifier is a column of the current row: `where size > 1kb`.
    Row,
}

pub fn parse(toks: Vec<Tok>) -> Result<Line, String> {
    let mut p = Parser {
        toks,
        pos: 0,
        depth: 0,
    };
    if p.toks.is_empty() {
        return Ok(Line::Empty);
    }
    let line = if matches!(p.peek(), Some(Tok::Word(w)) if w == "let") {
        p.pos += 1;
        let name = match p.next() {
            Some(Tok::Word(w)) if is_identifier(&w) => w,
            _ => return Err("`let` needs a name, like `let x = 1`".to_owned()),
        };
        match p.next() {
            Some(Tok::Word(w)) if w == "=" => {}
            _ => {
                return Err(format!(
                    "`let {name}` needs `=` and a value, like `let {name} = 1`"
                ));
            }
        }
        Line::Let {
            name,
            pipeline: p.pipeline()?,
        }
    } else {
        Line::Run(p.pipeline()?)
    };
    match p.peek() {
        None => Ok(line),
        Some(tok) => Err(format!("unexpected {}", describe(tok))),
    }
}

/// `[A-Za-z_][A-Za-z0-9_]*`
fn is_identifier(word: &str) -> bool {
    let mut chars = word.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A token as an error message names it.
fn describe(tok: &Tok) -> String {
    match tok {
        Tok::Word(w) => format!("`{}`", shown(w)),
        Tok::Str(s) => format!("the string \"{}\"", shown(s)),
        Tok::Var { name, .. } => format!("`${}`", shown(name)),
        Tok::PathTail(_) => "a column path".to_owned(),
        Tok::LParen => "`(`".to_owned(),
        Tok::RParen => "`)`".to_owned(),
        Tok::LBracket => "`[`".to_owned(),
        Tok::RBracket => "`]`".to_owned(),
        Tok::LBrace => "`{`".to_owned(),
        Tok::RBrace => "`}`".to_owned(),
        Tok::Comma => "`,`".to_owned(),
        Tok::Colon => "`:`".to_owned(),
        Tok::Pipe => "`|`".to_owned(),
    }
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let tok = self.toks.get(self.pos).cloned();
        self.pos += 1;
        tok
    }

    fn peek_word(&self) -> Option<&str> {
        match self.peek() {
            Some(Tok::Word(w)) => Some(w),
            _ => None,
        }
    }

    /// Go one level deeper. Every caller undoes it with [`Parser::leave`].
    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(format!(
                "the line is nested too deep (the limit is {MAX_DEPTH} levels)"
            ));
        }
        Ok(())
    }

    fn leave(&mut self, levels: usize) {
        self.depth -= levels;
    }

    /// True at the end of a pipeline: the end of the line, `)` or `}`.
    fn at_pipeline_end(&self) -> bool {
        matches!(self.peek(), None | Some(Tok::RParen | Tok::RBrace))
    }

    /// True at the end of an element: the end of a pipeline, or `|`.
    fn at_element_end(&self) -> bool {
        self.at_pipeline_end() || matches!(self.peek(), Some(Tok::Pipe))
    }

    fn pipeline(&mut self) -> Result<Pipeline, String> {
        let mut elements = Vec::new();
        loop {
            if self.at_element_end() {
                return Err(match self.peek() {
                    Some(Tok::Pipe) | None if !elements.is_empty() => {
                        "`|` needs a command after it".to_owned()
                    }
                    Some(Tok::Pipe) => "`|` needs a command before it".to_owned(),
                    _ => "expected a command or a value".to_owned(),
                });
            }
            elements.push(self.element()?);
            if !matches!(self.peek(), Some(Tok::Pipe)) {
                break;
            }
            self.pos += 1;
        }
        if !self.at_pipeline_end() {
            let tok = self.peek().map(describe).unwrap_or_default();
            return Err(format!("unexpected {tok}"));
        }
        Ok(Pipeline(elements))
    }

    fn element(&mut self) -> Result<Element, String> {
        if let Some(word) = self.peek_word()
            && literal(word)?.is_none()
            && word != "not"
        {
            let name = word.to_owned();
            self.pos += 1;
            return Ok(Element::Call(self.call(&name)?));
        }
        let expr = self.expr(Mode::Normal)?;
        if !self.at_element_end() {
            let tok = self.peek().map(describe).unwrap_or_default();
            return Err(format!("unexpected {tok} after a value"));
        }
        Ok(Element::Expr(expr))
    }

    fn call(&mut self, name: &str) -> Result<Call, String> {
        match name {
            "echo" => Ok(Call::Echo(self.args(name, &[])?.0)),
            "sleep" => Ok(Call::Sleep(self.args(name, &[])?.0)),
            "where" => {
                if self.at_element_end() {
                    return Err("`where` needs a condition, like `where size > 1kb`".to_owned());
                }
                let cond = self.expr(Mode::Row)?;
                if !self.at_element_end() {
                    let tok = self.peek().map(describe).unwrap_or_default();
                    return Err(format!("unexpected {tok} in the condition of `where`"));
                }
                Ok(Call::Where(cond))
            }
            "each" => self.each(),
            other => Err(format!("unknown command `{}`", shown(other))),
        }
    }

    /// `each [--keep-empty] { |it| … }`, after `each`.
    fn each(&mut self) -> Result<Call, String> {
        let mut keep_empty = false;
        let mut block = None;
        while !self.at_element_end() {
            if let Some(flag) = self.flag("each", &["keep-empty"])? {
                keep_empty |= flag == "keep-empty";
            } else if matches!(self.peek(), Some(Tok::LBrace)) && block.is_none() {
                block = Some(self.block()?);
            } else {
                let tok = self.peek().map(describe).unwrap_or_default();
                return Err(format!("`each` takes one block, not {tok}"));
            }
        }
        match block {
            Some(block) => Ok(Call::Each { block, keep_empty }),
            None => Err("`each` needs a block, like `each { |it| $it }`".to_owned()),
        }
    }

    /// If the next token is a flag (`--name`), take it and return its name.
    /// A flag that `cmd` does not have is an error.
    fn flag(&mut self, cmd: &str, flags: &[&str]) -> Result<Option<String>, String> {
        let Some(name) = self.peek_word().and_then(|w| w.strip_prefix("--")) else {
            return Ok(None);
        };
        if name.is_empty() {
            return Ok(None);
        }
        if !flags.contains(&name) {
            return Err(format!("`{cmd}` has no flag `--{}`", shown(name)));
        }
        let name = name.to_owned();
        self.pos += 1;
        Ok(Some(name))
    }

    /// Positional arguments and flags, up to the end of the element.
    fn args(&mut self, cmd: &str, flags: &[&str]) -> Result<(Vec<Expr>, Vec<String>), String> {
        let mut args = Vec::new();
        let mut set = Vec::new();
        while !self.at_element_end() {
            match self.flag(cmd, flags)? {
                Some(flag) => set.push(flag),
                None => args.push(self.term(Mode::Normal)?),
            }
        }
        Ok((args, set))
    }

    fn block(&mut self) -> Result<Block, String> {
        // The caller saw `{`.
        self.pos += 1;
        self.enter()?;
        let param = match (self.next(), self.next(), self.next()) {
            (Some(Tok::Pipe), Some(Tok::Word(w)), Some(Tok::Pipe)) if is_identifier(&w) => w,
            _ => return Err("a block starts with a parameter, like `{ |it| $it }`".to_owned()),
        };
        let body = self.pipeline()?;
        match self.next() {
            Some(Tok::RBrace) => {}
            _ => return Err("a block has no closing `}`".to_owned()),
        }
        self.leave(1);
        Ok(Block { param, body })
    }

    /// An expression with operators: `or` binds loosest, then `and`, `not`,
    /// comparisons, `+ -`, and `* /`. It is read with explicit stacks
    /// (shunting yard), so only the values in it recurse. Each operator is
    /// one level of depth, because it is one level of the tree.
    fn expr(&mut self, mode: Mode) -> Result<Expr, String> {
        let start_depth = self.depth;
        let mut values: Vec<Expr> = Vec::new();
        // `None` is a prefix `not`.
        let mut ops: Vec<Option<Op>> = Vec::new();
        loop {
            // A value, after any number of `not`.
            while self.peek_word() == Some("not") {
                self.pos += 1;
                self.enter()?;
                ops.push(None);
            }
            values.push(self.term(mode)?);
            let Some(op) = self.peek_word().and_then(Op::from_word) else {
                break;
            };
            while let Some(&top) = ops.last() {
                if precedence(top) < precedence(Some(op)) {
                    break;
                }
                if top.is_some_and(Op::is_comparison) && op.is_comparison() {
                    return Err(
                        "comparisons do not chain; use `and`, like `a < b and b < c`".to_owned(),
                    );
                }
                ops.pop();
                reduce(top, &mut values);
            }
            self.pos += 1;
            self.enter()?;
            ops.push(Some(op));
        }
        while let Some(top) = ops.pop() {
            reduce(top, &mut values);
        }
        self.depth = start_depth;
        // Each operator took its operands and left one value.
        values.pop().ok_or_else(|| "expected a value".to_owned())
    }

    /// One value with no operators around it. Each kind of value has its own
    /// function, so the frame that recurses stays small.
    fn term(&mut self, mode: Mode) -> Result<Expr, String> {
        match self.next() {
            None => Err("expected a value at the end of the line".to_owned()),
            Some(Tok::Str(s)) => Ok(Expr::Lit(Value::String(s))),
            Some(Tok::Var { name, path }) => Ok(Expr::Var { name, path }),
            Some(Tok::Word(w)) => word(w, mode),
            Some(Tok::LParen) => self.sub(),
            Some(Tok::LBracket) => self.list(mode),
            Some(Tok::LBrace) => self.record(mode),
            Some(other) => Err(format!("expected a value, found {}", describe(&other))),
        }
    }

    /// `( … )`, after the `(`.
    fn sub(&mut self) -> Result<Expr, String> {
        self.enter()?;
        let pipeline = Box::new(self.pipeline()?);
        if self.next() != Some(Tok::RParen) {
            return Err("a `(` has no closing `)`".to_owned());
        }
        let path = match self.peek() {
            Some(Tok::PathTail(path)) => {
                let path = path.clone();
                self.pos += 1;
                path
            }
            _ => Vec::new(),
        };
        self.leave(1);
        Ok(Expr::Sub { pipeline, path })
    }

    /// `[a, b]`, after the `[`.
    fn list(&mut self, mode: Mode) -> Result<Expr, String> {
        self.enter()?;
        let mut items = Vec::new();
        loop {
            match self.peek() {
                Some(Tok::RBracket) => break,
                None => return Err("a `[` has no closing `]`".to_owned()),
                Some(Tok::Comma) if !items.is_empty() => self.pos += 1,
                _ => items.push(self.term(mode)?),
            }
        }
        self.pos += 1;
        self.leave(1);
        Ok(Expr::List(items))
    }

    /// `{key: value}`, after the `{`.
    fn record(&mut self, mode: Mode) -> Result<Expr, String> {
        self.enter()?;
        let mut fields: Vec<(String, Expr)> = Vec::new();
        loop {
            let key = match self.next() {
                Some(Tok::RBrace) => break,
                None => return Err("a `{` has no closing `}`".to_owned()),
                Some(Tok::Comma) if !fields.is_empty() => continue,
                Some(Tok::Word(w) | Tok::Str(w)) => w,
                Some(tok) => return Err(bad_key(&tok)),
            };
            if self.next() != Some(Tok::Colon) {
                return Err(format!(
                    "the record key `{}` needs `:` and a value",
                    shown(&key)
                ));
            }
            if fields.iter().any(|(k, _)| *k == key) {
                return Err(format!("the record has the key `{}` twice", shown(&key)));
            }
            let value = self.term(mode)?;
            fields.push((key, value));
        }
        self.leave(1);
        Ok(Expr::Record(fields))
    }
}

fn bad_key(tok: &Tok) -> String {
    format!(
        "a record key must be a word or a string, not {}",
        describe(tok)
    )
}

/// A bare word in a value position: a literal, or else a string (or, in a
/// row condition, a column).
fn word(w: String, mode: Mode) -> Result<Expr, String> {
    if let Some(value) = literal(&w)? {
        return Ok(Expr::Lit(value));
    }
    if Op::from_word(&w).is_some() || w == "not" {
        return Err(format!("expected a value, found `{}`", shown(&w)));
    }
    match mode {
        Mode::Normal => Ok(Expr::Lit(Value::String(w))),
        Mode::Row => column(&w).map(Expr::Column),
    }
}

/// How tightly an operator binds. `None` is a prefix `not`.
fn precedence(op: Option<Op>) -> u8 {
    match op {
        Some(Op::Or) => 1,
        Some(Op::And) => 2,
        None => 3,
        Some(Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge) => 4,
        Some(Op::Add | Op::Sub) => 5,
        Some(Op::Mul | Op::Div) => 6,
    }
}

/// Apply the operator on top of the stack to the values on top of theirs.
fn reduce(op: Option<Op>, values: &mut Vec<Expr>) {
    let right = values.pop();
    let node = match (op, right) {
        (None, Some(inner)) => Expr::Not(Box::new(inner)),
        (Some(op), Some(right)) => match values.pop() {
            Some(left) => Expr::Binary(op, Box::new(left), Box::new(right)),
            // An infix operator always follows a value, so there is a left.
            None => right,
        },
        // Every operator is pushed after a value or before one.
        (_, None) => return,
    };
    values.push(node);
}

/// A row condition's bare identifier, with an optional path: `size`,
/// `meta.tags.0`.
fn column(word: &str) -> Result<Vec<Member>, String> {
    let mut parts = word.split('.');
    let first = parts.next().unwrap_or_default();
    if !is_identifier(first) {
        return Err(format!(
            "`{}` is not a column name; quote a string, like \"{}\"",
            shown(word),
            shown(word)
        ));
    }
    let mut path = vec![Member::Name(first.to_owned())];
    for part in parts {
        if part.is_empty() {
            return Err(format!("`{}` is not a column path", shown(word)));
        }
        path.push(match part.parse::<usize>() {
            Ok(n) if part.bytes().all(|b| b.is_ascii_digit()) => Member::Index(n),
            _ => Member::Name(part.to_owned()),
        });
    }
    Ok(path)
}

const FILESIZE_UNITS: [(&str, i64); 13] = [
    ("b", 1),
    ("kb", 1_000),
    ("mb", 1_000_000),
    ("gb", 1_000_000_000),
    ("tb", 1_000_000_000_000),
    ("pb", 1_000_000_000_000_000),
    ("eb", 1_000_000_000_000_000_000),
    ("kib", 1 << 10),
    ("mib", 1 << 20),
    ("gib", 1 << 30),
    ("tib", 1 << 40),
    ("pib", 1 << 50),
    ("eib", 1 << 60),
];

const DURATION_UNITS: [(&str, i64); 10] = [
    ("ns", 1),
    ("us", 1_000),
    ("µs", 1_000),
    ("ms", 1_000_000),
    ("s", 1_000_000_000),
    ("sec", 1_000_000_000),
    ("min", 60_000_000_000),
    ("hr", 3_600_000_000_000),
    ("day", 86_400_000_000_000),
    ("wk", 604_800_000_000_000),
];

/// The literal a bare word spells, if it is one: `true`, `false`, `null`, an
/// int, a float or a unit literal. A number that does not fit is an error.
pub fn literal(word: &str) -> Result<Option<Value>, String> {
    match word {
        "true" => return Ok(Some(Value::Bool(true))),
        "false" => return Ok(Some(Value::Bool(false))),
        "null" => return Ok(Some(Value::Nothing)),
        _ => {}
    }
    let digits = word.strip_prefix('-').unwrap_or(word);
    if !digits.starts_with(|c: char| c.is_ascii_digit()) {
        return Ok(None);
    }
    let split = digits
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(digits.len());
    let number = &word[..word.len() - digits.len() + split];
    let unit = &digits[split..];
    let dots = number.matches('.').count();
    if dots > 1 || number.ends_with('.') {
        return Ok(None);
    }
    let too_big = || format!("the number `{}` is too big", shown(word));
    if unit.is_empty() {
        if dots == 0 {
            return number
                .parse::<i64>()
                .map(|n| Some(Value::Int(n)))
                .map_err(|_| too_big());
        }
        return number
            .parse::<f64>()
            .map(|f| Some(Value::Float(f)))
            .map_err(|_| too_big());
    }
    let lower = unit.to_lowercase();
    let (scale, make): (i64, fn(i64) -> Value) =
        if let Some(&(_, s)) = FILESIZE_UNITS.iter().find(|(u, _)| *u == lower) {
            (s, Value::Filesize)
        } else if let Some(&(_, s)) = DURATION_UNITS.iter().find(|(u, _)| *u == unit) {
            (s, Value::Duration)
        } else {
            return Ok(None);
        };
    let amount = if dots == 0 {
        number
            .parse::<i64>()
            .ok()
            .and_then(|n| n.checked_mul(scale))
    } else {
        number.parse::<f64>().ok().and_then(|f| {
            // A float times the scale, rounded; checked against the i64 range
            // so the cast below is exact.
            let x = (f * scale as f64).round();
            (x.abs() < 9.0e18).then_some(x as i64)
        })
    };
    amount.map(|n| Some(make(n))).ok_or_else(too_big)
}
