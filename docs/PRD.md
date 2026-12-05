# Dream OS — Product Requirements Document

**Revision:** 4 (2026-12-05). Architecture baseline, plus the v0.1.0 MVP scope (§23). The product version is separate and stays 0.1.0 until the MVP ships.
**First distribution:** Apollo
**Status:** Implementation specification. The MVP is in progress; see `ROADMAP.md`.
**Primary deployment:** a native `dream` binary that serves a browser UI on localhost (MVP). Docker follows (§16).

## 1. Executive summary

Dream is an AI-native, hosted, functional virtual operating system. It is a computer inside a computer: the host supplies hardware and drivers; Dream supplies its own execution, process, port, persistence, security and user experience models. Inspired by PICO-8, Elm, Erlang, Smalltalk and microkernels, Dream makes software creation an ordinary runtime operation. Human and AI operators use the same interfaces. The system continues to operate without an AI connected.

Dream Base is a minimal shell-and-coreutils image. Apollo is the first codenamed distribution, representing the creator's personal build of the operating environment. Both use the same platform and primitives; Apollo is not a privileged fork.

## 2. Goals and non-goals

### Goals
- G1: All userspace is source-first, inspectable, versioned and hot-reloadable at safe boundaries.
- G2: Strict functional actors with serializable durable state and explicit effects.
- G3: One unified transactional logical computer, recoverable at every retained committed revision.
- G4: Portable crash artifacts, deterministic logical replay, isolated repair branches and controlled promotion.
- G5: Familiar shell, processes, files, ports, packages and logs with safer underlying semantics.
- G6: Interchangeable external AI operators and optional internal agents.
- G7: Compose native, foreign and remote capabilities into a common workspace.
- G8: Replaceable microkernel under a minimal trusted supervisor.
- G9: Base image and reproducible codenamed distributions.

### Non-goals
Bare-metal drivers, POSIX binary compatibility, arbitrary host shell access, a new CPU ISA, mandatory LLM inference, unrestricted npm compatibility, perfect replay of foreign programs, arbitrary heap preservation after power loss, globally atomic distributed transactions, or zero-downtime kernel replacement at any cost. Initial scope is a single logical computer with one active writer.

## 3. Architectural layers

```text
Human / external agent / remote client
                |
     Authenticated control gateway (CLI / RPC / MCP)
                |
  Dream Base or Apollo: source-based userspace
  Shell | Desktop | Editor | Apps | Agents | Services
                |
  Functional actor runtime: restricted TypeScript
                |
  Replaceable Rust/WASM microkernel
  Process lifecycle | Ports | Scheduling | Policy | Transitions
                |
  Trusted supervisor / virtual firmware
  Loader | Sandbox | Durable commits | Fencing | Rescue | Host broker
                |
  Host OS / Docker / VM / Browser adapters
```

The supervisor is the smallest practical trusted computing base, not a promise of formal verification. It retains final authority over storage, sandbox execution, external effects, kernel activation and capability grants. The microkernel proposes scheduling and routing operations and is not given unrestricted host access. Avoid duplicating complex policy in both layers; supervisor enforces non-bypassable invariants. The interpreter, database, host adapters and underlying host are also part of the relevant trust boundary.

## 4. Technology baseline

| Layer | Proposed implementation |
|---|---|
| Supervisor | Rust native service |
| Microkernel | Rust, compiled to WASM module |
| Native runtime | Wasmtime |
| Userspace | Restricted TypeScript, source authoritative |
| Interpreter | QuickJS, for userland apps. The shell (drsh) and its builtins are native Rust and do not use it. In the MVP it is embedded natively (rquickjs) with a fresh context for each app call, and there is no ambient I/O. QuickJS compiled to WASM (quickjs-wasi candidate) replaces it in M0/M1. |
| Toolchain | oxc type stripping for userland apps in the MVP. A pinned TypeScript checker and source maps come later. |
| State | SQLite, WAL, FULL synchronous on supported native storage |
| History | Append-only journal, content-addressed source/blob store, checkpoints |
| API | Typed schemas, RPC, CLI and MCP adapter |
| UI | A web terminal (xterm.js; JetBrains Mono, with Symbols Nerd Font Mono as fallback), plus the declarative surface protocol (`surface/1`) drawn by the trusted browser renderer |
| Media | Host bridge, WebRTC candidate |
| Packaging | MVP: a single native binary with embedded web assets, and data in `DREAM_HOME`. Later: OCI/Docker with a persistent volume. |

