//! The parser: tokens to a syntax tree, by recursive descent.
//!
//! Two things are bounded, for any input. The parser's own recursion is
//! bounded because every bracket construct (`( … )`, `[ … ]`, `{ … }`, a
//! block) goes through [`Parser::enter`], which counts the nesting and fails
//! past [`MAX_DEPTH`]. The depth of the finished tree is bounded because
//! every node knows its height (the longest path down to a leaf, a leaf being
//! 0), and [`lift`] fails any node that is higher than [`MAX_DEPTH`]. An
//! operator chain like `1 + 1 + 1 + …` is a deep tree even though it has no
//! brackets, so the height is what the evaluator's recursion depends on. The grammar is in "The pipeline language" in `docs/repo/drsh.md`.
//!
//! Every node keeps its [`Span`] in the line, and every error points at the
//! token it is about, so errors can underline the place.

use crate::builtins;
use crate::error::{Error, Span, name};
use crate::eval::shown;
use crate::lexer::{self, Member, Tok, Token};
use crate::value::Value;

/// The deepest nesting a line may have.
pub const MAX_DEPTH: usize = 128;

/// A whole line, the body of a block, or the inside of `( )`: statements
/// split by `;`, run in order. Empty ones, from `;;` or a trailing `;`, are
/// dropped, so an empty line has none.
pub type Body = Vec<Stmt>;

/// One statement.
#[derive(Debug)]
pub enum Stmt {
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
    /// A call, the span of the command's name, and whether its arguments
    /// use `$in` (it then reads the step's input).
    Call(Call, Span, bool),
}

/// A call to a builtin.
#[derive(Debug)]
pub enum Call {
    Echo(Vec<Expr>),
    Sleep(Vec<Expr>),
    Where(Expr),
    Each {
        block: Block,
        keep_empty: bool,
    },
    /// Any other builtin (see `builtins.rs`): its full name, its positional
    /// arguments, the flags that are set, and its block, if it takes one.
    Builtin {
        name: &'static str,
        args: Vec<Expr>,
        flags: Vec<String>,
        block: Option<Block>,
    },
    /// A call to an app (see `app.rs`): its name and its arguments.
    App {
        name: String,
        args: Vec<AppArg>,
    },
}

/// One argument of an app call. Which param a flag sets, and whether it
/// takes the next value, is known only when the app is loaded.
#[derive(Debug)]
pub enum AppArg {
    /// `--name`, or `--name=` (`attached`): then the next argument is its
    /// value, even for a switch (`--verbose=false`).
    Flag {
        name: String,
        span: Span,
        attached: bool,
    },
    Value(Expr),
}

/// `{ |it| <statements> }`, or `{ <statements> }` with no parameter. In
/// both, `$in` is the block's input, as in Nushell. The block's value is its
/// last statement's.
#[derive(Debug)]
pub struct Block {
    pub param: Option<String>,
    pub body: Body,
    /// `$in` appears in the block (perhaps in an inner block): the input
    /// must be kept for it.
    pub uses_in: bool,
}

/// An expression and its place in the line.
#[derive(Debug)]
pub struct Expr {
    pub kind: Kind,
    pub span: Span,
}

