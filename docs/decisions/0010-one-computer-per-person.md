# 0010 · No multiple users: one computer per person

- Status: Accepted
- Date: 2026-12-05
- Deciders: Danny
- Related: docs/VISION.md (principle 3, "personal"); PRD §2, §11 (S-01,
  S-04, S-10); [0009](0009-sealed-source-available-primitives.md)

## Context

Unix-style systems share one machine among people, with accounts, file
ownership and permission bits. Dream is personal computing: one person
shapes their own computer. Agents and apps still need limits on what they may
do. Those limits are about authority, not about whose files are whose.

## Decision

- **No user accounts and no multi-user model.** Dream has no file ownership,
  no `chmod` and no logins between people.
- **One computer per person.** Each computer is its own directory,
  `DREAM_HOME/computers/<name>/`, with its own journal, files, apps and look.
  Someone else who wants Dream gets their own computer.
- **Principals with capabilities.** The owner, the agents (Claude Code, with
  an agent token or an administrator capability) and the apps (with the
  capabilities they declare) are principals. Each action is checked against
  its principal's capabilities. The journal and the audit log record who did
  what.
- **An owner profile, later.** A small profile in `/config` (name,
  preferences) personalizes Dream: for example, the greeting can use your
  name, and agents can learn your tastes. It grants no access.

## Alternatives

- **Unix-style multi-user.** A whole permission layer that conflicts with
  "small and legible" and "personal". Rejected.
- **Shared computers with per-person spaces.** This is a multi-user model
  under another name. Rejected. Sharing happens by exporting and importing
  apps or whole computers.

## Consequences

- The threat model stays single-owner (decision 0003).
- Sharing between people goes through packages and exports, not shared
  machines (see decision 0012).
