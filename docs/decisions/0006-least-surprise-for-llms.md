# 0006 · Open choices follow the option least surprising to an LLM

- Status: Accepted
- Date: 2026-12-05
- Deciders: Danny
- Related: PRD §1 and §13 (AI-native, humans and AI use the same
  interfaces), G5; docs/repo/drsh.md; docs/repo/agent-rules.md;
  .claude/skills/dream-review

## Context

Dream is AI-native: agents operate it through the same shell, commands and
files as humans (PRD §13). Implementers and reviewers keep meeting small
open choices that the specs do not settle. Examples:

- whether `save` overwrites a file
- whether `touch /` is an error
- whether `echo a b` gives a list
- how an error header looks

Danny answers these questions with one rule.

## Decision

When a choice is open, take the option an LLM agent would most likely
predict, so that an agent using Dream for the first time gets it right
without reading the docs. Look for the expected behavior in this order:

1. **Nushell**, because drsh's syntax and data model follow it.
2. **Common POSIX and CLI conventions** (coreutils, GNU, BSD), for names,
   flags and edge cases Nushell does not cover.
3. **Widely used tools in the same area**, such as vite for the startup
   banner, or Starship and Ghostty for terminal look.

Exceptions:

- **The threat model wins.** Never pick a "familiar" behavior that weakens
  safety or loses data. For example, no host filesystem access even if a
  POSIX user would expect it.
- **Danny's explicit decisions win.** These are the records in this folder.
- If the conventions disagree and the choice matters, the reviewer returns
  `NEEDS_DANNY`.

Implementers apply this rule and state their choice in their report.
Reviewers check each UX choice against it. They do not return `NEEDS_DANNY`
for a choice this rule settles.

## Alternatives

- **Ask Danny for every open choice.** The loop stalls on small questions.
  Rejected.
- **Let each implementer choose freely.** Dream becomes inconsistent and
  surprising to agents. Rejected.

## Consequences

- Fewer questions reach Danny, and Dream stays predictable for agents.
- Some choices made earlier get revisited against this rule as they come up.
  For example, `echo a b` joins with spaces because an F2-01 test needs it,
  while Nushell gives a list; F2-05 aligns it.
