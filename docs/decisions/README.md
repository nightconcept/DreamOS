# Decision records

A decision record explains one design choice: what was chosen, what else was
considered, and why. The specs (PRD, ROADMAP, spokes) say what Dream is. A
decision record explains how we got there, so nobody has to argue it again.

## When to write one

Write a record when a choice meets at least two of these conditions:

- It is hard or expensive to reverse.
- It affects more than one crate, feature or document.
- There were real alternatives, and you can name the ones you rejected.
- A future agent or person would likely ask "why not X?"

Do not write a record for:

- choices that an item's "done when" already settles
- small UX choices (put those in the review file)
- facts about the code (put those in the spokes)

## Who writes and who accepts

- Danny accepts every record. Before that, its status is `Proposed`.
- The orchestrator writes a record when Danny makes a design decision in
  conversation.
- A spike item writes one as its deliverable (for example F7-01).
- An implementer that meets a choice the specs do not settle reports blocked,
  and the reviewer returns `NEEDS_DANNY`. Agents do not accept their own
  records.

## Format

Name the file `NNNN-short-title.md`. Take the next free number and never
reuse a number. Every record has these sections:

```markdown
# NNNN · Title

- Status: Proposed | Accepted | Superseded by NNNN
- Date: YYYY-MM-DD
- Deciders: Danny (with the orchestrator)
- Related: PRD §…, ROADMAP items, other records

## Context
The problem and the forces at work. Two or three short paragraphs.

## Decision
What we do, stated plainly.

## Alternatives
Each option we rejected, and why.

## Consequences
What gets easier, what gets harder, and what we must do next.
```

Keep records short: one screen is ideal, and two screens is the limit.

## Changing a decision

An accepted record does not change. To reverse it, write a new record and set
the old one's status to `Superseded by NNNN`. A typo fix or a broken link may
be edited in place.

## Index

| No. | Title | Status |
|---|---|---|
| [0001](0001-storage.md) | Storage and versions: journal plus a Merkle state tree in SQLite | Accepted |
| [0002](0002-drsh-native-pipeline-language.md) | drsh is a native pipeline language; TypeScript is for apps only | Accepted |
| [0003](0003-mvp-threat-model.md) | An MVP threat model sets the review bar | Accepted |
| [0004](0004-terminal-look-a.md) | Terminal look A, "Ghostty clean": a flat terminal | Accepted |
| [0005](0005-store-trait.md) | Storage behind a `Store` trait with a conformance suite | Accepted |
| [0006](0006-least-surprise-for-llms.md) | Open choices follow the option least surprising to an LLM | Accepted |
| [0007](0007-mvp-is-self-hosting.md) | The MVP is the self-hosting threshold, with a swappable DreamKernel | Accepted |
| [0008](0008-claude-code-outside-through-ports.md) | Claude Code works outside Dream, shown in the chat box, through ports only | Accepted |
| [0009](0009-sealed-source-available-primitives.md) | drsh and the coreutils are sealed, source-available primitives; apps get syscalls | Accepted |
| [0010](0010-one-computer-per-person.md) | No multiple users: one computer per person | Accepted |
| [0011](0011-versioned-syscall-abi.md) | A versioned syscall ABI keeps apps working across kernel swaps | Accepted |
| [0012](0012-content-addressed-packages-and-distros.md) | Packages and distros live in a content-addressed store | Accepted |
| [0013](0013-lint-gates-for-architecture.md) | Lint and architecture checks are CI gates | Accepted |
| [0014](0014-typescript-apps-in-the-browser.md) | TypeScript apps in the browser: QuickJS on WASI, not a Web Worker | Accepted |
