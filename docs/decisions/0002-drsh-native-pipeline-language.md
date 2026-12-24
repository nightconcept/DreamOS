# 0002 · drsh is a native pipeline language; TypeScript is for apps only

- Status: Accepted
- Date: 2026-12-04
- Deciders: Danny (with the orchestrator)
- Related: PRD §4, §5, §12, §23 (revision 3); docs/repo/drsh.md; ROADMAP F2,
  F5; [0003](0003-mvp-threat-model.md)

## Context

The first drsh design ran TypeScript underneath. Every command was a
TypeScript function in a sealed stdlib. The Nushell-style syntax was rewritten
into TypeScript calls. Every shell line ran through oxc and QuickJS, in a
fresh sandbox, together with Dream's own glue code.

Building that runtime (item F2-02, first design) took three review rounds.
Each round found real bugs, and most of them came from the shape of the
design, not from QuickJS:

- a deeply nested line crashed oxc's parser and killed the whole server
- line code could read the real clock
- a line that patched a built-in (`Object.is`, `BigInt`) corrupted the saved
  variables
- large variables broke every later line
- `enum` panicked the session thread

Each typed line was attack surface. The binary doubled in size, and the cold
build time tripled. The coreutils gained nothing from being TypeScript,
because Danny had already sealed them as a fixed reference.

## Decision

- **drsh is a Nushell-style pipeline language.** It is parsed and evaluated
  natively in Rust inside `crates/drsh`. The grammar covers commands, flags,
  pipes, literals, unit literals, lists, records, `let` and `$x`, column
  paths, subexpressions, `where` conditions and `each` blocks. It has explicit
  limits on depth, input size and work.
- **It is a shell grammar, not a general-purpose language.** It has no loops,
  no function definitions and no modules. That keeps it inside PRD §4 ("no
  custom language") and §12 ("native command syntax").
- **The coreutils are Rust builtins.** They are sealed by being compiled in.
  No app can take a builtin's name.
- **Session variables are `Value`s kept in Rust.**
- **TypeScript is for userland apps only** (`/apps/<name>/main.ts`). They run
  in the QuickJS sandbox when a pipeline calls them, receive copies of their
  inputs, and return a value.

## Alternatives

- **Keep TypeScript per line.** Every line remains attack surface, and the
  glue shares a context with untrusted code. Rejected, since the sealed
  coreutils gained nothing from it.
- **Move only the glue to Rust**, with the TypeScript stdlib in a separate
  context. This shrinks the attack surface, but every line still pays for
  oxc and QuickJS. Rejected.
- **Nushell's own engine as a library.** It is a large dependency with its
  own language growth, and does not fit the `update(state, input, host)`
  actor shape or the wasm32 target. Rejected.

## Consequences

- **Gains:** a typed line never touches the sandbox. Builtins are fast, and
  they are easy to keep replay-safe. Error spans come straight from the
  parser. drsh and the builtins compile to wasm directly, which makes the
  browser build (F7) simpler.
- **Losses:** we write and maintain the parser and evaluator. Users cannot
  type TypeScript at the prompt; a `ts { … }` block or a REPL mode can come
  later if wanted.
- **The first runtime is kept, not lost.** Its sandbox hardening is on branch
  `app-runtime/base`. F2-06 reuses it for apps, with reviews F2-06-pre-r1 and
  F2-06-pre-r2.