#[derive(Debug)]
pub enum Kind {
    Lit(Value),
    /// A quoted string: `"a.b"`. It is a string, but `get` keeps it as one
    /// name, as Nushell does.
    Quoted(String),
    Var {
        name: String,
        path: Vec<Member>,
    },
    /// A bare identifier in a row condition: a column of the current row.
    Column(Vec<Member>),
    Sub {
        body: Body,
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
    /// Right after a comparison, it is a string: `where type == dir`.
    Row,
}

/// Parse the tokens of a line that is `len` bytes long. `apps` are the
/// names of the apps that a call may name, besides the builtins.
pub fn parse(toks: Vec<Token>, len: usize, apps: &[String]) -> Result<Body, Error> {
    let mut p = Parser {
        toks,
        pos: 0,
        depth: 0,
        end: Span::new(len, len),
        apps,
    };
    if p.toks.is_empty() {
        return Ok(Vec::new());
    }
    let (body, _) = p.statements()?;
    match p.peek() {
        None => Ok(body),
        Some(tok) => Err(p.unexpected(&format!("unexpected {}", describe(tok)))),
    }
}

impl Parser<'_> {
    /// Statements split by `;`, up to the end of the line, `)` or `}`, and
    /// the height of the highest. With nothing at all before the end, the
    /// pipeline's own error says that a command or a value is missing.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn statements(&mut self) -> Result<(Body, usize), Error> {
        let mut body = Vec::new();
        let mut height = 0;
        if !matches!(self.peek(), Some(Tok::Semi)) {
            let (stmt, h) = self.statement()?;
            body.push(stmt);
            height = h;
        }
        loop {
            while matches!(self.peek(), Some(Tok::Semi)) {
                self.pos += 1;
            }
            if self.at_pipeline_end() {
                return Ok((body, height));
            }
            let (stmt, h) = self.statement()?;
            body.push(stmt);
            height = height.max(h);
        }
    }

    /// One `let` or one pipeline, up to a `;`, `)`, `}` or the end of the
    /// line, and its height.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn statement(&mut self) -> Result<(Stmt, usize), Error> {
        let p = self;
        Ok(if matches!(p.peek(), Some(Tok::Word(w)) if w == "let") {
            p.pos += 1;
            let at = p.here();
            let name = match p.next() {
                Some(Tok::Word(w)) if w == "in" => return Err(reserved_in(at)),
                Some(Tok::Word(w)) if is_identifier(&w) => w,
                _ => {
                    return Err(
                        Error::new(name::SYNTAX, "`let` needs a name, like `let x = 1`")
                            .label("expected a name")
                            .at(at),
                    );
                }
            };
            let at = p.here();
            match p.next() {
                Some(Tok::Word(w)) if w == "=" => {}
                _ => {
                    return Err(Error::new(
                        name::SYNTAX,
                        format!("`let {name}` needs `=` and a value, like `let {name} = 1`"),
                    )
                    .label("expected `=`")
                    .at(at));
                }
            }
            let (pipeline, h) = p.pipeline()?;
            (Stmt::Let { name, pipeline }, h)
        } else {
            let (pipeline, h) = p.pipeline()?;
            (Stmt::Run(pipeline), h)
        })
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
        Tok::Semi => "`;`".to_owned(),
    }
}

/// The number of single-character edits from `a` to `b`: an insert, a
/// delete, a change, or a swap of two neighbors (`mkdri` is one edit from
/// `mkdir`). This is the Damerau distance without overlapping edits.
#[allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    // d[i][j]: the distance from the first i chars of a to the first j of b.
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let change = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (d[i - 1][j - 1] + change)
                .min(d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = best;
        }
    }
    d[a.len()][b.len()]
}

/// The builtin closest to a mistyped name, if one is close.
pub(crate) fn closest(word: &str) -> Option<&'static str> {
    // Only short names: a long one is never a typo of a builtin.
    if word.chars().count() > 16 {
        return None;
    }
    let most = if word.chars().count() <= 5 { 1 } else { 2 };
    // The fewest edits win, then the longest shared start (`ech` is `echo`).
    let shared = |c: &str| {
        word.chars()
            .zip(c.chars())
            .take_while(|(a, b)| a == b)
            .count()
    };
    builtins::first_words()
        .map(|c| (distance(word, c), std::cmp::Reverse(shared(c)), c))
        .filter(|&(d, ..)| d <= most)
        .min()
        .map(|(.., c)| c)
}