Rust/WASM binaries are trusted platform artifacts, not ordinary userspace packages. Transpilation to JS and internal interpreter bytecode are permitted implementation details; no opaque userspace executable is authoritative. Dependency choices are candidates to validate rather than claims of tested interoperability. Do not introduce Lua, Gleam, a custom language or arbitrary WASM userspace modules in MVP.

## 5. Functional execution contract

Every userspace process is a strict functional actor. Its logical state is external to the interpreter. A fresh logical execution context is used for every handler; local temporaries are discarded. No long-lived mutable heap, live stack continuation, blocking I/O or hidden background thread is allowed. Each actor processes one message at a time. MVP commits in a deterministic global order; future parallel speculation must preserve observable ordering and validate state versions.

```ts
interface Process<S, M> {
  init(): Transition<S>;
  update(state: Readonly<S>, message: Readonly<M>): Transition<S>;
  view?(state: Readonly<S>): Surface;
  subscriptions?(state: Readonly<S>): readonly Subscription[];
  migrate?(previous: unknown, from: string): Result<S, MigrationError>;
}
type Transition<S> = Readonly<{
  state: S;
  effects: readonly Effect[];
}>;
```

Interfaces are illustrative; actual SDK must use deep readonly serializable values and runtime schema validation. State and messages use a canonical encoding with specified numeric semantics, stable ordering, size/depth limits and rejection of functions, cyclic structures, opaque handles, unsupported numbers and prototype-bearing objects. Resource references are validated identifiers, not native pointers.

### Execution sequence
1. Authenticate and validate incoming event; durably assign event ID and ordering before acknowledging acceptance.
2. Resolve process, source revision, state revision, runtime and capability context.
3. Execute handler in isolated, metered context with no ambient I/O.
4. Validate candidate state, subscriptions, effects, schemas and quotas.
5. Atomically commit state, mailbox changes, revision and effect outbox; or record an aborted attempt without changing application state.
6. Dispatch authorized effects outside the transaction; record outcomes and enqueue resulting messages.
7. Discard transient execution memory. Pure views are derived from committed state.

### TypeScript safety profile
Strict compiler options, exhaustive discriminated unions, typed Result/Option for expected failures, immutable inputs, approved versioned imports, source maps, explicit effects. Prohibit any, unsafe assertions, eval, Function constructors, arbitrary dynamic imports, unrestricted reflection, ambient networking/filesystem/DOM, untracked time/randomness, persistent global mutation and direct async I/O. Local mutation is allowed only when confined to a handler. Loops and recursion are metered. AST checking is developer guidance and defense in depth, not the sandbox boundary. Pin runtime and compiler versions; enforce quotas and capability policy at runtime. Deny escape paths through module initializers and host callbacks. Type checking does not imply semantic purity.

## 6. Kernel and process requirements

- K-01: Stable process IDs, names, source hashes, state schema versions, lifecycle and supervisor relationships.
- K-02: Spawn, inspect, suspend, resume, terminate, restart and replace actors through transactional requests.
- K-03: Bounded durable mailboxes with explicit overflow/backpressure policies, message IDs and causal parent IDs.
- K-04: Deterministic scheduler, recorded timer events, quotas and fairness; no unrestricted threads in actors.
- K-05: CPU/fuel, wall time, memory, output and message limits; terminate isolated failed execution without damaging other actors.
- K-06: Functional kernel core proposes transitions; supervisor owns exclusive durable commits and host I/O.
- K-07: Kernel and userspace ABI versioning, compatibility negotiation and explicit migrations.
- K-08: Stable rescue endpoint independent of Dream shell, desktop and active kernel.

Processes may be native Dream actors, foreign proxies or remote proxies. Foreign and remote targets do not inherit native rollback guarantees. Logical process identity survives replacement; interpreter memory need not.

## 7. Ports and effects

Ports are named, typed, capability-scoped endpoints. Port identity is independent of underlying transport; a port is not necessarily a TCP socket. Discovery must respect permissions. Port descriptors include owner, direction, schema/version, allowed operations, quotas and lifecycle. Stale handles and incompatible schemas fail explicitly.

| Port class | Semantics |
|---|---|
| Command | Typed request/reply with correlation ID, timeout and error |
| Stream | Subscription, ordering, backpressure and declared retention |
| Surface | Declarative UI tree or external media surface handle |
| Audio | Timed audio stream |
| Input | Keyboard, pointer, controller or other input events |
| Resource | Scoped access to versioned objects, blobs or host resources |

