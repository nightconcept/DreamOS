//! `main.ts` to plain JS with oxc: check its module parts, strip its types,
//! and keep a map from the JS back to `main.ts` for errors.
//!
//! An app is one file with no imports. It ends with
//! `export default command({ … })`. The compiler turns that export into
//! the plain call `command({ … })`, which records the definition (see
//! `glue.js`). It does this in the TypeScript text, before types are
//! stripped, by putting spaces over `export default` (and over `export`
//! in front of a declaration): every other character keeps its line and
//! column, so a place in the JS maps back to the same place in `main.ts`.

use std::path::{Path, PathBuf};

use drsh::{AppError, Place};
use oxc::allocator::Allocator;
use oxc::ast::ast::{Expression, ModuleDeclaration, Program};
use oxc::codegen::{Codegen, CodegenOptions};
use oxc::diagnostics::OxcDiagnostic;
use oxc::parser::Parser;
use oxc::semantic::SemanticBuilder;
use oxc::span::{GetSpan, SourceType};
use oxc::transformer::{TransformOptions, Transformer};

use crate::nesting::{self, MAX_NESTING};

/// An app, compiled.
pub struct Compiled {
    /// Plain JS, run as a strict global script.
    pub js: String,
    /// The text of `main.ts`, for places.
    source: String,
    /// The source map: (JS line, JS column) to (TS line, TS column), all
    /// 0-based, sorted by the JS place.
    map: Vec<(u32, u32, u32, u32)>,
}

impl Compiled {
    /// The place in `main.ts` for 1-based `line` and `column` of the JS.
    pub fn place(&self, line: u32, column: u32) -> Option<Place> {
        let key = (line.checked_sub(1)?, column.saturating_sub(1));
        let i = self.map.partition_point(|&(l, c, _, _)| (l, c) <= key);
        let &(l, _, sl, sc) = self.map.get(i.checked_sub(1)?)?;
        // A token on an earlier JS line says little about this one.
        if l != key.0 {
            return None;
        }
        let line = usize::try_from(sl).ok()? + 1;
        let text = self.source.lines().nth(line - 1)?;
        // The map counts UTF-16 units; the place counts characters.
        let mut units = 0;
        let mut column = 1;
        for c in text.chars() {
            if units >= sc as usize {
                break;
            }
            units += c.len_utf16();
            column += 1;
        }
        Some(Place { line, column })
    }
}

/// The 1-based place of byte `offset` in `text`.
fn place_of(text: &str, offset: usize) -> Place {
    let head = text.get(..offset.min(text.len())).unwrap_or(text);
    let line = head.matches('\n').count() + 1;
    let start = head.rfind('\n').map_or(0, |i| i + 1);
    Place {
        line,
        column: head[start..].chars().count() + 1,
    }
}

fn syntax(text: &str, message: impl Into<String>, offset: Option<u32>) -> AppError {
    AppError::Syntax {
        message: message.into(),
        at: offset.map(|o| place_of(text, o as usize)),
    }
}

fn definition(text: &str, message: impl Into<String>, offset: Option<u32>) -> AppError {
    AppError::Definition {
        message: message.into(),
        at: offset.map(|o| place_of(text, o as usize)),
    }
}

/// The first error of `diagnostics`, as a syntax error.
fn first_error<'d>(
    text: &str,
    mut errors: impl Iterator<Item = &'d OxcDiagnostic>,
) -> Option<AppError> {
    let e = errors.next()?;
    let offset = e.labels.first().map(|l| l.offset());
    Some(syntax(text, e.message.to_string(), offset))
}

