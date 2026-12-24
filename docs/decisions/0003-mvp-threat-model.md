# 0003 · An MVP threat model sets the review bar

- Status: Accepted
- Date: 2026-12-04
- Deciders: Danny (with the orchestrator)
- Related: PRD §11; docs/repo/threat-model.md; .claude/skills/dream-review;
  ROADMAP F3-03, F4

## Context

Reviewers in the build loop test each item hard, which is the purpose of the
loop. They had no threat model, so they treated every finding like a hostile
multi-user server problem. Examples are a crafted line that stops the server,
or many sessions that exhaust memory. Some items went through four review
rounds, and the loop slowed down on findings that do not matter for a
single-user tool on localhost.

The opposite mistake is also costly: data loss, wrong results and sandbox
escapes must never ship, and agents will soon run code inside Dream.

## Decision

`docs/repo/threat-model.md` defines who Dream trusts in the MVP and three
severity levels:

- **The setting.** One user runs `dream` on their own machine. The page and
  the agent port listen on localhost.
- **Untrusted code.** Lines and apps from the user or the user's agents are
  untrusted: they can be wrong or hostile.
- **P0, blocks the item:** untrusted code gains authority, or data is
  corrupted or lost. Examples: host I/O, calling `sys` from app code,
  changing a sealed builtin, corrupting saved values, a crash that loses
  data.
- **P1, blocks the item:** wrong results, broken determinism, an unmet spec
  bullet, or a session that must reconnect to recover.
- **P2, does not block:** denial of service from the user's own input when no
  data is lost, resource caps, and polish.

Reviewers list P2s under a fixed heading. The orchestrator copies them into a
hardening backlog. Item F3-03 clears that backlog before F4 opens the agent
port, because F4 raises the exposure. Danny may move a backlog row past the
MVP, with a reason.

## Alternatives

- **No threat model; block on everything.** The bar is safest, but reviews
  take three or four rounds on findings that do not matter for this setting.
  Rejected.
- **Lower the bar overall.** This would let data loss or escapes through.
  Rejected.
- **Fix P2s within each item.** Each item grows in scope and the loop slows.
  Rejected, because one hardening pass before F4 is cheaper.

## Consequences

- Items with only P2 findings merge, so the loop moves faster.
- The backlog grows and must be cleared in F3-03. It is a real work item, not
  a place where findings are forgotten.
- When Dream leaves localhost (remote access, multiple users, PRD §11 in
  full), this record is superseded by a stricter model.