Effects are data, not arbitrary executable callbacks. Support send, request, subscribe, timer, spawn, state/object operations and capability-controlled host requests. Use a durable outbox with effect IDs, attempt records, acknowledgments, idempotency where available and explicit unknown-outcome state. Authorization is checked at proposal and dispatch. Internal message delivery is transactional; external exactly-once execution is not promised. Replay uses recorded responses or explicit mocks and never dispatches real effects by default. High-bandwidth media travels through a separate data plane; record control messages and optional bounded capture, not every frame.

## 8. Unified persistence and version control

One logical revision graph contains source, packages, configuration, process state, mailboxes, subscriptions, permissions, logical files and user data, effect ledger, kernel version and schema versions. Each committed transition creates an ordered revision referencing content hashes. Revisions may share unchanged content. Journal, revision pointer, outbox and state update must commit atomically; referenced blobs must be durable before commit. Source and configuration support Git import/export; runtime revisions are not individual Git commits.

```yaml
revision: 416
parent: 415
kernel: sha256:...
runtime: sha256:...
process_table: sha256:...
port_registry: sha256:...
capabilities: sha256:...
filesystem_root: sha256:...
event_sequence: 416
```

- D-01: Recover every retained committed revision on compatible runtime artifacts.
- D-02: Export/import a complete logical computer with manifests, required source, blobs and runtime identifiers; secrets handled separately.
- D-03: Fork revisions without altering the active computer; branches default to disabled external effects.
- D-04: Restore by creating a new auditable revision, not deleting history; do not rewind external actions or resurrect revoked credentials.
- D-05: Checkpoint, compact and garbage collect only under explicit retention policies; protect pinned revisions and crash references.
- D-06: Provide consistent online backups and tested restoration; host disk loss requires independent backup.
- D-07: Logical file API is transactional and familiar; no automatic host filesystem mounts. Bulk data may be content-addressed outside SQLite with transactional references.

Unified logical persistence does not mean every transient frame, heap object or external resource is stored. Retention, disk quotas and redaction must be explicit. Ordinary applications cannot issue unrestricted SQL against internal tables; expose typed query/transaction operations scoped by capabilities.

## 9. Crash recovery and replay

Do not rely on writing memory after panic. Persist inputs and prior committed state before execution. If a process traps, abort its transaction, record diagnostic data and preserve the previous state. On host termination, reconstruct incomplete attempts from durable records at next boot. Runtime heap snapshots and crash-time locals are best effort, never required for correctness.

Crash bundle layout:
```text
crash-<id>/
  manifest.json
  exception.json
  source/              # exact source, dependencies, source maps
  state/               # previous committed state; candidate if available
  events/              # triggering event, causal context
  traces/              # stack, port/effect history, scheduler context
  runtime/             # versions, limits, optional memory snapshot
  reproduction/        # replay recipe, test fixture
  redaction.json
```

- R-01: Generate portable bundles for detectable script, runtime and kernel failures; recover interrupted-attempt diagnostics after restart.
- R-02: Bundle explicitly identifies unavailable data; never invent stack or memory traces.
- R-03: Standalone CLI can inspect and replay bundles outside running Dream using pinned compatible artifacts.
- R-04: Replay records clock, random values, external results and execution order; compare canonical state/effect hashes. Runtime-dependent differences must be surfaced.
- R-05: Repeated deterministic poison events enter quarantine after bounded retries; operator can inspect, skip with an auditable decision, or repair.
- R-06: Rescue can list versions, restore compatible state, export crash bundles and boot last-known-good without active kernel.
- R-07: Fault injection can interrupt execution at durability boundaries and inject duplicate, delayed or lost responses.

Crash bundles are sensitive: redact secrets by default, restrict export permissions, encrypt as appropriate and mark redacted fixtures that cannot replay exactly. A hard power failure cannot guarantee capture of the exact instruction or volatile heap; the guarantee is recovery of the last durable logical state and replay of retained input.

## 10. Hot reload and kernel replacement

All userspace components use one lifecycle: stage source -> typecheck -> validate -> test -> preview/fork -> quiesce at event boundary -> migrate -> atomically activate -> monitor. Preserve process identity, mailbox and compatible state. Pending replies must be compatible with the new schema or drained/version-routed. Reject migration failure without switching. Dependency updates are version-pinned; activation can atomically update a group. Rollback after subsequent writes requires compatible reverse migration or explicit repair, not blind restoration.

