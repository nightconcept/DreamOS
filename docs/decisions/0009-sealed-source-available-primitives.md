# 0009 · drsh and the coreutils are sealed, source-available primitives; apps get syscalls

- Status: Accepted
- Date: 2026-12-05
- Deciders: Danny
- Related: [0002](0002-drsh-native-pipeline-language.md),
  [0007](0007-mvp-is-self-hosting.md), docs/VISION.md (principles 2 and 3),
  docs/repo/threat-model.md; PRD §11, §12

## Context

drsh and its builtins are Dream's primitives, like the coreutils on a Unix
system or the fixed API of a fantasy console. Danny wants them to stay a
stable reference that users and agents cannot edit or replace inside Dream,
while staying open to read. People who want different behavior should be able
to build it, without changing the primitives.

## Decision

- **Immutable.** drsh (the shell) and its builtins are compiled into Dream.
  They change only with a Dream release. Nobody can edit, patch, shadow or
  swap them inside Dream: not users, apps or agents. No app may take a
  builtin's name.
- **Source available.** Their exact source ships with Dream and can be read
  inside it, read-only. `help --source <cmd>` shows a builtin's
  implementation, and a read-only tree exposes the whole shell.
- **Syscalls are open.** Apps can call the DreamKernel's system calls
  directly, through a `sys` API. The kernel checks each call against the
  app's capabilities. With syscalls, a user or an agent can build a
  replacement as a new app with a new name: an alternative shell, `exa`
  instead of `ls`, a different editor. That app sits next to the primitives;
  it does not replace them.
- **Changes to the kernel itself** go through the self-hosting path in
  decision 0007: built outside Dream, staged through the port, and swapped by
  the supervisor. That is a system change, not a user edit.

## Alternatives

- **Editable primitives.** Every installation drifts, agents lose their
  shared reference, and one bad edit can lock a user out of their own shell.
  Rejected.
- **Closed primitives (no source in Dream).** This hides how the system works
  and goes against "small and legible". Rejected.
- **Apps as pure transforms only, with no syscalls.** It is safe, but users
  cannot build real replacements such as a shell that runs commands or a file
  manager. Rejected. Syscalls with capability checks give power without
  ambient access.

## Consequences

- Apps move from "pure transform" to "capability-scoped programs". The app
  sandbox stays: there is still no ambient I/O, and every syscall is checked,
  limited and audited by the kernel (threat model P0: no escape, no caller
  corruption).
- The syscall surface becomes a stable, versioned public API with
  documentation, examples and error codes (PRD §12). Agents and users build
  against it.
- A replacement shell app needs syscalls for sessions, terminal I/O, running
  apps and the filesystem. F9 defines which syscalls are in the MVP.