struct Parser<'a> {
    toks: Vec<Token>,
    pos: usize,
    depth: usize,
    /// An empty span at the end of the line.
    end: Span,
    apps: &'a [String],
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos).map(|t| &t.tok)
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn next(&mut self) -> Option<Tok> {
        let tok = self.toks.get(self.pos).map(|t| t.tok.clone());
        self.pos += 1;
        tok
    }

    /// The span of the next token, or the end of the line.
    fn here(&self) -> Span {
        self.toks.get(self.pos).map_or(self.end, |t| t.span)
    }

    /// The span of the token just taken.
    fn last(&self) -> Span {
        self.pos
            .checked_sub(1)
            .and_then(|i| self.toks.get(i))
            .map_or(self.end, |t| t.span)
    }

    fn peek_word(&self) -> Option<&str> {
        match self.peek() {
            Some(Tok::Word(w)) => Some(w),
            _ => None,
        }
    }

    /// An error about the next token.
    fn unexpected(&self, message: &str) -> Error {
        Error::new(name::UNEXPECTED, message)
            .label("unexpected")
            .at(self.here())
    }

    /// Go one level deeper. Every caller undoes it with [`Parser::leave`].
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn enter(&mut self) -> Result<(), Error> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(too_deep());
        }
        Ok(())
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn leave(&mut self, levels: usize) {
        self.depth -= levels;
    }

    /// True at the end of a pipeline: the end of the line, `;`, `)` or `}`.
    fn at_pipeline_end(&self) -> bool {
        matches!(
            self.peek(),
            None | Some(Tok::RParen | Tok::RBrace | Tok::Semi)
        )
    }

    /// True at the end of an element: the end of a pipeline, or `|`.
    fn at_element_end(&self) -> bool {
        self.at_pipeline_end() || matches!(self.peek(), Some(Tok::Pipe))
    }

    /// A pipeline and its height.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn pipeline(&mut self) -> Result<(Pipeline, usize), Error> {
        let mut elements = Vec::new();
        let mut height = 0;
        loop {
            if self.at_element_end() {
                let pipe = self.last();
                return Err(match self.peek() {
                    Some(Tok::Pipe | Tok::Semi) | None if !elements.is_empty() => {
                        Error::new(name::MISSING, "`|` needs a command after it")
                            .label("nothing after this `|`")
                            .at(pipe)
                    }
                    Some(Tok::Pipe) => Error::new(name::MISSING, "`|` needs a command before it")
                        .label("nothing before this `|`")
                        .at(self.here()),
                    _ => Error::new(name::MISSING, "expected a command or a value")
                        .label("expected a command or a value here")
                        .at(self.here()),
                });
            }
            let (element, h) = self.element()?;
            height = height.max(h);
            elements.push(element);
            if !matches!(self.peek(), Some(Tok::Pipe)) {
                break;
            }
            self.pos += 1;
        }
        if !self.at_pipeline_end() {
            let tok = self.peek().map(describe).unwrap_or_default();
            return Err(self.unexpected(&format!("unexpected {tok}")));
        }
        Ok((Pipeline(elements), height))
    }

    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn element(&mut self) -> Result<(Element, usize), Error> {
        if let Some(word) = self.peek_word() {
            let is_literal = literal(word)
                .map_err(|e| Error::new(name::BAD_NUMBER, e).at(self.here()))?
                .is_some();
            if !is_literal && word != "not" {
                let name = word.to_owned();
                let at = self.here();
                self.pos += 1;
                let start = self.pos;
                let (call, h) = self.call(&name, at)?;
                let uses_in = self.toks[start..self.pos]
                    .iter()
                    .any(|t| matches!(&t.tok, Tok::Var { name, .. } if name == "in"));
                return Ok((Element::Call(call, at, uses_in), h));
            }
        }
        let (expr, height) = self.expr(Mode::Normal)?;
        if !self.at_element_end() {
            let tok = self.peek().map(describe).unwrap_or_default();
            return Err(self.unexpected(&format!("unexpected {tok} after a value")));
        }
        Ok((Element::Expr(expr), height))
    }

    /// A call to `name`, whose word is at `at`.
    fn call(&mut self, name: &str, at: Span) -> Result<(Call, usize), Error> {
        match name {
            "echo" => {
                let (args, _, h) = self.args(name, &[])?;
                Ok((Call::Echo(args), lift(h)?))
            }
            "sleep" => {
                let (args, _, h) = self.args(name, &[])?;
                Ok((Call::Sleep(args), lift(h)?))
            }
            "where" => {
                if self.at_element_end() {
                    return Err(Error::new(
                        name::MISSING,
                        "`where` needs a condition, like `where size > 1kb`",
                    )
                    .label("no condition")
                    .at(at));
                }
                let (cond, h) = self.expr(Mode::Row)?;
                if !self.at_element_end() {
                    let tok = self.peek().map(describe).unwrap_or_default();
                    return Err(
                        self.unexpected(&format!("unexpected {tok} in the condition of `where`"))
                    );
                }
                Ok((Call::Where(cond), lift(h)?))
            }
            "each" => self.each(at),
            other if builtins::first_words().any(|w| w == other) => self.builtin(other, at),
            other if self.apps.iter().any(|a| a == other) => self.app(other),
            other if looks_like_number(other) => Err(Error::new(
                name::BAD_NUMBER,
                format!("`{}` is not a number", shown(other)),
            )
            .label("not a number")
            .help("a number is like `1`, `-2`, `1.5`, `.5` or `1e3`; a unit literal like `1kb` or `5sec`")
            .at(at)),
            other => {
                let folder = format!("apps/{other}");
                let installs = self.toks.iter().any(
                    |t| matches!(&t.tok, Tok::Word(w) | Tok::Str(w) if w.contains(&folder)),
                );
                let help = if installs {
                    format!(
                        "the line is read before it runs, so an app it installs is known only \
                         from the next line on; run `{}` there",
                        shown(other)
                    )
                } else {
                    "run `help` to see the commands".to_owned()
                };
                let error = Error::new(
                    name::UNKNOWN_COMMAND,
                    format!("unknown command `{}`", shown(other)),
                )
                .help(help)
                .at(at);
                Err(match closest(other) {
                    Some(near) => error.label(format!("did you mean `{near}`?")),
                    None => error.label("unknown command"),
                })
            }
        }
    }

    /// A call to a builtin from `builtins.rs`, after its first word `word`
    /// (at `at`). A command with subcommands (`date now`) takes its second
    /// word here. A bare word that is an operator (`/`, `*`) is a string
    /// here, so `cd /` and `find *` work.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn builtin(&mut self, word: &str, at: Span) -> Result<(Call, usize), Error> {
        let spec = match builtins::get(word) {
            Some(spec) => spec,
            None => {
                let subs = builtins::subcommands(word);
                let list = subs
                    .iter()
                    .map(|b| format!("`{}`", b.name))
                    .collect::<Vec<_>>()
                    .join(", ");
                let Some(sub) = self.peek_word().map(str::to_owned) else {
                    return Err(Error::new(
                        name::MISSING,
                        format!("`{word}` needs a subcommand: {list}"),
                    )
                    .label("no subcommand")
                    .at(at));
                };
                let full = format!("{word} {sub}");
                match subs.into_iter().find(|b| b.name == full) {
                    Some(spec) => {
                        self.pos += 1;
                        spec
                    }
                    None => {
                        return Err(Error::new(
                            name::UNKNOWN_COMMAND,
                            format!("`{word}` has no subcommand `{}`", shown(&sub)),
                        )
                        .label(format!("expected {list}"))
                        .at(self.here()));
                    }
                }
            }
        };
        let flag_names: Vec<&str> = spec.flags.iter().map(|(f, _)| *f).collect();
        let mut args = Vec::new();
        let mut set = Vec::new();
        let mut block = None;
        let mut height = 0;
        while !self.at_element_end() {
            self.no_short_flag(spec.name, &flag_names)?;
            if let Some(flag) = self.flag(spec.name, &flag_names)? {
                set.push(flag);
                continue;
            }
            if spec.block && self.block_next() && block.is_none() {
                let (b, h) = self.block()?;
                height = height.max(h);
                block = Some(b);
                continue;
            }
            if let Some(w) = self.peek_word().filter(|w| Op::from_word(w).is_some()) {
                let expr = Expr {
                    kind: Kind::Lit(Value::String(w.to_owned())),
                    span: self.here(),
                };
                self.pos += 1;
                args.push(expr);
                continue;
            }
            let (arg, h) = self.term(Mode::Normal)?;
            height = height.max(h);
            args.push(arg);
        }
        Ok((
            Call::Builtin {
                name: spec.name,
                args,
                flags: set,
                block,
            },
            lift(height)?,
        ))
    }

    /// The arguments of a call to the app `name`, after its name. As for a
    /// builtin, a bare operator word is a string.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn app(&mut self, name: &str) -> Result<(Call, usize), Error> {
        let mut args = Vec::new();
        let mut height = 0;
        while !self.at_element_end() {
            if let Some(flag) = self
                .peek_word()
                .and_then(|w| w.strip_prefix("--"))
                .filter(|f| !f.is_empty())
            {
                let span = self.here();
                // `--top=5`, as in Nushell: the flag, then its value. The
                // text after `=` is read as tokens of its own, so the value
                // is any argument: `--top=$x`, `--name="a b"` (the quoted
                // string is the next token) or `--verbose=false`.
                if let Some((name, value)) = flag.split_once('=')
                    && !name.is_empty()
                {
                    let (name, value) = (name.to_owned(), value.to_owned());
                    let cut = span.start + 2 + name.len() + 1;
                    args.push(AppArg::Flag {
                        name,
                        span: Span::new(span.start, cut - 1),
                        attached: true,
                    });
                    let value = lexer::lex_at(&value, cut, false)?;
                    self.toks.splice(self.pos..=self.pos, value);
                    continue;
                }
                args.push(AppArg::Flag {
                    name: flag.to_owned(),
                    span,
                    attached: false,
                });
                self.pos += 1;
                continue;
            }
            if let Some(w) = self.peek_word().filter(|w| Op::from_word(w).is_some()) {
                args.push(AppArg::Value(Expr {
                    kind: Kind::Lit(Value::String(w.to_owned())),
                    span: self.here(),
                }));
                self.pos += 1;
                continue;
            }
            let (arg, h) = self.term(Mode::Normal)?;
            height = height.max(h);
            args.push(AppArg::Value(arg));
        }
        Ok((
            Call::App {
                name: name.to_owned(),
                args,
            },
            lift(height)?,
        ))
    }

    /// `each [--keep-empty] { |it| … }`, after `each` (at `at`).
    fn each(&mut self, at: Span) -> Result<(Call, usize), Error> {
        let mut keep_empty = false;
        let mut block = None;
        let mut height = 0;
        while !self.at_element_end() {
            self.no_short_flag("each", &["keep-empty"])?;
            if let Some(flag) = self.flag("each", &["keep-empty"])? {
                keep_empty |= flag == "keep-empty";
            } else if matches!(self.peek(), Some(Tok::LBrace)) && block.is_none() {
                let (b, h) = self.block()?;
                height = h;
                block = Some(b);
            } else {
                let tok = self.peek().map(describe).unwrap_or_default();
                return Err(self.unexpected(&format!("`each` takes one block, not {tok}")));
            }
        }
        match block {
            Some(block) => Ok((Call::Each { block, keep_empty }, lift(height)?)),
            None => Err(Error::new(
                name::MISSING,
                "`each` needs a block, like `each { |it| $it }`",
            )
            .label("no block")
            .at(at)),
        }
    }

    /// If the next token is a flag (`--name`), take it and return its name.
    /// A flag that `cmd` does not have is an error.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn flag(&mut self, cmd: &str, flags: &[&str]) -> Result<Option<String>, Error> {
        let Some(name) = self.peek_word().and_then(|w| w.strip_prefix("--")) else {
            return Ok(None);
        };
        if name.is_empty() {
            return Ok(None);
        }
        if !flags.contains(&name) {
            return Err(Error::new(
                name::BAD_FLAG,
                format!("`{cmd}` has no flag `--{}`", shown(name)),
            )
            .label("unknown flag")
            .at(self.here()));
        }
        let name = name.to_owned();
        self.pos += 1;
        Ok(Some(name))
    }

    /// A bare word like `-r` or `-rf` is a POSIX short flag, and drsh's
    /// flags are long: fail with a hint toward the long flags, such as
    /// `--recursive`. (Quote it, `"-r"`, to pass the text.)
    fn no_short_flag(&self, cmd: &str, flags: &[&str]) -> Result<(), Error> {
        let Some(letters) = self
            .peek_word()
            .and_then(|w| w.strip_prefix('-'))
            .filter(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphabetic()))
        else {
            return Ok(());
        };
        // Each letter names the one long flag that starts with it.
        let long: Option<Vec<String>> = letters
            .chars()
            .map(|c| {
                let mut found = flags.iter().filter(|f| f.starts_with(c));
                match (found.next(), found.next()) {
                    (Some(f), None) => Some(format!("--{f}")),
                    _ => None,
                }
            })
            .collect();
        let error = Error::new(
            name::BAD_FLAG,
            format!("`{cmd}` has no flag `-{}`", shown(letters)),
        )
        .at(self.here());
        Err(match long {
            Some(long) => error
                .label(format!("did you mean `{}`?", long.join(" ")))
                .help("drsh flags are long, as in Nushell's long form: write the whole name after `--`"),
            None if flags.is_empty() => error
                .label("unknown flag")
                .help(format!("`{cmd}` has no flags; quote text that starts with `-`, like \"-{}\"", shown(letters))),
            None => error.label("unknown flag").help(format!(
                "drsh flags are long: {}",
                flags
                    .iter()
                    .map(|f| format!("`--{f}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        })
    }

    /// Positional arguments and flags, up to the end of the element.
    fn args(
        &mut self,
        cmd: &str,
        flags: &[&str],
    ) -> Result<(Vec<Expr>, Vec<String>, usize), Error> {
        let mut args = Vec::new();
        let mut height = 0;
        let mut set = Vec::new();
        while !self.at_element_end() {
            match self.flag(cmd, flags)? {
                Some(flag) => set.push(flag),
                None => {
                    let (arg, h) = self.term(Mode::Normal)?;
                    height = height.max(h);
                    args.push(arg);
                }
            }
        }
        Ok((args, set, height))
    }

    /// Is the next `{` a block, where a block or a value may go? It is a
    /// block if `|` follows it (`{ |it| … }`), or if it does not read as a
    /// record (`{}`, `{a: 1}`): `{ $in + 1 }` is a block, as in Nushell.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn block_next(&self) -> bool {
        let tok = |i: usize| self.toks.get(self.pos + i).map(|t| &t.tok);
        if !matches!(tok(0), Some(Tok::LBrace)) {
            return false;
        }
        match tok(1) {
            Some(Tok::Pipe) => true,
            None | Some(Tok::RBrace) => false,
            Some(Tok::Word(_) | Tok::Str(_)) => !matches!(tok(2), Some(Tok::Colon)),
            Some(_) => true,
        }
    }

    /// A block and the height of its body.
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn block(&mut self) -> Result<(Block, usize), Error> {
        // The caller saw `{`.
        let open = self.here();
        self.pos += 1;
        self.enter()?;
        let param = if matches!(self.peek(), Some(Tok::Pipe)) {
            let at = self.toks.get(self.pos + 1).map_or(self.end, |t| t.span);
            match (self.next(), self.next(), self.next()) {
                (Some(Tok::Pipe), Some(Tok::Word(w)), Some(Tok::Pipe)) if w == "in" => {
                    return Err(reserved_in(at));
                }
                (Some(Tok::Pipe), Some(Tok::Word(w)), Some(Tok::Pipe)) if is_identifier(&w) => {
                    Some(w)
                }
                _ => {
                    return Err(Error::new(
                        name::SYNTAX,
                        "a block parameter is one name between bars, like `{ |it| $it }`",
                    )
                    .label("expected `|name|` after this `{`")
                    .at(open));
                }
            }
        } else {
            None
        };
        let start = self.pos;
        let (body, height) = self.statements()?;
        let uses_in = self.toks[start..self.pos]
            .iter()
            .any(|t| matches!(&t.tok, Tok::Var { name, .. } if name == "in"));
        match self.next() {
            Some(Tok::RBrace) => {}
            _ => {
                return Err(Error::new(name::UNCLOSED, "a block has no closing `}`")
                    .label("this `{` is not closed")
                    .at(open));
            }
        }
        self.leave(1);
        Ok((
            Block {
                param,
                body,
                uses_in,
            },
            height,
        ))
    }

    /// An expression with operators: `or` binds loosest, then `and`, `not`,
    /// comparisons, `+ -`, and `* /`. It is read with explicit stacks
    /// (shunting yard), so only the values in it recurse. Each operator is
    /// one level of depth, because it is one level of the tree. Every value
    /// on the stack carries its height, so a left-nested chain is counted.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn expr(&mut self, mode: Mode) -> Result<(Expr, usize), Error> {
        let start_depth = self.depth;
        let mut values: Vec<(Expr, usize)> = Vec::new();
        // `None` is a prefix `not`, with the span of the word.
        let mut ops: Vec<(Option<Op>, Span)> = Vec::new();
        // In a row condition, the right side of a comparison, up to the next
        // `and` or `or`, reads bare words as strings, as in Nushell:
        // `where type == dir`, `where name == a + b`.
        let mut right = false;
        loop {
            // A value, after any number of `not`.
            while self.peek_word() == Some("not") {
                ops.push((None, self.here()));
                self.pos += 1;
                self.enter()?;
            }
            values.push(self.term(if right { Mode::Normal } else { mode })?);
            let Some(op) = self.peek_word().and_then(Op::from_word) else {
                break;
            };
            if op.is_comparison() {
                right = true;
            } else if matches!(op, Op::And | Op::Or) {
                right = false;
            }
            while let Some(&(top, at)) = ops.last() {
                if precedence(top) < precedence(Some(op)) {
                    break;
                }
                if top.is_some_and(Op::is_comparison) && op.is_comparison() {
                    return Err(Error::new(
                        name::SYNTAX,
                        "comparisons do not chain; use `and`, like `a < b and b < c`",
                    )
                    .label("a second comparison")
                    .at(self.here()));
                }
                ops.pop();
                reduce(top, at, &mut values)?;
            }
            ops.push((Some(op), self.here()));
            self.pos += 1;
            self.enter()?;
        }
        while let Some((top, at)) = ops.pop() {
            reduce(top, at, &mut values)?;
        }
        self.depth = start_depth;
        // Each operator took its operands and left one value.
        values.pop().ok_or_else(|| {
            Error::new(name::MISSING, "expected a value")
                .label("expected a value here")
                .at(self.here())
        })
    }

    /// One value with no operators around it. Each kind of value has its own
    /// function, so the frame that recurses stays small.
    fn term(&mut self, mode: Mode) -> Result<(Expr, usize), Error> {
        let at = self.here();
        let leaf = |kind: Kind| Ok((Expr { kind, span: at }, 0));
        match self.next() {
            None => Err(
                Error::new(name::MISSING, "expected a value at the end of the line")
                    .label("expected a value")
                    .at(at),
            ),
            Some(Tok::Str(s)) => leaf(Kind::Quoted(s)),
            Some(Tok::Var { name, path }) => leaf(Kind::Var { name, path }),
            Some(Tok::Word(w)) => word(w, mode, at).map(|e| (e, 0)),
            Some(Tok::LParen) => self.sub(at),
            Some(Tok::LBracket) => self.list(mode, at),
            Some(Tok::LBrace) => self.record(mode, at),
            Some(other) => Err(Error::new(
                name::UNEXPECTED,
                format!("expected a value, found {}", describe(&other)),
            )
            .label("expected a value")
            .at(at)),
        }
    }

    /// `( … )`, after the `(` at `open`.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn sub(&mut self, open: Span) -> Result<(Expr, usize), Error> {
        self.enter()?;
        let (body, height) = self.statements()?;
        if self.next() != Some(Tok::RParen) {
            return Err(Error::new(name::UNCLOSED, "a `(` has no closing `)`")
                .label("this `(` is not closed")
                .at(open));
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
        let kind = Kind::Sub { body, path };
        Ok((
            Expr {
                kind,
                span: open.to(self.last()),
            },
            lift(height)?,
        ))
    }

    /// `[a, b]`, after the `[` at `open`.
    #[allow(
        clippy::arithmetic_side_effects,
        reason = "ratchet: checked arithmetic and indexing still to do"
    )]
    fn list(&mut self, mode: Mode, open: Span) -> Result<(Expr, usize), Error> {
        self.enter()?;
        let mut items = Vec::new();
        let mut height = 0;
        loop {
            match self.peek() {
                Some(Tok::RBracket) => break,
                None => {
                    return Err(Error::new(name::UNCLOSED, "a `[` has no closing `]`")
                        .label("this `[` is not closed")
                        .at(open));
                }
                Some(Tok::Comma) if !items.is_empty() => {
                    self.pos += 1;
                    if matches!(self.peek(), Some(Tok::Comma)) {
                        return Err(two_commas(self.here()));
                    }
                }
                _ => {
                    let (item, h) = self.term(mode)?;
                    height = height.max(h);
                    items.push(item);
                }
            }
        }
        self.pos += 1;
        self.leave(1);
        let span = open.to(self.last());
        Ok((
            Expr {
                kind: Kind::List(items),
                span,
            },
            lift(height)?,
        ))
    }

    /// `{key: value}`, after the `{` at `open`.
    fn record(&mut self, mode: Mode, open: Span) -> Result<(Expr, usize), Error> {
        self.enter()?;
        let mut fields: Vec<(String, Expr)> = Vec::new();
        let mut height = 0;
        loop {
            let at = self.here();
            let key = match self.next() {
                Some(Tok::RBrace) => break,
                None => {
                    return Err(Error::new(name::UNCLOSED, "a `{` has no closing `}`")
                        .label("this `{` is not closed")
                        .at(open));
                }
                Some(Tok::Comma) if !fields.is_empty() => {
                    if matches!(self.peek(), Some(Tok::Comma)) {
                        return Err(two_commas(self.here()));
                    }
                    continue;
                }
                Some(Tok::Word(w) | Tok::Str(w)) => w,
                Some(tok) => {
                    return Err(Error::new(
                        name::SYNTAX,
                        format!(
                            "a record key must be a word or a string, not {}",
                            describe(&tok)
                        ),
                    )
                    .label("not a key")
                    .at(at));
                }
            };
            if self.next() != Some(Tok::Colon) {
                return Err(Error::new(
                    name::SYNTAX,
                    format!("the record key `{}` needs `:` and a value", shown(&key)),
                )
                .label("expected `:` after this key")
                .at(at));
            }
            if fields.iter().any(|(k, _)| *k == key) {
                return Err(Error::new(
                    name::SYNTAX,
                    format!("the record has the key `{}` twice", shown(&key)),
                )
                .label("this key is already in the record")
                .at(at));
            }
            let (value, h) = self.term(mode)?;
            height = height.max(h);
            fields.push((key, value));
        }
        self.leave(1);
        let span = open.to(self.last());
        Ok((
            Expr {
                kind: Kind::Record(fields),
                span,
            },
            lift(height)?,
        ))
    }
}