The microkernel is replaceable as a whole under the supervisor. Stage candidate WASM, shadow replay with no real effects, verify invariants, quiesce active transactions while queuing inputs, migrate state, atomically switch active revision and exclusive writer epoch, resume, monitor. Supervisor fences old kernel commits and dispatches. Store known-good artifacts and compatible recovery plans. Candidate kernel cannot grant itself supervisor privileges. Kernel activation is an administrative capability, not ordinary AI authoring permission. Supervisor upgrade remains a separate controlled host operation.

Kernel hot swap is P1 after crash recovery is proven. The requirement is bounded interruption and no lost accepted durable messages, not literally zero pause. Foreign sessions may reconnect.

## 11. Security model

Threats: malicious or mistaken generated code, untrusted packages and messages, runaway computation, confused deputy, capability escalation, malicious external services, secrets in logs, faulty upgrades and host/adapter failures.

- S-01: Default deny, least privilege, explicit per-process capabilities; scoped resource, operation, expiry and delegation rights.
- S-02: No ambient host filesystem, network, subprocess, environment variables, DOM or device access.
- S-03: WASM isolation plus interpreter limits, input validation, bounded queues, rate limits, watchdog and resource quotas.
- S-04: Authenticated control and rescue endpoints; distinct operator, builder, administrator and rescue roles. Same protocol for humans and AI, not identical authority.
- S-05: Separate source-edit, install, activate, capability-grant, secret-use and kernel-upgrade permissions.
- S-06: Secret vault/broker; use references in manifests, redact diagnostics, never expose raw secrets to unrelated actors.
- S-07: External bridge allowlists, explicit launch and input/capture permissions, focused input routing and revocation. No arbitrary host command execution by default.
- S-08: Approval policies for consequential external effects, privilege escalation and destructive actions. Sandbox previews cannot send real effects.
- S-09: Pin dependencies by hash; distribution manifests verify integrity and provenance; signatures recommended for release artifacts.
- S-10: Audit grants, revocations, installs, activation, effects and rescue operations. Restore must not silently undo security revocations or duplicate external effects.

Guarantees assume a correct trusted supervisor, runtime, storage stack and uncompromised host. No promise of absolute security or formal proof. Security tests include hostile inputs, interpreter escape attempts, unauthorized ports, replay effects and resource exhaustion.

## 12. Shell, SDK and live workspace

Retain familiar vocabulary: files, directories, processes, ports, packages, environment, signals, logs and core dumps.

**drsh** is the shell. It is a Nushell-style pipeline language, parsed and evaluated natively in Rust. It is a shell grammar to connect commands (`ls | where size > 1kb | sort-by name`), not a general-purpose language: it has no loops, function definitions or modules. So it is the native command syntax, not a custom language (§4). Real programs are TypeScript apps. Structured values (records, lists, tables) are the primary pipeline representation. Text appears only when a value is rendered. In a row condition, a bare identifier means a column of the current row, and a variable is always written `$name`. Session variables are `Value`s kept in Rust.

**The coreutils are sealed builtins.** They are Rust functions compiled into the release, so they are sealed by construction. `help <cmd>` shows their help text. They cannot be edited, extended or shadowed by users, agents or apps, and no app may take a builtin's name. New behavior comes from new apps with new names (for example `exa`, used as `ls | exa`). The builtins are a trusted reference, alongside the toolchain and the renderer.

**Userland apps are TypeScript.** `/apps/<name>/main.ts` exports a command. drsh runs it on QuickJS when a pipeline calls it, in a fresh sandboxed context for each call, with limits and no ambient I/O. It gets copies of its args and input and returns a value.

**Dream's filesystem layout is its own, not POSIX:**
- `/home`: user files
- `/apps`: userland tools and apps, one folder each, on the command path
- `/sys`: live, read-only views (procs, history, info, generated type definitions)
- `/config`: configuration
- `/tmp`: scratch space, cleared at boot Commands may return data, references, charts and surfaces. Native command syntax and TypeScript apps share kernel operations; no unmediated host shell.

