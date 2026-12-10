//! How deep `main.ts` nests, counted on its text before oxc parses it.
//!
//! oxc parses by recursive descent with no depth check, and in
//! `engine.wasm` each level takes room on the browser's own stack. So an
//! app whose source nests past [`MAX_NESTING`] does not compile, in the
//! native build and in the browser alike (see "Browser build" in
//! `docs/repo/architecture.md`).
//!
//! The count is one level for each open bracket (`(`, `[`, `{` and a
//! template's `${`), and one for each token that makes the parser recurse
//! without a bracket: prefix operators (`!`, `~`, unary `+` and `-`,
//! `typeof`, `void`, `delete`, `await`, `new`, `yield`, `keyof`), the
//! right-associative ones (`=` and the compound assignments, `=>`, `**`,
//! `?` and `:`), `<` (type arguments) and the statements that take one
//! statement (`if`, `for`, `while`, `do`, `with`). Those tokens count until
//! their expression ends: at `;`, `,`, the bracket that holds them, or a
//! line break after a value.

/// The deepest an app's `main.ts` may nest, counted as this module says.
/// The browser's stack ends inside oxc from about 700 (nested function
/// expressions, in Chromium), and QuickJS's own check stops most shapes
/// from 200 to 400.
pub const MAX_NESTING: usize = 256;

/// The byte offset in `text` where it first nests past [`MAX_NESTING`].
pub fn too_deep(text: &str) -> Option<usize> {
    let mut scan = Scan::new(text.as_bytes());
    scan.run().err()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Prev {
    Operand,
    Operator,
    BlockEnd,
}

struct Level {
    chain: usize,
    header: bool,
    template: bool,
}

struct Scan<'a> {
    bytes: &'a [u8],
    at: usize,
    start: usize,
    levels: Vec<Level>,
    depth: usize,
    prev: Prev,
    header_next: bool,
    after_dot: bool,
    line_break: bool,
}

const CHAINS: [&str; 12] = [
    "typeof", "void", "delete", "await", "new", "yield", "keyof", "if", "for", "while", "do",
    "with",
];
const HEADERS: [&str; 4] = ["if", "for", "while", "with"];
const BEFORE_VALUE: [&str; 9] = [
    "return",
    "case",
    "throw",
    "in",
    "of",
    "instanceof",
    "else",
    "extends",
    "satisfies",
];
const PUNCTUATORS: [&str; 49] = [
    ">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=", "=>", "==", "!=",
    "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=", "-=", "*=", "%=", "&=", "|=", "^=", "**",
    "<<", ">>", "=", "!", "~", "+", "-", "*", "%", "&", "|", "^", "<", ">", "?", ":", ".", "@",
    "#",
];
const ASSOCIATIVE: [&str; 20] = [
    "=", "+=", "-=", "*=", "%=", "&=", "|=", "^=", "**=", "<<=", ">>=", ">>>=", "&&=", "||=",
    "??=", "=>", "**", "?", ":", "<",
];

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'\\' | b'#') || b >= 0x80
}

