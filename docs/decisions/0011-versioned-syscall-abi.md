# 0011 · A versioned syscall ABI keeps apps working across kernel swaps

- Status: Accepted
- Date: 2026-12-05
- Deciders: Danny (with the orchestrator); accepted 2026-12-05
- Related: PRD §6 (K-07), §10, §12; [0007](0007-mvp-is-self-hosting.md),
  [0009](0009-sealed-source-available-primitives.md); ROADMAP F9

## Context

The DreamKernel is swappable live (decision 0007). Apps, the sealed shell and
later packages call the kernel through syscalls (decision 0009). If a kernel
swap changes or removes a syscall, every installed app that uses it breaks,
and nothing stops the swap. The same risk exists between the kernel and the
supervisor, through host calls.

## Decision

1. **Versioned ABI.** The syscall ABI has a version `MAJOR.MINOR`. A minor
   version only adds things (new calls, new optional fields). A major version
   may remove or change things. Every syscall takes and returns `Value`s with
   a schema for each version (PRD §12: machine-readable API schemas).
2. **The kernel declares what it supports.** A kernel supports a range of ABI
   versions: the current major and the major before it. It serves the older
   major through adapters inside the kernel.
3. **Apps declare what they need.** An app (and later a package) declares the
   ABI it needs (major plus minimum minor) in `command({...})` or
   `app({...})`. Dream checks it when the app loads. An app the kernel cannot
   serve fails with a clear error that names both versions.
4. **Kernel swaps check compatibility.** Before activation (F9-04), the
   supervisor refuses a candidate kernel that does not support every ABI
   version used by installed apps and by `shell.wasm`. An administrator may
   override, but only by naming the apps that will stop working, and the
   decision is audited.
5. **Deprecation is slow and visible.** A major version stays supported for
   at least one more Dream release after it is deprecated. Calls to a
   deprecated syscall appear in the audit log and in `help`.
6. **ABI conformance tests.** Each ABI version has a set of golden tests. They
   run against every candidate kernel, and their result is part of the test
   receipt the supervisor requires.
7. **Host calls are versioned separately.** The interface between the kernel
   and the supervisor has its own version, with the same rules, so a kernel
   swap and a supervisor upgrade can each be checked on their own.
8. **State migrations.** A kernel whose state schema changes provides a
   `migrate` step (PRD K-07). A swap whose migration fails does not activate.

## Alternatives

- **No versioning; the kernel and apps must match exactly.** Every kernel
  swap would risk breaking every app. Rejected.
- **Support every old version forever.** The kernel grows without limit.
  Rejected in favor of an N and N-1 window.
- **Capability negotiation only, without versions.** It is too loose to
  check before a swap. Rejected.

## Consequences

- F9 builds the version field, the declarations, the load-time check, the
  swap-time check and the golden tests.
- The syscall docs (`docs/repo/syscalls.md`) list each version's schemas and
  deprecations.
- Packages (decision 0012) use the same declaration.
