# 0008 · Claude Code works outside Dream, shown in the chat box, through ports only

- Status: Accepted
- Date: 2026-12-05
- Deciders: Danny
- Related: PRD §11 (S-02, S-04, S-05), §13; docs/VISION.md;
  [0003](0003-mvp-threat-model.md), [0007](0007-mvp-is-self-hosting.md);
  ROADMAP F4

## Context

Dream needs an AI that builds it from within. The vision is a chat box that is
always open, backed later by an agent inside Dream. Today the capable agent is
Claude Code, and it runs on the host with the DreamOS repo and the toolchain.
Moving it into Dream, or giving Dream blanket access to host files, would tear
down the boundary that makes Dream safe and recoverable.

## Decision

- **Claude Code runs outside Dream, on the host.** It works on the DreamOS
  repo and the toolchain as usual.
- **The chat box shows that session inside Dream.** A host bridge pipes the
  Claude Code session (its view, input and output) into Dream's chat box
  through Dream's port. The chat box feels like it is inside Dream, but it is
  only a display and an input. A pared-down presentation comes later.
- **Everything crosses through ports.** Claude Code acts on Dream only through
  skills, MCP and RPC on Dream's port, with the token and the capabilities
  any agent has. Through that one path it:
  - installs apps
  - reads and writes Dream's files
  - stages kernels with their test receipts
- **No file shares.** No host directory is mounted or granted into Dream.
  Source, artifacts and data pass as explicit messages on the port.

## Alternatives

- **A granted read/write view of the repo inside Dream.** Simpler for git,
  but it is the first blanket exception to "no ambient host filesystem".
  Rejected.
- **Run the agent inside Dream now.** That is the far-future system (VISION).
  It is not practical with today's tools.
- **A chat box that calls the Claude API directly, with no Claude Code.** It
  loses Claude Code's tools, skills and repo context. Rejected for the MVP;
  revisit when the agent inside Dream arrives.

## Consequences

- F4-03 (the chat box) becomes a host bridge that streams one Claude Code
  session into and out of Dream's chat box over the port. The bridge itself
  gains no authority over Dream.
- The port's API grows the operations that self-hosting needs:
  - installing an app
  - staging a kernel with its test receipt
  - reading the status of a swap
- Every operation is authenticated, audited and capability-checked (PRD
  S-04, S-05, S-10).
- A `dream-instance` skill teaches Claude Code this whole path.