/// A bare word at `at` in a value position: a literal, or else a string (or,
/// in a row condition, a column).
fn word(w: String, mode: Mode, at: Span) -> Result<Expr, Error> {
    let expr = |kind: Kind| Expr { kind, span: at };
    if let Some(value) =
        literal(&w).map_err(|e| Error::new(name::BAD_NUMBER, e).label("too big").at(at))?
    {
        return Ok(expr(Kind::Lit(value)));
    }
    if Op::from_word(&w).is_some() || w == "not" {
        return Err(Error::new(
            name::UNEXPECTED,
            format!("expected a value, found `{}`", shown(&w)),
        )
        .label("expected a value")
        .at(at));
    }
    match mode {
        Mode::Normal => Ok(expr(Kind::Lit(Value::String(w)))),
        Mode::Row => column(&w)
            .map(|path| expr(Kind::Column(path)))
            .map_err(|e| e.at(at)),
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

/// A comma right after a comma: `[1, , 2]`.
fn two_commas(at: Span) -> Error {
    Error::new(name::SYNTAX, "two commas in a row; write one between items")
        .label("a second comma")
        .at(at)
}

/// `in` cannot be bound: `$in` is always the input.
fn reserved_in(at: Span) -> Error {
    Error::new(
        name::SYNTAX,
        "`in` is a reserved name: `$in` is always the input of a block or a pipeline step",
    )
    .label("reserved name")
    .help("choose another name, like `x`")
    .at(at)
}

fn too_deep() -> Error {
    Error::whole(
        name::TOO_DEEP,
        format!("the line is nested too deep (the limit is {MAX_DEPTH} levels)"),
    )
}

/// A node whose children are `children` high is one higher. Past
/// [`MAX_DEPTH`] the line is too deep: this is what bounds the tree.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
fn lift(children: usize) -> Result<usize, Error> {
    if children >= MAX_DEPTH {
        return Err(too_deep());
    }
    Ok(children + 1)
}

/// Apply the operator on top of the stack (its word at `at`) to the values
/// on top of theirs.
fn reduce(op: Option<Op>, at: Span, values: &mut Vec<(Expr, usize)>) -> Result<(), Error> {
    let right = values.pop();
    let node = match (op, right) {
        (None, Some((inner, h))) => {
            let span = at.to(inner.span);
            (
                Expr {
                    kind: Kind::Not(Box::new(inner)),
                    span,
                },
                lift(h)?,
            )
        }
        (Some(op), Some((right, rh))) => match values.pop() {
            Some((left, lh)) => {
                let span = left.span.to(right.span);
                (
                    Expr {
                        kind: Kind::Binary(op, Box::new(left), Box::new(right)),
                        span,
                    },
                    lift(lh.max(rh))?,
                )
            }
            // An infix operator always follows a value, so there is a left.
            None => (right, rh),
        },
        // Every operator is pushed after a value or before one.
        (_, None) => return Ok(()),
    };
    values.push(node);
    Ok(())
}

/// A row condition's bare identifier, with an optional path: `size`,
/// `meta.tags.0`.
fn column(word: &str) -> Result<Vec<Member>, Error> {
    let mut parts = word.split('.');
    let first = parts.next().unwrap_or_default();
    if !is_identifier(first) {
        return Err(Error::new(
            name::SYNTAX,
            format!(
                "`{}` is not a column name; quote a string, like \"{}\"",
                shown(word),
                shown(word)
            ),
        )
        .label("not a column name"));
    }
    let mut path = vec![Member::Name(first.to_owned())];
    for part in parts {
        if part.is_empty() {
            return Err(Error::new(
                name::SYNTAX,
                format!("`{}` is not a column path", shown(word)),
            )
            .label("not a column path"));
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

/// Does `word` start like a number: a digit, or `.` and a digit, after an
/// optional `-`?
fn looks_like_number(word: &str) -> bool {
    let digits = word.strip_prefix('-').unwrap_or(word);
    let digits = digits.strip_prefix('.').unwrap_or(digits);
    digits.starts_with(|c: char| c.is_ascii_digit())
}

/// The literal a bare word spells, if it is one: `true`, `false`, `null`, an
/// int, a float or a unit literal. A number that does not fit is an error.
#[allow(
    clippy::arithmetic_side_effects,
    reason = "ratchet: checked arithmetic and indexing still to do"
)]
pub fn literal(word: &str) -> Result<Option<Value>, String> {
    match word {
        "true" => return Ok(Some(Value::Bool(true))),
        "false" => return Ok(Some(Value::Bool(false))),
        "null" => return Ok(Some(Value::Nothing)),
        _ => {}
    }
    let digits = word.strip_prefix('-').unwrap_or(word);
    if !looks_like_number(word) {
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
    // An exponent, as in Nushell: `1e3`, `1.5E-3`. It makes a float.
    let exponent = unit
        .strip_prefix(['e', 'E'])
        .map(|e| e.strip_prefix(['+', '-']).unwrap_or(e))
        .is_some_and(|e| !e.is_empty() && e.bytes().all(|b| b.is_ascii_digit()));
    if exponent {
        return word
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(|f| Some(Value::Float(f)))
            .ok_or_else(too_big);
    }
    if unit.is_empty() {
        if dots == 0 {
            return number
                .parse::<i64>()
                .map(|n| Some(Value::Int(n)))
                .map_err(|_| too_big());
        }
        return number
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(|f| Some(Value::Float(f)))
            .ok_or_else(too_big);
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
            let x = (f * crate::value::widen(scale)).round();
            (x.abs() < 9.0e18).then_some(x as i64)
        })
    };
    amount.map(|n| Some(make(n))).ok_or_else(too_big)
}