Base command families: ls, cat, pwd, cd, mkdir, cp, mv, rm, echo, grep, find, sort, head, tail, ps, kill, ports, connect, inspect, logs, edit, build/check, test, install, reload, diff, snapshot, fork, replay, rollback, export. The MVP command set is listed in `docs/repo/drsh.md`. The rest follow after the MVP. Exact command compatibility is not POSIX. Destructive commands are capability checked and versioned.

SDK supplies typed process definitions, schema validation, effects, port discovery, UI constructors, test harness, migrations and source registry. Ship machine-readable API schemas, concise agent guide, examples and error codes. Source checker/transpiler runs as controlled toolchain service; source changes and activation are distinct operations. CLI outside Dream exposes equivalent operations plus rescue.

UI uses a stable declarative surface protocol with widget IDs, layout, typed events and subscriptions. Initial primitives: text, button, input, form, panel, row/column/grid, list/table/tree, tabs, dialog, menu, editor, chart, terminal, canvas and media surface. Host renderer owns accessibility, sanitization, focus and actual DOM. Native apps cannot inject arbitrary HTML/JS. Desktop/window manager is a replaceable userspace application; renderer has a minimal recovery surface outside it. UI actions become recorded events. Transient pointer motion and rendering may be coalesced; logical inputs retain replay semantics.

## 13. AI-native operation

AI is the driver, not engine. External Claude Code, Codex, Copilot or local agents connect through authenticated CLI/RPC/MCP. RPC is canonical; MCP is an adapter, not the kernel ABI. No particular provider is required. Agent workflow: discover capabilities -> inspect state/source -> author source -> check/test -> stage -> preview -> activate -> monitor -> repair. Every operation is available to human operators subject to equivalent authorization.

Internal agents are ordinary actors with explicit context, task queue, memory references and inference effects. Model output is an untrusted recorded input; replay uses the recorded result, not fresh inference. Heartbeats and schedules are durable timer events. Avoid storing raw model secrets or unnecessarily sensitive prompts in general logs. Agent-created deterministic machinery operates without the model. No hidden privileged AI control channel.

## 14. Foreign applications and host bridge

Represent external software as foreign proxy processes with lifecycle and typed ports. Support semantic RPC first, then media surface forwarding, audio, input and structured streams. Host bridge is optional and separately permissioned. A Docker instance need not mount the host socket or run privileged.

| Integration | Candidate approach |
|---|---|
| Video playback | MPV JSON IPC + browser media/stream adapter |
| Desktop apps | Xpra / Wayland forwarding research |
| Games | Sunshine-compatible bridge, suitable client/WebRTC integration |
| Services | REST, WebSocket, JSON-RPC, MCP |
| Local inference | Approved OpenAI-compatible endpoint |
| Media | WebRTC or host-local optimized path |

A foreign app may expose video/audio, controller/keyboard input, commands, metadata and telemetry. Native Dream widgets can combine them. Kernel manages handles and permissions; media data bypasses per-frame transactional copying. Capture/input privileges are explicit. DRM, hardware support, latency and browser capture limits are host-dependent. Do not claim universal application embedding. MVP starts with one semantic adapter and one video surface; game streaming is later.

## 15. Dream Base and Apollo distribution

### Platform / Base
Dream platform defines supervisor, microkernel, actor ABI, port protocol, persistence schema, SDK and compatibility rules. Dream Base ships a bootable minimal image: essential runtime services, source/package registry, basic shell, coreutils, documented control endpoint and recovery tooling. No full desktop or personal applications required. Base can be driven entirely through CLI or a simple browser terminal. Its core utilities are ordinary Dream source packages where feasible; trusted toolchain and renderer exceptions are documented.

### Apollo
Apollo is the first named distribution and the creator's personal reference environment. It builds on an exact Base release and supplies an opinionated desktop, shell enhancements, editor, inspector/process manager, port browser, logs/history/replay UI, package management, AI builder interface and example apps. Specific personal workflows are extensible rather than mandatory platform functionality. Apollo demonstrates that useful OS tools can be built from the same primitives available to users and agents. No Apollo-only kernel privileges or private ABI.

### Distro format
```yaml
name: Apollo
version: 0.1.0
base: dream-base@0.1.0
platform_abi: 1
packages:
  - shell@sha256:...
  - desktop@sha256:...
  - editor@sha256:...
startup: [shell, desktop]
configuration: config/
requested_capabilities: capabilities.yaml
```
Manifest example is illustrative. Distro includes source bundles, lock manifest, initial configuration, schema migrations, tests and provenance. No personal secrets or user documents in distributable seed images. Boot creates a unique instance; subsequent user state belongs to that instance. Updates stage and test before activation, preserve user changes where supported and report conflicts explicitly. Future codenames may represent alternative distributions or releases; naming policy beyond Apollo is deferred. Distros remain reproducible from pinned inputs, independent of live user history.