impl<'a> Scan<'a> {
    fn new(bytes: &'a [u8]) -> Scan<'a> {
        Scan {
            bytes,
            at: 0,
            start: 0,
            levels: vec![Level {
                chain: 0,
                header: false,
                template: false,
            }],
            depth: 0,
            prev: Prev::Operator,
            header_next: false,
            after_dot: false,
            line_break: false,
        }
    }

    fn peek(&self, ahead: usize) -> u8 {
        self.bytes.get(self.at + ahead).copied().unwrap_or(0)
    }

    fn check(&self) -> Result<(), usize> {
        if self.depth > MAX_NESTING {
            Err(self.start)
        } else {
            Ok(())
        }
    }

    fn chain(&mut self) -> Result<(), usize> {
        if let Some(level) = self.levels.last_mut() {
            level.chain += 1;
            self.depth += 1;
        }
        self.check()
    }

    fn end_chain(&mut self) {
        if let Some(level) = self.levels.last_mut() {
            self.depth -= level.chain;
            level.chain = 0;
        }
    }

    fn open(&mut self, header: bool, template: bool) -> Result<(), usize> {
        self.levels.push(Level {
            chain: 0,
            header,
            template,
        });
        self.depth += 1;
        self.prev = Prev::Operator;
        self.check()
    }

    fn close(&mut self) -> Option<Level> {
        if self.levels.len() < 2 {
            return None;
        }
        let level = self.levels.pop()?;
        self.depth -= 1 + level.chain;
        Some(level)
    }

    fn run(&mut self) -> Result<(), usize> {
        while self.at < self.bytes.len() {
            let b = self.bytes[self.at];
            match b {
                b'\n' | b'\r' => {
                    self.line_break = true;
                    self.at += 1;
                }
                b' ' | b'\t' | 0x0b | 0x0c => self.at += 1,
                b'/' if self.peek(1) == b'/' => self.line_comment(),
                b'/' if self.peek(1) == b'*' => self.block_comment(),
                _ => self.token(b)?,
            }
        }
        Ok(())
    }

    fn line_comment(&mut self) {
        while self.at < self.bytes.len() && self.bytes[self.at] != b'\n' {
            self.at += 1;
        }
    }

    fn block_comment(&mut self) {
        self.at += 2;
        while self.at < self.bytes.len() && !(self.peek(0) == b'*' && self.peek(1) == b'/') {
            if self.bytes[self.at] == b'\n' {
                self.line_break = true;
            }
            self.at += 1;
        }
        self.at = (self.at + 2).min(self.bytes.len());
    }

    fn token(&mut self, b: u8) -> Result<(), usize> {
        if self.line_break && self.prev != Prev::Operator {
            self.end_chain();
        }
        self.line_break = false;
        self.start = self.at;
        let after_dot = std::mem::replace(&mut self.after_dot, false);
        let header_next = std::mem::replace(&mut self.header_next, false);
        match b {
            b'\'' | b'"' => self.string(b),
            b'`' => {
                self.at += 1;
                self.template()?;
            }
            b'0'..=b'9' => self.number(),
            b'.' if self.peek(1).is_ascii_digit() => self.number(),
            b'(' | b'[' | b'{' => {
                self.at += 1;
                self.open(b == b'(' && header_next, false)?;
            }
            b')' | b']' | b'}' => {
                self.at += 1;
                match self.close() {
                    Some(level) if level.template => self.template()?,
                    Some(level) if level.header => self.prev = Prev::Operator,
                    _ if b == b'}' => self.prev = Prev::BlockEnd,
                    _ => self.prev = Prev::Operand,
                }
            }
            b';' | b',' => {
                self.at += 1;
                self.end_chain();
                self.prev = Prev::Operator;
            }
            b'/' if self.prev == Prev::Operand => {
                self.at += 1;
                self.prev = Prev::Operator;
                if self.peek(0) == b'=' {
                    self.at += 1;
                    self.chain()?;
                }
            }
            b'/' => self.regex(),
            _ if is_word_byte(b) && b != b'#' || b == b'#' && is_word_byte(self.peek(1)) => {
                self.word(after_dot, header_next)?;
            }
            _ => self.punctuator()?,
        }
        Ok(())
    }

    fn string(&mut self, quote: u8) {
        self.at += 1;
        while self.at < self.bytes.len() {
            match self.bytes[self.at] {
                b'\\' => self.at += 2,
                b'\n' => break,
                c if c == quote => {
                    self.at += 1;
                    break;
                }
                _ => self.at += 1,
            }
        }
        self.at = self.at.min(self.bytes.len());
        self.prev = Prev::Operand;
    }

    fn template(&mut self) -> Result<(), usize> {
        while self.at < self.bytes.len() {
            match self.bytes[self.at] {
                b'\\' => self.at += 2,
                b'`' => {
                    self.at += 1;
                    self.prev = Prev::Operand;
                    return Ok(());
                }
                b'$' if self.peek(1) == b'{' => {
                    self.at += 2;
                    return self.open(false, true);
                }
                _ => self.at += 1,
            }
        }
        self.at = self.at.min(self.bytes.len());
        self.prev = Prev::Operand;
        Ok(())
    }

    fn regex(&mut self) {
        self.at += 1;
        let mut class = false;
        while self.at < self.bytes.len() {
            match self.bytes[self.at] {
                b'\\' => self.at += 2,
                b'\n' => break,
                b'[' => {
                    class = true;
                    self.at += 1;
                }
                b']' => {
                    class = false;
                    self.at += 1;
                }
                b'/' if !class => {
                    self.at += 1;
                    break;
                }
                _ => self.at += 1,
            }
        }
        while self.at < self.bytes.len() && self.bytes[self.at].is_ascii_alphabetic() {
            self.at += 1;
        }
        self.at = self.at.min(self.bytes.len());
        self.prev = Prev::Operand;
    }

    fn number(&mut self) {
        let hex = self.peek(0) == b'0' && matches!(self.peek(1), b'x' | b'X');
        self.at += 1;
        while self.at < self.bytes.len() {
            let c = self.bytes[self.at];
            let exponent_sign =
                !hex && matches!(c, b'+' | b'-') && matches!(self.bytes[self.at - 1], b'e' | b'E');
            if c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || exponent_sign {
                self.at += 1;
            } else {
                break;
            }
        }
        self.prev = Prev::Operand;
    }

    fn word(&mut self, after_dot: bool, header_next: bool) -> Result<(), usize> {
        let start = self.at;
        self.at += 1;
        while self.at < self.bytes.len() && is_word_byte(self.bytes[self.at]) {
            self.at += 1;
        }
        let word = std::str::from_utf8(&self.bytes[start..self.at]).unwrap_or("");
        if after_dot {
            self.prev = Prev::Operand;
            return Ok(());
        }
        if CHAINS.contains(&word) {
            self.prev = Prev::Operator;
            self.header_next = HEADERS.contains(&word) || word == "await" && header_next;
            return self.chain();
        }
        self.prev = if BEFORE_VALUE.contains(&word) {
            Prev::Operator
        } else {
            Prev::Operand
        };
        Ok(())
    }

    fn punctuator(&mut self) -> Result<(), usize> {
        let rest = &self.bytes[self.at..];
        let Some(&found) = PUNCTUATORS.iter().find(|p| rest.starts_with(p.as_bytes())) else {
            self.at += 1;
            self.prev = Prev::Operator;
            return Ok(());
        };
        let found = if found == "?." && self.peek(2).is_ascii_digit() {
            "?"
        } else {
            found
        };
        self.at += found.len();
        let operand = self.prev != Prev::Operator;
        match found {
            "!" | "++" | "--" if operand => {
                self.prev = Prev::Operand;
                Ok(())
            }
            "+" | "-" if operand => {
                self.prev = Prev::Operator;
                Ok(())
            }
            "." | "?." => {
                self.prev = Prev::Operator;
                self.after_dot = true;
                Ok(())
            }
            ">" => {
                self.prev = Prev::Operand;
                Ok(())
            }
            "!" | "++" | "--" | "+" | "-" | "~" | "..." => {
                self.prev = Prev::Operator;
                self.chain()
            }
            _ if ASSOCIATIVE.contains(&found) => {
                self.prev = Prev::Operator;
                self.chain()
            }
            _ => {
                self.prev = Prev::Operator;
                Ok(())
            }
        }
    }
}