/// Compile `main.ts`.
pub fn compile(text: &str) -> Result<Compiled, AppError> {
    if let Some(offset) = nesting::too_deep(text) {
        return Err(syntax(
            text,
            format!(
                "main.ts nests more than {MAX_NESTING} levels deep here, and an app may nest brackets, blocks and operators at most {MAX_NESTING} levels deep"
            ),
            u32::try_from(offset).ok(),
        ));
    }
    let (script, definer) = unexport(text)?;
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &script, SourceType::ts().with_script(true)).parse();
    if let Some(e) = first_error(text, parsed.diagnostics.errors()) {
        return Err(e);
    }
    let mut program = parsed.program;
    let semantic = SemanticBuilder::new()
        .with_check_syntax_error(true)
        // The enum transform reads the member values this computes; without
        // it, oxc emits wrong reverse mappings (and asserts in debug builds).
        .with_enum_eval(true)
        .build(&program);
    if let Some(e) = first_error(text, semantic.diagnostics.errors()) {
        return Err(e);
    }
    let scoping = semantic.semantic.into_scoping();
    for name in ["command", definer] {
        if let Some(&symbol) = scoping.get_bindings(scoping.root_scope_id()).get(name) {
            let offset = scoping.symbol_span(symbol).start;
            return Err(definition(
                text,
                format!("main.ts declares its own `{name}`, but that name is Dream's: rename it"),
                Some(offset),
            ));
        }
    }
    let ret = Transformer::new(
        &allocator,
        Path::new("main.ts"),
        &TransformOptions::default(),
    )
    .build_with_scoping(scoping, &mut program);
    if let Some(e) = first_error(text, ret.diagnostics.errors()) {
        return Err(e);
    }
    let options = CodegenOptions {
        source_map_path: Some(PathBuf::from("main.ts")),
        ..CodegenOptions::default()
    };
    let out = Codegen::new().with_options(options).build(&program);
    let mut map: Vec<(u32, u32, u32, u32)> = out
        .map
        .map(|m| {
            m.get_tokens()
                .map(|t| {
                    (
                        t.get_dst_line(),
                        t.get_dst_col(),
                        t.get_src_line(),
                        t.get_src_col(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    map.sort_unstable();
    Ok(Compiled {
        js: out.code,
        source: text.to_owned(),
        map,
    })
}

/// `main.ts` with its module parts made plain script, at the same places:
fn unexport(text: &str) -> Result<(String, &'static str), AppError> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, text, SourceType::ts()).parse();
    if let Some(e) = first_error(text, parsed.diagnostics.errors()) {
        return Err(e);
    }
    let mut blanks = Vec::new();
    let mut exported = None;
    check_module(text, &parsed.program, &mut blanks, &mut exported)?;
    let Some(definer) = exported else {
        return Err(definition(
            text,
            "main.ts has no `export default command({ … })`, or `export default app({ … })` for an app with a state",
            None,
        ));
    };
    let mut bytes = text.as_bytes().to_vec();
    for (start, end) in blanks {
        for b in &mut bytes[start as usize..end as usize] {
            if *b != b'\n' && *b != b'\r' {
                *b = b' ';
            }
        }
    }
    // Only whole tokens (ASCII keywords, and whole statements) were
    // replaced, by ASCII spaces, so the text is still UTF-8.
    let script =
        String::from_utf8(bytes).map_err(|_| syntax(text, "main.ts is not UTF-8 text", None))?;
    Ok((script, definer))
}

fn check_module(
    text: &str,
    program: &Program<'_>,
    blanks: &mut Vec<(u32, u32)>,
    exported: &mut Option<&'static str>,
) -> Result<(), AppError> {
    for stmt in &program.body {
        let Some(module) = stmt.as_module_declaration() else {
            continue;
        };
        let span = module.span();
        match module {
            ModuleDeclaration::ImportDeclaration(_)
            | ModuleDeclaration::ExportAllDeclaration(_)
            | ModuleDeclaration::ExportFromDeclaration(_) => {
                return Err(syntax(
                    text,
                    "an app cannot import modules: main.ts is the whole app",
                    Some(span.start),
                ));
            }
            ModuleDeclaration::TSExportAssignment(_)
            | ModuleDeclaration::TSNamespaceExportDeclaration(_) => {
                return Err(definition(
                    text,
                    "an app exports one thing: `export default command({ … })`",
                    Some(span.start),
                ));
            }
            ModuleDeclaration::ExportDefaultDeclaration(export) => {
                let call = export.declaration.as_expression().and_then(|e| match e {
                    Expression::CallExpression(call) => Some(call),
                    _ => None,
                });
                let definer = call.and_then(|c| match &c.callee {
                    Expression::Identifier(id) if id.name == "command" => Some("command"),
                    Expression::Identifier(id) if id.name == "app" => Some("app"),
                    _ => None,
                });
                let (Some(call), Some(definer)) = (call, definer) else {
                    return Err(definition(
                        text,
                        "the default export must be `command({ … })`, or `app({ … })` for an app with a state",
                        Some(span.start),
                    ));
                };
                *exported = Some(definer);
                blanks.push((span.start, call.span.start));
            }
            ModuleDeclaration::ExportDeclaration(_) => {
                // `export` is six bytes.
                blanks.push((span.start, span.start + 6));
            }
            ModuleDeclaration::ExportNamedDeclaration(_) => {
                blanks.push((span.start, span.end));
            }
        }
    }
    Ok(())
}