## 16. Deployment and portability

MVP: a native `dream` binary for macOS, Linux and Windows. It serves the browser workspace on localhost and opens it, and it keeps state in `DREAM_HOME` (default `~/.config/dream/`, or `%APPDATA%\\dream\\` on Windows). Agent RPC needs a bearer token. The browser UI is localhost only and has no token in the MVP. Next: a Linux Docker service with a durable mounted volume, an unprivileged container, an authenticated browser workspace and the CLI. Browser is initially a thin client, not the execution host. P1 browser-contained mode using WebAssembly workers, OPFS or equivalent storage adapter and explicit support matrix; browser persistence and background execution guarantees may differ. P1 native executable; P2 minimal Alpine Linux VM appliance. VM guest kernel handles hardware and networking; Docker shares host kernel. Distributed nodes deferred. Virtual device contracts cover compute, storage, clock, display, audio, network, inference and input. Host adapter capability discovery prevents pretending unsupported features exist.

## 17. Performance and operational requirements

Proposed initial engineering targets, not measured claims: on a documented local reference machine, simple actor transition p95 <= 50 ms including durable commit under light load; 100 small actors; 10 accepted small events/sec sustained for 10 minutes without unbounded backlog; ordinary userspace swap <= 2 s for small actors; recovery <= 10 s for a bounded test journal. Measure cold/warm interpreter overhead and storage sync latency. Tune only after correctness. Specify queue, state, event, execution and disk quotas in configuration; reject excessive workloads gracefully. Record metrics for latency, queue depth, commit failures, interpreter limits, effect backlog, disk usage and recovery. Media performance is separately benchmarked and not tied to logical transaction rate. Targets may be revised with evidence.

## 18. Milestones and deliverables

The v0.1.0 MVP (§23) comes before M0. It delivers a usable system on the simplified runtime. M0–M8 then replace the internals (a WASM interpreter, a microkernel, replay) behind the same seams.

| Phase | Priority | Exit deliverable |
|---|---|---|
| M0 feasibility | P0 | Rust/Wasmtime supervisor, isolated QuickJS execution, pinned TS checker, durability and replay spike |
| M1 core | P0 | Strict actors, typed ports, single writer, schemas, quotas, SQLite journal/outbox |
| M2 recovery | P0 | Revision graph, crash bundles, external replay CLI, backups, rescue, fault injection |
| M3 Base | P0 | Source registry, hot reload, migrations, shell/coreutils, bootable minimal image |
| M4 operator | P0 | Authenticated RPC/CLI/MCP, SDK and agent-built app demonstration |
| M5 Apollo | P0 release | Reference desktop, editor, inspector, UI renderer, distribution manifest and tests |
| M6 bridges | P1 | Semantic foreign adapter and media surface; optional game-streaming research |
| M7 kernel evolution | P1 | Shadow replay, fenced A/B kernel replacement and recovery |
| M8 portable hosts | P1/P2 | Browser-contained runtime, native host, VM appliance and compatibility tests |

M0 must settle interpreter determinism, fuel/interrupt behavior, source checking and cold-start cost before committing to runtime choice. M2 gates broader AI activation. Kernel replacement design begins M0 but implementation follows stable persistence. No calendar estimate is assumed.

## 19. Acceptance tests

| ID | Test | Pass condition |
|---|---|---|
| A01 | Boot Base from clean volume | Shell and core utilities work without Apollo or AI |
| A02 | Install Apollo | Pinned Base and manifest produce expected desktop/tools without new kernel privileges |
| A03 | Functional actor repeat | Same source/state/event/runtime produces identical canonical output |
| A04 | Hidden mutation | Global mutation cannot survive next handler; input mutation cannot change committed state |
| A05 | Prohibited APIs | Static checks reject unsupported syntax; runtime denies escape even if checks bypassed |
| A06 | Infinite loop/OOM | Meter interrupts actor; other actors and durable state survive |
| A07 | Unauthorized port | Request rejected and audited; no external effect |
| A08 | Durable input | Kill host after acceptance before execution; accepted event recovered |
| A09 | Precommit crash | Previous committed state unchanged; pending input recoverable |
| A10 | Postcommit crash | State and outbox recovered together; no duplicate internal commit |
| A11 | Ambiguous external result | Unknown outcome recorded; no blind unsafe retry |
| A12 | Replay external effect | Recorded response consumed; no actual outbound call |
| A13 | Crash artifact | Export bundle, inspect and reproduce on separate compatible host |
| A14 | Kernel panic | Supervisor remains reachable and boots compatible revision |
| A15 | Hot application reload | New source activates at boundary, state/mailbox preserved |
| A16 | Migration failure | Old revision stays active and unchanged |
| A17 | Dependency update | Atomic activation or rejection; no mixed incompatible revision |
| A18 | Fork and repair | Replay failed event on isolated branch; promote validated source repair |
| A19 | Snapshot portability | Restore exported logical computer and compare revision/state hashes |
| A20 | Revocation on restore | Revoked capability not silently re-enabled |
| A21 | Secret redaction | Export omits seeded secrets and identifies omitted replay data |
| A22 | AI independence | Disconnect external AI; installed app and timers continue |
| A23 | AI unfamiliarity | Fresh agent with docs builds/tests/installs simple app through public API without kernel changes |
| A24 | Desktop reload | Restart/replace desktop while background actors continue |
| A25 | Foreign integration | Approved external service appears as typed proxy; video surface renders without exposing host authority |
| A26 | Backpressure | Overload bounded queue; explicit rejection/coalescing policy, no silent accepted-event loss |
| A27 | Kernel swap | Candidate replay succeeds; fenced activation preserves logical state and accepted messages |
| A28 | Failed kernel activation | Supervisor recovers compatible known-good state without duplicate effects |
| A29 | Disk backup restore | Restore independent backup on new volume and verify retained revision hashes |
| A30 | Fault injection matrix | Crash at each defined durability boundary; recovery matches valid committed history |
| A31 | Performance | Meet documented initial workload targets or report measured gaps before release |
| A32 | Distro hygiene | Reproducible pinned seed; no personal secrets or live user data included |

P0 release requires A01–A24, A26, A29–A32, except tests specific to deferred features. A25 is M6; A27–A28 are M7. Maintain automated unit, integration, property-based, differential replay, security and fault-injection suites. Test deterministic ordering, canonical encoding, migrations and external-effect reconciliation.

## 20. First end-to-end demonstration

Boot Dream Base. Connect a fresh external agent using public docs. Have it create a typed counter or monitoring application, validate and install source, expose command/stream/surface ports, persist state, modify it live, deliberately introduce a failure, export the crash bundle, reproduce externally, fork and replay a fix, then promote the repair. Disconnect AI and demonstrate continued operation. Boot Apollo and show equivalent capabilities through reference desktop tools, with no privileged application shortcuts.

## 21. Risks and decisions still open

| Risk | Mitigation / validation |
|---|---|
| TypeScript is not pure | Fresh context, sandbox, explicit effects, source restrictions, runtime enforcement |
| Interpreter overhead | Benchmark M0; optimize reuse only with proven isolation |
| Nondeterminism across engines/hosts | Pin versions, record inputs/order, canonical values, compatibility matrix |
| Journal growth | Quotas, checkpoints, retention, compaction, pinned references |
| External side effects cannot roll back | Outbox, idempotency, reconciliation, disabled live effects during replay |
| Kernel migration incompatibility | Shadow tests, fenced activation, compatible recovery plan |
| Browser durability differences | Explicit support tier, export/backup, no false equivalence to native fsync |
| Secrets in historical data | Secret references, redaction, access controls and explicit retention policy |
| Scope creep into conventional OS | Base/coreutils first; Apollo built from common primitives; host drivers out of scope |

Open implementation choices: exact QuickJS WASM integration and ABI; schema/serialization format; content-addressed blob layout; widget protocol beyond `surface/1`; authorization defaults; retention quotas; distribution update conflict policy; license; final product branding beyond Dream/Apollo. These are not blockers to M0. Rust/TypeScript/SQLite are leading candidates; strict actors, reference distribution and unified persistence are confirmed design decisions. Performance targets, priorities and specific Apollo default tools are proposed assumptions. No external implementation or benchmark was validated in preparing this specification.

## 22. Release definition

Dream succeeds when a human or unfamiliar AI can operate and evolve a running computer using documented primitives, recover its last committed logical state after a crash, reproduce a failure outside the machine and safely install a repair. Apollo demonstrates the usefulness of this architecture as a personal computing environment, while Base proves that the platform is independent of any particular desktop, AI or distribution.

## 23. v0.1.0 MVP scope (added in revision 2)

**Definition (revision 4, decision 0007).** The MVP is not a shippable
product. It is the self-hosting threshold: the point where Dream can start to
be built from inside itself.

- **Claude Code runs outside Dream.** Its session is shown in Dream's chat
  box, and it works only through Dream's port (decision 0008).
- **Userspace:** through the port, it can build and install userland apps.
- **Kernel:** it can change the kernel, which is drsh and session dispatch
  compiled to WASM and run on Wasmtime under the native supervisor. It builds
  and tests the kernel on the host, then stages it through the port.
- **The swap:** the supervisor swaps the kernel live, or refuses it or rolls
  it back, without losing sessions or state.

This pulls a small part of M1 and M7 into the MVP. Release polish is out of
it.

The MVP is UX first. It proves that the system can be used and built by agents before the full architecture lands. Its scope:

1. **Walking skeleton.** `dream` prints a banner like vite's (version, ready time, local URL, data path) and opens the browser to a full-window web terminal. `dream up --dev` serves the web assets from disk with live reload.
2. **drsh** (§12). It is a Nushell-style pipeline language, parsed and evaluated natively in Rust. It renders tables and errors in Nushell's style, and its coreutils are sealed Rust builtins.
3. **Filesystem and persistence.** It uses the layout in §12. Each line commits atomically to SQLite (WAL, `synchronous=FULL`) before its output is sent. Files, history, session state and app state survive a kill.
4. **Agent interface** (§13). JSON-RPC at `/rpc` (with a token), `dream run`, and `dream mcp` (stdio MCP). Agents use the same shell actor and journal as humans.
5. **Userland apps.** `/apps/<name>/main.ts` are TypeScript commands that run on QuickJS when a pipeline calls them. Each call runs in a fresh sandbox with time and memory limits and no ambient I/O. It is a pure transform: copies of the args and input in, a value out. Agents build them inside Dream through MCP. This is how Dream dogfoods itself.
6. **Apps and surfaces** (§5, §12). `app({ init, update, view })` actors keep persisted state and hot reload. `view` returns a validated `surface/1` tree (text, button, input, list, table, row, column, panel), which the trusted renderer draws in panes beside the terminal. UI events become recorded messages.
7. **First demo** (§20, reduced). A scripted agent builds a counter app through MCP, changes it live, and it survives a restart.

**Deferred past the MVP:**
- the WASM interpreter and microkernel, and the supervisor split
- capabilities and roles (beyond the RPC token)
- crash bundles, replay and fork
- quotas beyond the time and memory limits on each call
- Docker, the Apollo desktop, and foreign bridges

**Testing.** All tests are e2e against the real binary: a Rust protocol harness, plus Playwright browser tests with screenshots. CI runs build and test on Linux and Windows. Lint and format are never gates.

**Development.** AI agents build the MVP from `ROADMAP.md` in an implement, review, fix loop (`docs/repo/loop.md`). The work happens on `dev/0.1.0`, which merges into `main` with one merge commit at release.

### Changes in revision 2

- Added drsh, a Nushell-style shell with sealed coreutils (§12).
- Added Dream's own filesystem layout (§12).
- The MVP is a native binary with a localhost browser UI. Docker moves to after the MVP (§16).
- The MVP interpreter is native QuickJS. QuickJS in WASM moves to M0/M1 (§4).
- Settled the shell grammar and `surface/1` (§21).
- Added the font stack (§4).
- Added §23, the MVP scope.

### Changes in revision 3

- drsh is a native pipeline language. drsh parses and evaluates each line in Rust, and no shell line touches the JS engine (§12).
- The coreutils are Rust builtins, sealed by construction because they are compiled in (§12).
- Session variables are `Value`s kept in Rust (§12).
- TypeScript, QuickJS and oxc are for userland apps only. drsh runs an app in a fresh sandbox when a pipeline calls it (§4, §12, §23).
- `/sys` no longer holds shell source (§12).

### Changes in revision 4

- The MVP is redefined as the self-hosting threshold (§23; decisions 0007, 0008).
- A small WASM kernel with live swap and rollback is in the MVP.
- Claude Code works outside Dream, shown in the chat box, through ports only.
