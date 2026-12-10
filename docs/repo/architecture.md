# Architecture

The long-term design is in [../PRD.md](../PRD.md) §3–§5. This spoke describes
what exists now. Update it when a crate, command or flag lands.

## MVP shape (v0.1.0)

```text
browser (web/: xterm.js)        agent (Claude Code, ...)
   │ HTTP / , WS /ws/terminal,      │ POST /mcp, POST /rpc (token); dream mcp (stdio), dream run;
   │ WS /ws/chat (the chat box)     │ dream chat: WS /ws/chat/bridge (token), Claude Code on the host
   ▼                                ▼
dream (binary, the supervisor): CLI, banner, server, RPC, SQLite store,   ← only I/O crate
   │  Wasmtime (fuel metering), QuickJS for apps
   │  host calls 1.0 (storage, clock, terminals), as JSON across the WASM boundary
   ▼
kernel.wasm = dream-kernel: syscall dispatch + capabilities, sessions and   ← no host I/O
   │  processes, Dream's filesystem rules, budgets, audit records
   │  begin(input) ─▶ the shell's update, through syscalls ─▶ finish (one commit)
   │  syscall ABI 1.0, as JSON across the WASM boundary (through the supervisor)
   ▼
shell.wasm = drsh, one instance per session: line editor, parser,   ← no host I/O
   evaluator, Rust builtins, renderer
   │  app call: copies of args + input out to the supervisor, a Value back
   ▼
QuickJS sandbox in the supervisor (Engine trait), only for the
TypeScript apps in /apps/<name>/main.ts
```

- **Humans and agents use the same path.** Terminal keystrokes and RPC calls
  both become shell inputs, in the same actor and the same journal.
- **drsh is a native pipeline language.** drsh parses and evaluates each
  line in Rust. The coreutils are Rust builtins that pass `Value`s (records,
  lists, tables). Session variables are `Value`s in Rust. No shell line
  touches the JS engine. See [drsh.md](drsh.md).
- **Userland apps** are TypeScript in `/apps/<name>/main.ts`. drsh runs an
  app when a pipeline calls it: on QuickJS, in a fresh sandboxed context for
  each call, with limits and no ambient I/O. QuickJS is used only for apps.
  An app gets copies of its args and input and returns a value. Effects such
  as writing a file happen through builtins (`save`). Agents build apps inside
  Dream through MCP. This is how Dream dogfoods itself.
- **The builtins are sealed.** They are compiled into the binary, so nobody
  can edit, extend or shadow them, and no app may take a builtin's name. New
  behavior comes from new apps with new names (`ls | exa`, not a changed
  `ls`).
- **Stateful apps** (`app({ init, update, view })`, PRD §5) keep state that persists.
  `view` returns a surface tree (`surface/1`, PRD §12). The browser renderer
  draws it in a pane beside the terminal, and UI events come back as
  messages. Apps never send HTML or JS.

Each transition commits to SQLite before its output is sent. This mirrors the
PRD actor model in a small form. The DreamKernel (`crates/dream-kernel`, F9-01)
holds the system's rules and runs each transition; the `dream` binary is the
supervisor that lends it host I/O. Since F9-02 the kernel and the shell are
WASM modules, `kernel.wasm` and `shell.wasm`, that the supervisor runs on
Wasmtime (see "WASM modules" below); there is no native in-process kernel.

## Repo layout

```text
crates/dream/        binary: the supervisor
crates/dream-kernel/ the DreamKernel (kernel.wasm): the system's rules, the syscall ABI and the host calls
crates/drsh/         the shell (shell.wasm): editor, parser, evaluator, builtins, renderer, app boundary
crates/drsh-quickjs/ the native app engine: QuickJS (rquickjs) and oxc
web/                 index.html (served at /), terminal.js, chat.js (the chat channel), chat-box.js (the chat box), surfaces.js (the surface pane, F6-02), style.css, theme/ (colors), vendor/xterm/, fonts/, browser/ (the browser build's Worker, F7-02)
docker/              Dockerfile (the Alpine image); .dockerignore is at the root
tests/e2e/           protocol e2e tests + harness (crate dream-e2e)
tests/browser/       Playwright tests
docs/                PRD.md, repo/ (spokes), research/, decisions/
scripts/             clean.py, release.py, backlog.py, ready.py (`just ready`), web_build.py (`just web-build`), looplib.py (Python 3.13, stdlib only)
scripts/lint/        the checks `just lint` runs after Clippy: crates.py, comments.py, waits.py; allow/ holds their shrink-only allowlists (decision 0013)
clippy.toml          the banned APIs and the module that owns each (tests/e2e/clippy.toml for the tests)
.claude/skills/      agent skills; verify-dream/ has the helper `just verify` runs and the feature map; orchestrate/scripts/loop.py runs the loop's mechanical steps
.claude/loop/        loop state: runs.md, decisions.tsv, reviews/, templates/ (agent prompts), heavy.lock (gitignored)
target/              every build and test output (gitignored)
```

## Crates and commands (now)

- `crates/dream`: the binary. Dependencies: dream-kernel and drsh (their
  types and wire formats; the code that runs is the WASM modules),
  drsh-quickjs, wasmtime 51 (no default features but `cranelift`,
  `runtime`, `std` and `parallel-compilation`; the WASM runtime, with fuel
  metering; also a build dependency, which compiles the built-in modules),
  serde, tokio, axum (with `ws`), clap,
  serde_json, rust-embed (`web/` in the binary), notify (`--dev` watch), open
  (browser), socket2 (listening sockets), toml (`config.toml`), chrono (the
  local UTC offset for the shell clock), rusqlite 0.43 (pinned, with
  `bundled`: SQLite's C code built with the target's C compiler, so it
  builds on macOS, Linux, Windows MSVC and musl), getrandom (the OS
  random source, for the RPC token and the `/hello` nonces), hmac and sha2
  (RustCrypto, HMAC-SHA256 for the `/hello` proof; sha2 was already in the
  tree through rust-embed), ureq (no default features: the
  blocking HTTP client of `dream run` and `dream mcp`, no TLS, no proxy),
  tokio-tungstenite and futures-util (the WebSocket client of `dream chat`;
  both were already in the tree through axum), tokio's `process` and
  `io-util` (`dream chat` runs Claude Code),
  libc (Unix only, the test-only fault injection and the pid check of
  `client.rs`) and windows-sys (Windows only, `SO_EXCLUSIVEADDRUSE`, the
  pid check and the job object of `dream chat`).
  - `dream --version` prints `dream <build info>`, for example
    `dream 0.1.0 (2026-12-04 a1b2c3d)`. `build.rs` stamps the build info from
    git (the commit date in UTC and the short hash), or from
    `DREAM_BUILD_DATE` and `DREAM_BUILD_SHA`. A build of the tag `v0.1.0`
    shows `0.1.0`, and a build with no git and no overrides shows
    `0.1.0 (unknown)`. The banner and the shell greeting show the same string.
  - `dream` with no command is `dream up`, and takes the same flags.
  - `dream rescue` takes the flags of `dream up`, and starts Dream with
    the kernel and shell built into this `dream`, even if the stored
    active kernel (`computers/default/kernel/kernel.wasm`) cannot start.
    It never opens or reads the stored kernel, and leaves it as it is.
    The banner says so
    (`➜  Kernel:  built-in (rescue); the active kernel <path> is not
    started`).
  - `dream up [--port <n>] [--host <addr>] [--no-open] [--ready-json] [--dev]`
    serves on `127.0.0.1` and `[::1]` (the same port on both), port 7777 by default. If
    either address is in use, or a wildcard address holds the port, it uses
    the next free port. A port held only by TIME_WAIT leftovers from an earlier
    run is not in use: a restarted `dream up` keeps its port, for clients that
    were connected over IPv4 or IPv6 (browsers open `localhost` over `[::1]`).
    To tell the two apart, dream binds each address strictly first, and if
    that fails it probes only that address (never the one dream already
    listens on). A wildcard listener answers there too, so it is still found.
    A connect that succeeds or times out means a listener (taken). A refusal means free, and dream binds again with
    `SO_REUSEADDR` (Unix) or a plain bind (Windows). The probe waits 500 ms on
    macOS and Linux and 3 s on Windows, where a refused loopback connect takes
    about 2 s. On Windows a strict bind of a specific address succeeds next
    to another process's wildcard listener without `SO_EXCLUSIVEADDRUSE`
    (see the bind tables in [Using SO_REUSEADDR and
    SO_EXCLUSIVEADDRUSE](https://learn.microsoft.com/en-us/windows/win32/winsock/using-so-reuseaddr-and-so-exclusiveaddruse)).
    So before each strict bind, dream also binds the wildcard of that family
    (`0.0.0.0`, or `[::]` IPv6 only) plainly and closes it at once. If that
    fails and a loopback probe finds a listener, the port is taken. This
    check applies to `--host` with a specific address too. The full reasoning
    is in the comment at the top of `crates/dream/src/listen.rs`. If the host
    has no IPv6 loopback, it serves IPv4 only.
    `--port 0` lets the OS pick a port. It prints a vite-style banner
    (`DREAM v<build info>  ready in <n> ms`, `➜  Local:   http://localhost:<port>/`,
    `➜  Data:    <DREAM_HOME with ~>`). Colors only go to a terminal, and
    `NO_COLOR` turns them off. It opens the default browser unless
    `--no-open` is set or `open_browser = false` is in `config.toml`.
  - `--host <addr>` (an IP address) listens on exactly that address, with
    one socket, instead of the two loopback ones. Dream has no
    authentication: binding a non-loopback address exposes its terminal on the
    network, so only do this inside a container or on a trusted network. A taken port moves to the
    next one in the same way. With a wildcard address (`0.0.0.0` or `::`,
    which is IPv6 only) the banner shows `➜  Local:   http://localhost:<port>/`
    and then `➜  Network: http://<address>:<port>/`, where the address is the
    source address of the default route (or the wildcard address if there is
    none). A loopback address shows only `Local:` with that address. Any
    other address shows only `Network:`. The `--ready-json` URL is the
    address dream listens on, or its family's loopback for a wildcard.
  - It reads `config.toml` in `DREAM_HOME` for `port`, `open_browser`,
    `theme` (`"auto"`, `"tokyo-night-dark"` or `"tokyo-night-light"`) and
    `screen_reader` (bool, default `false`; `true` turns on xterm screen
    reader mode, and a value of the wrong type is a one-line error).
    Precedence is flag, then file, then default. A bad file stops `dream up`
    with a one-line error that names the file.
  - `--ready-json` prints one line `{"url":"http://127.0.0.1:<port>"}` before
    the banner. The e2e harness takes the first stdout line that is this JSON.
  - It creates `DREAM_HOME` with `config.toml` (commented defaults, kept if it
    exists) and `computers/default/`. Then, before it listens, it boots the
    computer: it takes the computer's lock (`computers/default/dream.lock`),
    loads Dream's filesystem from the store, and runs `boot.rs` on it (the
    layout, a commented `/config/shell.toml` if there is none, and an empty
    `/tmp`), committed as one transition. If another `dream` holds the lock
    (the same `DREAM_HOME`), it stops with `dream: another dream is already
    running on <DREAM_HOME> (its lock <path> is held); stop it first`. The OS
    drops the lock when a process ends, however it ends.
  - Ctrl-C (and Ctrl-Break on Windows) shuts down cleanly with exit code 0.
  - Without `--dev`, `GET /<path>` serves the `web/` files embedded in the
    binary (`/` is `index.html`). With `--dev`, it reads them from the source
    tree the binary was built from, adds a reload script to HTML pages, and
    sends `reload` on the WebSocket `/__dream/reload` when a file in `web/`
    changes.
  - `GET /api/config` gives the page its settings: `{"theme":"auto","screen_reader":false}`.
  - `POST /rpc` (`rpc.rs`, F4-01) is JSON-RPC 2.0 for agents (PRD §13,
    decision 0008). The methods, each run as a line of the shell:
    `shell.run {line}` (the line, as if typed; it goes in the shared
    history), `fs.read {path}` (`cat`), `fs.write {path, text}`
    (`save --force`), `fs.list {path?}` (`ls`), `fs.remove {path,
    recursive?}` (`rm [--recursive]`), `sys.info` (`sys`), `app.send {app,
    msg}` (`app send`, with `msg` any JSON value) and `app.state {app}`
    (`app state`). Params come
    by name or by position. A result is `{"value", "text"}`: the value in
    plain JSON (as `to json` writes it; `null` for a float JSON cannot
    hold; a duration, like `sys.info`'s `uptime`, is in nanoseconds) and
    the rendered output without colors. `shell.run` refuses a line that
    typed keys could not make (a control character, or past the 64 KiB
    line limit) before it is journaled or enters the history. `fs.read`
    gives the file's text, up to the 1 MiB file limit, without drawing it
    (so the output limit does not cut it). A shell error is the
    error `-32000` with `data: {"name", "text"}`; the other codes are the
    spec's (`-32700`, `-32600`, `-32601`, `-32602`, `-32603`), and
    `-32001` (no token), `-32002` (refused origin) and `-32003` (no free
    session). Batches (at most 64 calls) run in order, and a notification
    gets no reply (204 when nothing replies). Before a call runs, the
    request must pass, in order: no `Origin` or `Sec-Fetch-Site` header
    and a `Host` of `localhost` or an IP address (else 403: no web page,
    and no DNS rebinding); `Authorization: Bearer <token>`, compared in
    constant time (else 401 with `WWW-Authenticate: Bearer`; no reply
    holds the token); `Content-Type: application/json` (else 415); at
    most 6 MiB + 64 KiB (a 1 MiB file with every byte escaped; else 413).
    The shell's limits then hold for each call (the line, work, output and
    filesystem limits). Every call runs in the **agents' session**
    (`session::call`): one session of kind `agent` in `ps`, started at the
    first call (its start is journaled with the client `agent`), with its
    own folder and variables, on the same computer, filesystem, journal
    and shared history as the terminals. Calls run one at a time, in
    order, each as one transition: the input is journaled first as `rpc`
    with `{"by": "agent", "method", "params"}` (the principal, decision
    0010), and its changes commit before the reply. A line that waits
    replies when its wait ends. `kill` of the agents' session, a failed
    commit, or a caller that goes away ends it; the next call starts a
    new one. drsh runs a call as `Input::Request` and answers with one
    `Effect::Reply`.
  - `POST /mcp` (`mcp.rs`, F4-02) is MCP on the same port: the Streamable
    HTTP transport, protocol 2025-11-25 (it also accepts 2025-06-18, not
    2025-03-26, which needs batches). It is stateless: no `Mcp-Session-Id`, every request gets
    one `application/json` reply, a notification or response gets 202,
    and GET and DELETE get 405 (no server stream, no session). A request
    passes `/rpc`'s guards first (`Rpc::admit`: 403, 401, 415, 413), then
    an `MCP-Protocol-Version` it does not speak gets 400 (a dual-era client
    then falls back to `initialize`), and an `Accept` without JSON gets
    406. It answers `initialize`, `ping`, `tools/list` and `tools/call`.
    The tools `dream_run`, `dream_read`, `dream_write`, `dream_list`,
    `dream_info`, `dream_app_send` and `dream_app_state` map to
    `shell.run`, `fs.read`, `fs.write`, `fs.list`, `sys.info`, `app.send`
    and `app.state`: the arguments go through `rpc::request` and the call
    through `Rpc::run`, so they run in the same agents' session as `/rpc`.
    A result has `content` (the text) and `structuredContent`
    (`{"value", "text"}`); a failed call or a bad argument has
    `isError: true`; `arguments` must be an object.
  - `POST /hello` (`hello.rs`, `rpc.rs`) lets a client check that the port
    is Dream before it sends the token. It needs no token, but has the
    same 403 and 415 guards. `{"nonce": <64 lowercase hex digits>}` gets
    `{"nonce": <server nonce>, "proof": <hex>}`, the proof being
    HMAC-SHA256 keyed by the token over `dream hello 1\n<client
    nonce>\n<server nonce>`.
  - `dream run "<line>" [--json]` and `dream mcp` (`client.rs`, F4-02) are
    clients of the port. Both read `DREAM_HOME/run.json` and the token for
    each call, check that the pid is alive, that the URL is a loopback
    address or one of this machine's own, and that the port proves it
    holds the token (`POST /hello`; 2 s to connect, 5 s for the proof),
    and else fail with `no running Dream at <home> ...` (exit 1
    for `dream run`; a JSON-RPC error reply for `dream mcp`, which keeps
    reading). `dream run` posts `shell.run` to `/rpc` and prints the text,
    or the value as one JSON line; a drsh error goes to stderr, exit 1.
    It prints control characters in the text as `?`, and a call waits at
    most 10 min. `dream mcp` posts each stdin line to `/mcp` and writes
    the response to the id it sent as one stdout line, and nothing else
    from the port; it keeps no state. The repo's `.mcp.json` registers
    it for Claude Code (`mise exec -- cargo run --quiet --locked -p dream
    -- mcp`), with no token in the file.
  - `dream chat [--claude <program>]` (`claude.rs`, F4-03) is the host
    bridge of the chat box (decision 0008). It finds Dream as `dream run`
    does, opens `/ws/chat/bridge` with the token, and starts Claude Code
    (`claude` unless `--claude` names another program) in `DREAM_HOME/chat`
    (an empty folder, made if missing) with `--print --input-format
    stream-json --output-format stream-json --verbose --tools ""
    --restricted --strict-mcp-config --mcp-config <dream> --allowedTools
    mcp__dream --disallowedTools <every host tool> --permission-mode dontAsk
    --permission-prompts none --disable-slash-commands
    --append-system-prompt <a short brief>`. The MCP config names this
    `dream` program with `mcp` and `DREAM_HOME`, so Claude Code's only
    tools are `dream_*`, through `dream mcp`. A `say` from Dream becomes a
    stream-json user line; each stream-json line from Claude Code becomes
    chat events: `session` (model, tools), `text`, `tool` (id, name without
    `mcp__dream__`, input), `result` (id, text, error; Dream's
    `{"value","text"}` shows its text), `done` (error, text), and `note`
    for a stderr line or a line that is not JSON. Each text is cut at
    64 KiB. It prints one line when it is attached, and ends on Ctrl-C
    (exit 0), when Claude Code exits or when Dream closes the chat (both
    exit 1, and the box gets an `error` event). On Windows, `dream chat`
    first puts itself in a job object that ends its processes when its
    handle closes, so even when `dream chat` is killed, Claude Code and
    its `dream mcp` end with it and stop holding `DREAM_HOME/chat`, their
    working folder.
  - `dream chat --repo <path>` (`claude.rs`, F9-07) is repo mode: the
    person at the host gives the session a checkout of Dream's source.
    `<path>` must be a folder; Claude Code starts in it, with
    `DREAM_HOME` (absolute) in its environment, `--tools
    "Bash,Edit,Write,Read,Glob,Grep"`, `--allowedTools` with
    `mcp__dream`, the file tools and the exact commands `Bash(just
    <recipe>)` and `Bash(mise exec -- just <recipe>)` for the recipes
    `build`, `check`, `test`, `fmt`, `lint`, `ready`, `kernel-release`,
    `kernel-release-start`, `kernel-release-wait` and `kernel-stage`, `--disallowedTools` with the other host tools and
    `Bash(just -*)`, `Bash(just --*)` and their `mise exec --` forms,
    each command in `HOST_READERS` (the read-only commands Claude Code
    runs with no rule, such as `ps`, `id`, `uname` and `echo`) and any
    command with `$` or a backtick, and the same `--restricted`,
    `dontAsk` and `--permission-prompts none`. So the file tools stay in
    the checkout and the recipes run with no argument or option (`just
    --command` and `just --justfile` would run any program). A read-only
    command missing from `HOST_READERS` still runs, and can read the
    process list, user and host names or environment variables; that gap
    and recipes the session edits, which still run as the user, are
    accepted (see the threat model). The
    bridge names the checkout in its handshake (the header
    `Dream-Chat-Repo`), and Dream shows it in `status` and `joined`
    (`repo`). Nothing else turns repo mode on.
  - `dream stage <module> [--shell]` (`client.rs`, F9-07) stages a module
    through the port: it finds Dream as `dream run` does, reads
    `DREAM_HOME/admin`, and posts `kernel.stage` with the header
    `Dream-Admin`, the module, its receipt `<name>.receipt.json` and, with
    `--shell`, its signature `<module>.sig`. It prints what Dream did; a
    refusal goes to stderr, exit 1. `just kernel-stage` stages
    `target/kernel/kernel.wasm` this way.
  - `/ws/chat` and `/ws/chat/bridge` (`chat.rs`, F4-03) relay the chat. The
    page socket has `guard::own_page`; the bridge socket has `guard::agent`
    and the token (403, 401) and takes one bridge at a time (409). Dream
    keeps the last 1000 events in memory (`user`, the bridge's events,
    `joined`, `left`) and sends them to each page that opens, then a
    `status` (`attached`, `model`, `busy`, `repo`), which it sends again when it
    changes. A page sends `{"type":"say","text"}` (at most 64 KiB); with no
    bridge it gets an `error` event that says to run `dream chat`. Dream
    keeps only the bridge event types and fields it knows. Neither socket
    runs a line. The page draws the box (`web/chat-box.js`) from
    `web/chat.js`, a channel with no DOM (`say(text)`, `subscribe(fn)`), so
    voice input and speech output can join it later. The box is collapsed
    by default, with a small icon button in the bottom-right corner
    (`#chat-open`) that opens it; Ctrl+` opens and closes it (VS Code's panel key; no shell,
    readline or Dream key uses it), and the terminal ignores that key.
    In repo mode the box shows `repo mode <path>` under its head, above
    the log, and the corner button has a warning border and dot, and
    names the checkout in its label.
  - `/ws/terminal` is a WebSocket session of drsh (`session.rs`). Text
    messages are keystrokes, and the server sends drsh's output back as text.
    The page gives its size in the URL (`/ws/terminal?cols=120&rows=40`,
    80x24 if absent) and sends a resize as a binary JSON message
    `{"resize":{"cols":120,"rows":40}}`; a UI event on a surface is a
    binary `{"event":{…}}`, which the session runs as `Input::Event`
    (journaled as `event`). The server's first message is a
    binary JSON `{"session":"<key>"}` (32 hex digits). The surfaces come as
    binary `{"surface":{…}}` messages: `surface.rs` keeps the running apps'
    trees on the computer's board, which every page shows, and for each page
    what it sent, so it sends only the nodes that changed (see
    [surfaces.md](surfaces.md)). The page keeps the key
    in `sessionStorage` (one for each tab) and reconnects with
    `/ws/terminal?session=<key>`: the session goes on in its saved
    current folder, with the shared history of all sessions (drsh.md,
    "History"), but no variables. An unknown key, or one
    that an open socket uses (a duplicated tab), gets a new session and key.
    The handshake must come from Dream's own page (`guard.rs`, the same
    module as `/rpc`'s guards; F4-04): a `Host` of `localhost` or an IP
    address, an `Origin` of exactly `http://<Host>` or none, and no
    `Sec-Fetch-Site` other than `same-origin`. Else it gets 403 and no
    session.
    Each socket is one session: it starts
    with `Input::Start` (client `browser`), then each message is
    `Input::Keys`, and a timer that drsh asked for comes back as
    `Input::Timer`. `DreamHost` holds the session's process id in the
    kernel, its instance of `shell.wasm`, its terminal (`PageTerminal`: its
    size and the wake-up on `kill`) and its app engine, and runs each input
    as `begin`, the shell's update and `finish` (see "WASM modules").
    Each update runs on a blocking thread (`spawn_blocking`), so an app
    call does not hold up a tokio worker, and the session reads its socket
    meanwhile: a Ctrl-C then raises the session's
    `drsh_quickjs::Interrupt`, which stops the running app call, and the
    other messages are handled in order after the update. (A Ctrl-C in the
    same message as the Enter is drsh's: it stops the line's app calls
    through `eval::Ctx::interrupted`.) Each session has
    its own app engine (`drsh_quickjs::QuickJs`) with its interrupt.
    At most 64 sessions are open at once: one more socket gets a one-line
    refusal and is closed with code 1013, and the page waits for a reload
    (drsh.md, "Sessions and their cost", also for what a session costs).
  - All sessions share one `Computer` (`session.rs`): the computer's lock,
    the shell module, and the DreamKernel's `Kernel` (in `kernel.wasm`),
    which holds Dream's filesystem and its store (each held by one
    session's update at a time; always the filesystem first), a snapshot of the
    committed `/apps`, and the process table (`ps`, `kill`, session ids
    from 1 in each run). A session takes the
    filesystem lock when an update first uses the filesystem, and holds it
    to the end of the update. It takes the store lock only to journal an
    input and to commit, so a line that uses no file (an `echo`, an app)
    never waits for another session's line.
    **Transitions:** an input that can run a line (keys with Enter, a
    timer, a session start) is appended to the store's journal before it
    runs. After the update, one store commit holds its committed lines,
    the files they changed, the session's new history lines and folder, and
    the last login. Only then is the output sent. If the commit fails,
    nothing of the update is kept, no output is sent, and the session ends
    with `Session ended: Dream could not save this line (<error>). Nothing
    of it was saved.` A line that
    waits commits at the end of its wait, only if no other commit changed
    a path it used (drsh.md, "Concurrency"). `kill` wakes the other session, which prints
    `Session ended: killed by session <id>.` and closes its socket.
  - The kernel's `fs.rs` is Dream's own filesystem (`fs.*`): a tree in memory, never
    the host's files, with no mapping to host paths, loaded from the store
    at boot and kept in step with it. The kernel's `boot.rs` makes the
    layout on it at each boot (see [Dream's filesystem](#dreams-filesystem-inside-the-os)).
    It stores nothing at `/sys`, and refuses every change there. Every change is logged, so a
    line's changes are staged for the store, undone (the line failed, or
    the store could not commit them), or set aside while
    the line waits (`sleep`) and applied when it ends (dropped on Ctrl-C).
    Limits are in "Files" in [drsh.md](drsh.md). The rules (paths, limits,
    what conflicts) stay here, not in the store.
  - `store/` is all persistence, behind the kernel's `Store` trait (the
    storage host calls, `dream_kernel::host`; decision 0005):
    load the computer, load a saved session, `accept` an input into the
    journal before it runs, `begin` the writer's transaction,
    `changed_since` (the paths committed after a sequence, for the
    concurrency check), `commit` a transition, `rollback`. `sqlite.rs` is
    the only backend: `computers/default/dream.db`, WAL, `synchronous=FULL`
    (and `fullfsync` on macOS), `busy_timeout` 5 s. Its schema is
    versioned (`schema_migrations`); version 1 has the journal (`inputs`,
    `commits`, `commit_paths`), a flat `files` table, `sessions`,
    `history` and `meta` (the last login). Version 2 replaces `history`
    with `lines`, one shared history in the order lines ran (its rows are
    copied over), and adds `sessions.used_ms` and an index on
    `commits.input`. Decision 0001's tree nodes and
    revision records come later as new tables and new columns of
    `commits`, with no change to the `commits` table's columns.
    **Retention** (PRD D-05, decision 0001 point 4), applied by
    `Store::prune` at boot and after each transition that takes the input
    id or the commit sequence past a multiple of 1,000: the store keeps
    the current state whole (the files, the last login); the newest
    10,000 commit records and their paths (more than the 4,096 paths a
    waiting line checks, so a line whose commits were dropped fails as
    before and no conflict is hidden); the newest 10,000 completed inputs,
    every input a kept commit points to, and every `interrupted` input (a
    crash reference, never dropped); the newest 10,000 history lines that
    fit in 1 MiB (what a session loads); and the 1,000 sessions used last
    (an older tab that reconnects starts a new session). Recovery needs
    only the files, the newest commit and the unfinished inputs, so it is
    never affected. When revisions arrive (0001), their own retention
    replaces the commit rule; until then no revision exists to keep. `DREAM_STORE` picks
    the backend (`sqlite`, the default; another name is a one-line error),
    so the conformance suite (`tests/e2e/tests/store.rs`) runs against each.
    A commit of a simple line takes about 10 ms p50 and 11 ms p95 on the
    development Mac (debug and release builds alike), round trip (PRD §17 target: p95 at most 50 ms).
  - Owner modules (decision 0013; Clippy bans the APIs everywhere else and
    names the owner): `clock.rs` is the supervisor's clock (the kernel's
    `Clock` host call), the one place `dream`
    reads the wall clock or the monotonic clock; `home.rs` is the host
    disk (`DREAM_HOME`: settings, the port file, the RPC token,
    `run.json`, the computer's lock and the apps folders on disk); `store/sqlite.rs` is the one module that
    opens SQLite; the session's `update` is the one place a line runs off
    the tokio workers.
  - `fault.rs`: fault injection for the conformance suite, in debug builds
    only (a release build does not read the variable).
    `DREAM_FAULT=<point>:<text>` kills the process at `accept`,
    `before-commit`, `mid-commit` or `after-commit` of the first transition
    whose input holds `<text>`; `wait-<point>` does it in the commit of a
    waiting line. `panic-in-line` fails a host call of the line's `save`
    (the line fails with `drsh::shell::internal`); `panic-in-change` and
    `panic-in-commit` panic in a host call as a bug would. `kernel-trap`
    traps the kernel as the line writes a file, `kernel-fuel` gives the
    line's next kernel call too little fuel, and `shell-fuel` gives the
    shell's update of the line too little fuel. `DREAM_FAULT=clock-jump:<minutes>` moves the wall clock
    forward at each reading instead, to test that app time is monotonic.
    A panic never commits half a line: the session ends, and a new kernel
    instance takes over from the store's last commit (`after_panic` in
    `session.rs`).
- `web/`: the terminal page. `terminal.js` runs xterm.js 6.0.0 (vendored ES
  modules in `web/vendor/xterm/`, with the fit, unicode11, web-links and
  webgl addons) on `/ws/terminal`. It draws with the WebGL renderer, and falls
  back to the DOM renderer if WebGL cannot start or its context is lost
  (`data-renderer` on `<body>` is `webgl` or `dom`). The page title follows
  the shell's OSC 0 and 2, and is `Dream` when empty. The look is direction A
  in [terminal-look.md](terminal-look.md). It loads the xterm theme from
  `theme/tokyo-night.json`, sets `data-theme` on `<html>` from `/api/config`,
  and swaps the xterm theme live when the OS scheme changes under `auto`.
  When the socket closes, it shows "Disconnected. Reconnecting…" and retries
  (250 ms up to 4 s) without a page reload.
  - Apps (F2-06, F3-01, F5-01): `Host::app_names` lists the folders of
    Dream's own `/apps` that hold a `main.ts`. `Host::app_source` reads
    one, as `/apps/<name>/main.ts`, at each call, so an edit takes effect
    on the next call. `Host::app_engine` gives the QuickJS engine. Nothing
    reads apps from the host disk. The boot moves the apps of the old host
    folder `DREAM_HOME/computers/default/apps/` into `/apps` once (see
    "`DREAM_HOME`" below).
- **WASM modules** (F9-02). `just kernel` builds `kernel.wasm` (the
  DreamKernel) and `shell.wasm` (drsh) into `target/kernel/`: each crate
  as a `cdylib` for `wasm32-unknown-unknown`, with its cargo feature
  `module` (the exports and imports, in `src/wasm.rs`), in release, with
  `__stack_pointer` exported (and an 8 MiB stack for the shell).
  `crates/dream/build.rs` builds the same two modules (into
  `target/wasm/`), and the binary embeds them as its known-good kernel and
  shell (`vm.rs`, `KERNEL` and `SHELL`). The `rust` tool in `mise.toml`
  carries the `wasm32-unknown-unknown` target.
  - The ABI of both modules: the supervisor writes a call as JSON into
    memory from `dream_alloc(len)`, and `dream_call(at, len)` gives the
    place and length of the JSON answer (`place << 32 | len`). A module
    calls out through its imports (the kernel: `dream_host.call`; the
    shell: `dream_shell.syscall` and `dream_shell.app`), which give the
    length of the answer that `take` then copies in; `panicked` passes a
    panic's message before the trap. The calls are
    `dream_kernel::vm::KernelCall` (boot, recover, open, close, begin,
    syscall, abort, finish, …), `dream_kernel::vm::HostCall` (the host
    calls), `dream_kernel::wire::SysCall` (one per syscall, the ABI 1.0
    `Host` trait), `drsh::vm::ShellCall` and `drsh::vm::AppCall`.
  - `kernel.rs`: one instance of `kernel.wasm` for the computer, behind a
    lock; the kernel runs one call at a time, and a call it refuses as
    busy (another session's update holds what it needs) waits for the
    next call to end. Each call gets 20 billion units of fuel. The
    supervisor answers the kernel's host calls with its store, clock and
    terminals.
  - `shell.rs`: one instance of `shell.wasm` for each session. The shell
    reaches the system only through its `syscall` import, which the
    supervisor passes to the kernel as `KernelCall::Syscall`, and runs apps
    through its `app` import on the session's QuickJS engine. An app's
    `sys` calls go through `port.rs` to the kernel as
    `KernelCall::AppSyscall`; `port.rs` carries out `term.*` on the
    session's `console.rs` (keys to the app, its text to the socket at
    once, without terminal queries: `inert.rs`) and `app.run` on the same engine. Each update
    gets 200 billion units of fuel. The shell is sealed (decision 0009):
    a stored `computers/default/kernel/shell.wasm` runs only if
    `shell.wasm.sig` next to it is its Dream release signature (see
    "Kernel and shell swaps"); otherwise it is refused with a warning and
    the built-in shell runs.
  - A line runs as `begin` (the input into the journal), the shell's
    update, and `finish` (the commit). If the shell traps or runs out of
    fuel, or the kernel traps or runs out of fuel in one of the line's
    syscalls, only that line fails: the supervisor puts the shell's memory
    back as it was before the update, the kernel undoes the update (a new
    kernel instance takes over from the store's last commit and adopts the
    open sessions, if the kernel stopped), and the shell runs the input
    again as a failed line (`drsh::Fault`: `drsh::shell::internal`,
    `drsh::shell::out_of_fuel`, `dream::kernel::trap`,
    `dream::kernel::out_of_fuel`, or `dream::kernel::restarted` for a line
    of another session that ran while the kernel restarted). Session
    variables and the other sessions survive. The new kernel instance
    also takes over each session's waiting line (`sleep`) with its set
    aside changes, so that line still commits when its wait ends. Each
    line of a paste is its own update and commit (`Left::more`), so a
    fault fails only its line. A panic in the supervisor's own host calls
    still ends the session (`after_panic` in `session.rs`).
  - Fuel is a cap on each call into a module. A new instance gets 2^31
    units for its start-up, where Wasmtime copies the data segments into
    memory with WASM code (about one unit a byte). Copy-on-write memory
    images are off, so start-up is the same on Linux, macOS and Windows
    (which has none). The wall-clock limits of
    apps (QuickJS, native, in the supervisor) and the work steps of a
    line stay as they were: the backlog asks for fuel only for apps,
    deferred past the MVP.
  - The built-in kernel and shell are compiled when `dream` is built, not
    at boot (F9-08): `build.rs` compiles them with Wasmtime, with the
    supervisor's settings (`wasm_config.rs`), for the binary's target and
    its baseline CPU, and embeds the code (`kernel.cwasm`, `shell.cwasm`).
    `vm::compile` loads that code for those exact bytes, so a boot does no
    compiling (about 60 ms to ready, against 1 to 2 s and 6 to 7 s of CPU
    on every core before). Any other module (a stored kernel) is compiled
    at boot; so are the built-in ones if Wasmtime refuses the code or the
    build could not make it (`build.rs` then warns and leaves the files
    empty). Wasmtime and its compiler are optimized in dev builds and for
    the build script in release builds (`Cargo.toml`).
- **Kernel and shell swaps** (F9-04, PRD §10, decision 0011). `swap.rs`
  is the supervisor's swap manager; the kernel never mediates its own
  swap, so `kernel status` and `kernel rollback` are calls to the
  supervisor (`dream_kernel::swap::Supervise`, over the shell's `app`
  import as `AppCall::Supervise`), not syscalls.
  - Staging: `kernel.stage` on `/rpc` (and the MCP tool
    `dream_kernel_stage`) takes `wasm` (base64), `receipt` (JSON),
    `module` (`kernel` or `shell`), `signature` (base64, a shell's) and
    `override` (app names). It needs the administrator capability: the
    key in `DREAM_HOME/admin` (made at first boot like the token, mode
    0600) as the header `Dream-Admin`, besides the bearer token (PRD
    S-05). Without it the call fails with `-32004`; a refused module
    fails with `-32005`. `kernel.status` and `kernel.rollback` (`module`)
    are the other port operations (rollback through the port needs the
    capability too). The builtin `kernel rollback [--shell]` needs none:
    any terminal session may run it, and `/ws/terminal` is local and has
    no token (see the threat model), so whoever runs as the user can roll
    back. An agent's session (`shell.run`, `dream run`) is refused. A
    rollback only ever goes to the last known good build, and it is
    audited with who asked (`admin`, `session <id>` or `supervisor`).
  - The receipt (`dream-receipt/1`, written by `just kernel-release`,
    `scripts/kernel_release.py`, or in the background by `just
    kernel-release-start` and `just kernel-release-wait`, which waits at
    most 100 s per call; see [self-hosting.md](self-hosting.md)) names the module and its SHA-256, the
    host-call version, the outcome of the ABI golden tests of each
    version (`tests/e2e/tests/abi.rs`) and of the full e2e suite.
  - Checks before activation: the receipt is bound to the bytes, its
    suite passed (at least one test ran, none failed), it names the host
    calls it was tested with, and its golden tests pass for every version
    the candidate serves (`swap::covered`); the candidate's host calls
    (`KernelCall::Info`) match the supervisor's and the receipt's; it
    serves the ABI of
    `shell.wasm` and of each installed app (an administrator override
    must name the apps that would stop working; the shell's ABI cannot be
    overridden). Then a shadow replay: the newest 64 lines of the history
    run in order, on the running kernel and on the candidate, each in a
    copy in memory (`MemStore`) of the files as they were before the
    first of those lines ran, with a still clock and no terminals; each
    line's output and the final files must be the same. The store keeps
    what each change of a file replaced (the `undo` table, pruned to what
    the newest 64 lines need), and each line the undo record its
    transition began at, so the copy is the committed files with the
    newer changes undone. Changes that came from no line (an agent's
    `fs.write`, a timer) are undone too and not replayed, the same for
    both kernels. Nothing real changes. A stage while the module is in
    its watch window is refused: only a module that finished its window
    becomes a last known good one.
  - Activation: `Shared::reserve` makes new lines wait (no input is lost:
    it queues), `Shared::swap` waits for the event boundary (no line,
    holder or app open: `KernelCall::Export`), takes the old instance's
    host side (the old kernel is fenced), and runs the candidate's
    `KernelCall::Migrate` with the `Handover` (sessions, audit log); if
    it fails, the old kernel migrates back. A shell swaps lazily: each
    session takes the new module at its next update, its state
    (`drsh::Handover`: variables, history, folder, the edit line) moving
    by `ShellCall::Export` and `ShellCall::Adopt`.
  - Watch and roll back: for 30 s after activation the module is
    watched. A health check (`KernelCall::Health`) runs at once and every
    second; a failed check or a trap in the window rolls back to the last
    known good module, as `kernel rollback` does. An automatic rollback
    of the kernel happens on the trapping session's thread, which also
    settles its records and files before the line ends if the manager's
    `busy` lock is free; every stage, rollback and window end holds that
    lock and settles a rollback that happened meanwhile before it lets
    go, so a stage that is still writing its files finishes first, and
    says that its kernel was rolled back. `kernel rollback` in a terminal
    takes `busy` and reserves the kernel in its line (refused if another
    swap is under way), so the next line waits for the rollback and runs
    on the good kernel.
  - Files in `computers/default/kernel/`: the active `kernel.wasm` with
    `kernel.receipt.json`, `shell.wasm` with `shell.wasm.sig` and
    `shell.receipt.json`, the known good copies in `good/` (none there,
    with an active one, means the built-in one), and in `staged/` the
    module in its watch window. The active module on disk changes only
    when the window ends: then the active one moves to `good/` and the
    staged one becomes active; a rollback in the window drops `staged/`.
    A boot that finds `staged/` (Dream stopped in the window) runs that
    module and watches it again for a full window, with the active one as
    its known good one, so a trap after a crash still rolls back.
  - Every attempt is audited in the `swaps` table of the computer's
    database, which the journal's retention does not prune; refused
    attempts by anyone but the administrator and the supervisor that are
    alike (who, what and why) are one record with a count (`times`), so
    refused calls cannot push the administrator's records out. `kernel
    status` shows the newest 20.
  - A shell is accepted only with an ed25519 signature by a Dream release
    key: the key the build was given (`DREAM_RELEASE_PUBLIC_KEY`, hex) and,
    in a debug build only, the test suite's key. `scripts/ed25519.py`
    signs on the host toolchain (`DREAM_RELEASE_KEY=<seed file> just
    kernel-release`).
  - `DREAM_TEST_KERNEL=<path>` (debug builds only) replaces the built-in
    kernel, so `just kernel-release` runs the suite against the candidate.
- **Supervisor upgrade by re-exec** (F9-06, PRD §10). `dream upgrade
  <binary> [--receipt FILE]` on the host (the receipt defaults to
  `<binary>.receipt.json`) and `supervisor.upgrade` on `/rpc` (params
  `binary`, an absolute host path, and `receipt`, JSON; needs the
  `Dream-Admin` header) replace the running `dream` with another build
  without losing state. `supervisor.status` gives the pid, the binary and
  the newest upgrade records. `just supervisor-release` builds dream, runs
  the suite on a copy (`DREAM_BIN`) and writes
  `target/supervisor/dream[.exe]` with its receipt (`dream-receipt/1`,
  module `supervisor`, the binary's sha256, the suite passed;
  `swap::check_bound_receipt`, shared with kernel swaps).
  - Refusals: not the administrator (-32004); no receipt, a receipt for
    another artifact or a failed suite, a binary that is not a regular
    file, an upgrade or a kernel swap under way (-32005). A refusal is
    logged and changes nothing.
  - `upgrade.rs` drains: every terminal session finishes the update it is
    in and parks (`park.rs`: its drsh state through `ShellCall::Park`,
    including a line that waits on a timer and the keys typed ahead), the
    agent session parks too, and at an event boundary the kernel is
    exported (`KernelCall::Export`). Once every session is at its boundary
    they seal: each sends its page `{"hold":true}`, takes the keys sent
    until the page answers `{"held":true}` (or 250 ms), and parks them too;
    the page holds later keys and sends them when a session sends its key
    again (or `{"hold":false}` if the upgrade did not happen). Sessions
    parked by the last upgrade that no tab took back yet are parked again.
    Before it parks, the upgrade keeps a copy of the running binary
    (`/proc/self/exe` on Linux) next to the new one, as the request's
    `previous`. The `Parked` record (kernel, sessions,
    the monotonic clock) is committed to the store's `meta` table with the
    journal's last input id; the request goes to
    `computers/default/supervisor/upgrade.json`. Sockets close with code
    1012 and the note "Dream is upgrading its supervisor; this tab
    reconnects in a moment." The kernel is fenced and the computer lock
    released, then the process leaves its server, keeping the listening
    sockets.
  - `launcher.rs`: the process the user started becomes the launcher (so
    its pid, in `run.json`, stays) and runs each supervisor as a child with
    `DREAM_LAUNCHER=<pid>` and its own arguments. It hands the listening
    sockets over on the child's stdin, one JSON line (Unix: the fd numbers,
    kept open across exec; Windows: `WSADuplicateSocketW` protocol info,
    which the child opens with `WSASocketW`), so the URL and port never go
    away. A child that upgrades exits with 75 and the launcher starts the
    requested binary. The child must pass the `/hello` proof within 30 s;
    if it exits or times out first, the launcher starts the kept copy of the
    previous binary (which resumes the same parked record) and logs `rolled back: <why>`
    with the child's last stderr lines; it also says so on its stderr. On
    success it writes `healthy` to the child, which drops the parked record,
    and logs `upgraded` with the pause. A child whose stdin ends (the
    launcher is gone) exits.
  - Boot: a parked record whose input id still matches the journal is
    resumed (`KernelCall::Migrate`, the clock carried on): every session
    keeps its id, variables, folder, history and waiting line, and is
    claimed by its tab's key (`/ws/terminal?session=<key>`) or the agent's
    first call; one not claimed in 60 s ends. A child that cannot resume
    fails its boot, so the launcher rolls back. `terminal.js` and
    `chat.js` reconnect on any close but 1013.
  - The new binaries are kept as
    `computers/default/supervisor/<sha256[..12]>/dream[.exe]` (the last
    few), and `log.jsonl` there keeps the newest 20 records (`at_ms`, `id`,
    `by`, `binary`, `sha256`, `outcome`, `paused_ms`, `times`). Refusals of
    a caller without the administrator key for the same reason are one
    record that counts them (`times`).
- `crates/dream-kernel` (F9-01): the DreamKernel, the system's rules.
  Dependencies: serde (derive) and serde_json (`unbounded_depth`: the
  wire's values nest as deep as drsh lets them). It has no host I/O: `scripts/lint/crates.py`
  forbids every I/O crate, clock and workspace crate, Clippy denies
  printing, and it builds for `wasm32-unknown-unknown` (`just wasm-check`).
  - `abi.rs`: the **syscall ABI**, version `1.2` (decision 0011; 1.1 adds
    the apps' syscalls, `abi_versions`, `app_spawn`, `app_exit` and
    `audit_list`; 1.2 adds `app_state`, `app_save` and `app_running` for
    apps with a state, F6-01: the record `/apps/<name>/state.json`, with
    `running`, `started`, `updated` and the state as tagged JSON, is a
    file the kernel commits with the line, so a restart, a kernel swap and
    a supervisor upgrade keep it, and the kernel recomputes its list of
    running apps when a commit changes `/apps`). The
    `Host` trait is the syscalls (`now`, `term_size`, `shell_config`,
    `last_login`, `record_login`, `running_apps`, `fs_stat` … `fs_copy`,
    `fs_end`, `fs_resume`, `procs`, `session_id`, `kill`, `uptime_ms`,
    `monotonic_ms`, `app_names`, `app_source`, `app_engine`, …) with their
    types, and `Input`, `Request` and `Effect`, what a process gets and
    gives. `SUPPORTED` is the range the kernel serves (`1.0` to `1.2`).
    `schemas(version)` gives each syscall's schema in a version: its name
    (`fs.read`), its params and return type, the capability it needs
    (`Cap`: `clock`, `term`, `login`, `fs.read`, `fs.write`, `proc`,
    `app`, `audit`) and what a process without it gets. A compile-time check keeps
    one schema per syscall.
  - `host.rs`: the **host calls**, version `1.0`, the only way the kernel
    reaches the supervisor: storage (the `Store` trait, decision 0005, and
    a `Probe` at each durability boundary, which `fault.rs` uses), the
    `Clock`, and the sessions' `Terminals` (a session's size, and the
    hang-up on `kill`). `Kernel::boot` refuses host calls or a shell ABI
    that it does not serve, naming both versions.
  - `session.rs`: the `Kernel` (the computer: its filesystem and store
    under two locks, the snapshot of `/apps`, the process table, the
    denied calls). It runs one input of a session as one transition, in
    calls: `begin` (the audit record into the journal), one `syscall` for
    each syscall of the shell's update, and `finish` (one commit), or
    `abort`. A call that needs what another session's update holds gets
    `Refused::Busy`; `Refused::Lost` means the kernel no longer has the
    update. `Kernel::recover` makes a kernel that takes over from the
    store's last commit with the open sessions. The dispatch checks the
    calling process's capabilities on every syscall; a session holds them
    all (decision 0010). `vm.rs` and `wire.rs` are the calls as values
    (see "WASM modules").
  - `sys.rs` and `session/apps.rs` (F9-03): the **apps' syscalls**, the
    public API of [syscalls.md](syscalls.md). `sys::Call` is one call of an
    app's `sys`, `SCHEMAS` their schemas (each `since` 1.1), `Code` the
    error codes. `Kernel::app_syscall(session, pid, call)` checks that the
    app's process is alive (else `ended`), counts it against `MAX_CALLS`
    and `MAX_OUTPUT` of its app call (the root process and the apps it
    runs), checks its ABI and capability, runs it, and audits it (the last
    `MAX_AUDIT` records, `/sys/audit`; at most `MAX_AUDIT_PER_CALL` ok and
    as many failed records per app call, the rest in one `more` record).
    Before a `term.read` waits, it sets the line's file changes aside
    (`Fs::set_aside`) and lets go of the filesystem;
    `Kernel::app_read_done` takes them back (`Fs::take_back`), or fails the
    read with `changed`. `spawn_app` starts an app's process with the
    capabilities it declares that its caller holds, at most `MAX_DEPTH`
    deep; a line's end ends its apps' processes.
  - `proc.rs`: the process and session table (`MAX_SESSIONS`, ids, kinds,
    capabilities, idle times, `kill`). `fs.rs`: Dream's own filesystem
    (limits and the F2-04 concurrency). `path.rs`: path resolution and its
    limits. `boot.rs`: the layout. `budget.rs`: the work steps of a line
    and of a session's variables, the app time of a call and of a line,
    and the history a session keeps. `audit.rs`: the journal records of
    inputs (an agent's call names its principal) and the denied
    syscalls.
- `crates/drsh-quickjs`: the native app engine, `QuickJs`, which the
  supervisor runs for the shell's `app` import. Dependencies: drsh, serde_json, oxc 0.161
  (pinned; parser, semantic, transformer, codegen with source maps) and
  rquickjs 0.15 (pinned; QuickJS's C code, built with the target's C
  compiler). `compile.rs` turns `main.ts` into a plain script with
  `export default` blanked out at the same places, strips the types, and
  keeps the source map for errors. `clock.rs` is the supervisor's clock
  (`Deadline`), the one place this crate reads the time. `sandbox.rs` is one QuickJS runtime and
  context per load or call: an allocator with the memory limit, an
  interrupt handler with the time limit, the glue (`glue.js`) run first,
  and values built in Rust; its one host function makes the app's
  syscalls through a `Port` (`port.rs`) that the supervisor gives the
  call. `Pause` keeps the time a call waits for keys out of its time
  limit. Each load and call runs on its own thread with
  a 256 MiB stack, behind `catch_unwind`. The caller waits for it at most
  its time limit and 0.5 s, or until Ctrl-C, then leaves a thread stuck in
  a native built-in to end on its own (at most 4 in the process). See
  "Apps" in [drsh.md](drsh.md). `run_app` (with the `Syscalls` trait) is
  `sys.app.run` for both hosts, and `inert` is `term.write`'s filter of
  terminal queries. With the cargo feature `module`, `module.rs` makes the
  crate `engine.wasm` for the browser build (see "Browser build").
- `crates/drsh`: the shell library. Dependencies: dream-kernel (the
  syscall ABI, path resolution and budgets), toml (`shell.toml`,
  `open` and `save`), unicode-width (cell widths) and serde_json (the JSON
  form of `Value`, `open` and `save`), both with `preserve_order`. No
  tokio, rusqlite, `std::fs` or `std::net`. It builds for
  `wasm32-unknown-unknown` (`just wasm-check`, run in CI on Linux).
  - `Drsh::init() -> State`, `Drsh::with_history(history) -> State` (a
    new session with the shared history), `Drsh::resume(history, cwd) ->
    State` (a saved session; `State::history()`, `State::history_count()`
    and `State::cwd()` give what the host saves), and
    `Drsh::update(state, Input, &mut dyn Host) -> (State, Vec<Effect>)`.
    `Input` is `Start`, `Keys`, `Timer` or `Request` (an agent's call,
    `drsh::Request`). `Effect` is `Output` (text for the terminal),
    `Timer` or `Reply` (the answer to a `Request`). drsh's `Host` is the
    kernel's syscall ABI (`dream_kernel::Host`) with drsh's app engine;
    drsh and its builtins reach the system only through it. drsh needs
    ABI `1.0` (`drsh::ABI`). `Drsh::first(history, cwd)` is a session's
    first state, `Drsh::update_failed(state, input, host, fault)` runs an
    input again as a failed line after a `Fault`, and `State::left(since)`
    is what the kernel saves of the session at `finish`. `vm.rs` is the
    calls of `shell.wasm` (`ShellCall`, `AppCall`), and `wasm.rs` (cargo
    feature `module`) its exports and imports, where `Engine` and `Loaded`
    reach the supervisor's QuickJS through the `app` import.
  - **Apps** (F2-06): `app.rs` is the app boundary: the `Engine` and
    `Loaded` traits (drsh runs no JS itself, so it still builds for
    wasm32), the binding of args and flags to an app's params, the input
    size limit, and app errors that show the line in `main.ts`. The parser
    turns a call to an installed app into `Call::App`. See "Apps" in
    [drsh.md](drsh.md).
  - The line editor: insert, Backspace, Delete, Left, Right, Home and End
    (and Ctrl-A, Ctrl-E), Ctrl-C (cancel the line, or stop a running line),
    Ctrl-L (clear the screen, keep the line), and Up and Down through the
    session history. Long lines wrap.
  - The greeting and the two-line prompt from [drsh.md](drsh.md), flush
    left. The session starts in `/home`. drsh sets the terminal title to
    `dream — <folder>` (OSC 2).
  - **The pipeline language** (F2-02): `lexer.rs` splits a line into
    tokens, `parser.rs` builds the syntax tree by recursive descent with a
    depth limit, and `eval.rs` runs it against the session variables.
    `value.rs` is `Value`. The grammar and the limits are in
    [drsh.md](drsh.md).
    `sleep` waits through a host timer after the line has run.
  - **Rendering and errors** (F2-03): `render.rs` draws the value at the end
    of a line as a Nushell-style table, record or list, fitted to
    `Host::term_size` (a browser resize updates it). Every token and syntax
    node has a byte span. `error.rs` is the `Error` type (a name such as
    `drsh::shell::division_by_zero`, a message, the span, a label and a
    help) and draws it with the source line and a `╰──` marker. See
    "Rendering" in [drsh.md](drsh.md).
  - **Builtins** (F2-04): `builtins.rs` is the sealed table of builtins:
    name, family, description, usage, flags and an example, which `help`
    shows. `parser.rs` turns a call to any of them into `Call::Builtin`
    (`echo`, `sleep`, `where` and `each` keep their own calls).
    `commands.rs` runs the Files and System builtins and sends every call
    to its code, `path.rs` resolves Dream paths (`.`, `..`, `~`,
    relative), and `convert.rs` reads and writes plain JSON and TOML.
    `sysfs.rs` (F3-01) stands between the Files builtins and `sys.fs`: it
    makes the live views of `/sys` on demand and fails every change there
    with `read_only`.
  - **Filters, Text, Formats and Math** (F2-05): `filters.rs` runs the
    Filters builtins (`select` … `update`; `where` and `each` stay in
    `eval.rs`), and `text.rs` runs Text (`lines`, `split`, `str`, `grep`,
    `wrap`; `echo` stays in `eval.rs`), Formats (`to`/`from` json and
    toml, `to text`, `table`) and Math. See "Filters, Text, Formats and
    Math" in [drsh.md](drsh.md).
  - `build.rs` generates `drsh::theme` (the `Role` enum and both palettes)
    from `web/theme/tokyo-night.json`. The `dream` banner takes its colors
    from `Role`.
- `tests/e2e` (crate `dream-e2e`): the harness (`src/lib.rs`, and
  `src/container.rs` for `Dream::container()`) and the tests.
  Dependencies: tempfile, tungstenite, ureq, serde_json.
- `docker/Dockerfile`: the container image. See [Container image](#container-image).
- `tests/browser`: Playwright tests (`*.spec.mjs`, `playwright.config.mjs`).
  `dream.mjs` starts the binary with a temp `DREAM_HOME`.

## Browser build (F7-02)

`just web-build` (`scripts/web_build.py`) writes Dream as a static site with
no server into `target/web/`: a copy of `web/`, `build.json` (the version and
the build stamp, as `build.rs` makes them) and three modules in `wasm/`:

- `kernel.wasm` and `shell.wasm`, the same modules `just kernel` builds
  (`wasm32-unknown-unknown`, into `target/wasm/`);
- `engine.wasm`: `drsh-quickjs` with its feature `module`, for
  `wasm32-wasip1` (decision 0014), release, `opt-level = "s"`, LTO,
  `panic = "abort"`, a 32 MiB stack, into `target/web-engine/`. QuickJS's C
  code needs wasi-sdk 24: `WASI_SDK` names an install, or the script
  downloads the release archive for the host (Linux and macOS, x86_64 and
  arm64) into `DREAM_WASI_SDK_DIR` (default `target/wasi-sdk/`), checks it
  against its pinned SHA-256, and unpacks it there. Its imports are 9 WASI
  functions (the clocks, random bytes, an empty environment, `fd_write` to
  the console, `proc_exit` and three that fail) and `dream_engine`'s
  `syscall`, `write` and `take`: no files, no preopens, no network.

Any static server serves it (`tests/browser/static.mjs` in the tests). The
page is the same: `terminal.js` asks `api/config` (`web/browser/host.js`,
`findServer`); a 404 or an answer that is not JSON means no server
(`data-host="browser"` on `<body>`), a network error keeps the server. Asset
paths are relative, so the site also works below a path.

- **The Worker** (`web/browser/worker.js`) is the supervisor: it compiles
  the three modules, opens the store, boots the kernel
  (`KernelCall::Boot`, host calls 1.0, the shell's ABI), opens one session
  of kind `browser` with the tab's saved key (`sessionStorage`, as the
  socket's), and runs each input as `begin`, the shell's update and
  `finish`, one line of a paste at a time, as `DreamHost` does. It answers
  the kernel's host calls (`Now` with the browser's UTC offset,
  `MonotonicMs`, `TermSize`, `HangUp`) and passes the shell's syscalls to
  the kernel, Ctrl-C and timers (`Effect::Timer`) included. The page's
  terminal speaks to it as to the socket (`BrowserLink`): keys, resizes and
  surface events go in; text, the session key and the surfaces
  (`web/browser/surfaces.js`, a port of `surface.rs`'s `Pane`) come out.
- **Apps** run on `engine.wasm` in the same Worker, called from the shell's
  `app` import, with the native engine's sandbox, limits, recorded clock
  and glue. An app's `sys` calls go to the kernel as `AppSyscall` of its
  process; `term.write` goes to the page at once through `inert`; `app.run`
  is the same `run_app`. `term.read` cannot wait for keys inside a
  synchronous call, so it fails with `no_terminal` after the kernel checked
  and audited it. `kernel status` and `kernel rollback` say that the
  browser build has no supervisor. A trap in the engine (a panic) fails
  that app call (`the app engine failed`), and a new instance takes the next.
  QuickJS's stack limit (`MAX_STACK` in `sandbox.rs`) is 1 MiB natively
  and 170 KiB in `engine.wasm`, where it counts the shadow stack in linear
  memory. In both builds deep recursion throws a `RangeError` the app can
  catch and never ends the engine: natively well before the call thread's
  256 MiB stack ends, and in `engine.wasm` before the browser's own stack
  ends, in Chromium and Firefox alike. Each C frame also takes
  room on the browser's stack, which QuickJS cannot see. So QuickJS is
  built with `crates/drsh-quickjs/wasm/stack.h` included first, with
  `-fstack-protector-all` and `-finstrument-function-entry-bare`
  (`web_build.py`), and that closes the class, not one recursion at a
  time:
  - **Every C frame counts.** The stack protector gives every function a
    frame whose epilogue restores the stack pointer it saved; the entry
    hook then lowers the stack pointer by 48 bytes, which the frame holds
    until it returns. QuickJS's own check therefore sees how many C frames
    are live, whatever calls whatever.
  - **Every C recursion passes a check.** QuickJS checks in each recursive
    function and in `js_call_c_function`, which every call of a C function
    goes through, except one: `JS_IteratorNext2` calls the next iterator of
    an iterator helper or `Iterator.concat` directly. The header hooks that
    call and checks there too.
  - **Three recursions with large frames** on the browser's stack reserve
    more where they check: `js_json_to_str` (48 bytes),
    `JS_FlattenIntoArray` (32) and `js_proxy_get_own_property_names` (128).
  - `web_build.py` fails if a function the header names is not in the
    QuickJS source that Cargo.lock pins, so an upgrade that renames one
    cannot drop its hook silently.

  The 48 bytes and the pads were sized by measuring the shadow stack in
  use when the browser's stack ends, with no limit, for every recursion
  the reviews found, at two frame sizes (which gives the number of frames
  per level). At a 136 KiB limit QuickJS's check fired at most two thirds
  of the way to the browser's limit in Chromium (the tighter browser) for
  each of them. The limit is now 170 KiB, so that an app can recurse
  through array callbacks over any value drsh holds (128 levels): the
  check fires at most about five sixths of the way, and much earlier in
  Firefox. Every review probe (r2 to r4, both browsers) throws the
  `RangeError` and none ends the engine. The depths where the `RangeError`
  comes in `engine.wasm` (the last that works, measured):

  | Recursion | `engine.wasm` (Chromium and Firefox alike) |
  |---|---|
  | Plain JS calls | 564 |
  | `JSON.parse` of nested arrays | 2,657 |
  | `JSON.parse` with a reviver | 1,782 |
  | `JSON.stringify` | 1,337 |
  | `Array.prototype.flat(Infinity)` | 1,529 |
  | A chain of Proxies: `getPrototypeOf`, `has`, `ownKeys`, `defineProperty`, `deleteProperty`, `new` | 447 to 1,339 |
  | A chain of Proxies: `isExtensible`, `preventExtensions`, `setPrototypeOf`, `getOwnPropertyDescriptor` | 669 to 2,678 |
  | A chain of iterator helpers (`map`, `filter`, `flatMap`) | 822 |
  | A chain of `take` or `drop` | 823 |
  | A chain of `Iterator.concat` | 1,185 |
  | Recursion through an array callback (`map`, `forEach`, `reduce`, `Array.from`, `flatMap`) | 140 to 152 |

  The two builds do not fail at the same depth, and no one limit makes
  them: native frames differ in size by platform, compiler and build (CI's
  Linux runner uses more stack per call than the dev machine, so at a
  384 KiB native limit a 127-level walk threw there and worked here). So
  the native limit stays at 1 MiB, the value known good on Linux, macOS
  and Windows, and the gap is documented, not closed. It runs in both
  directions: natively most recursions go deeper than in `engine.wasm`
  (a `take` or `drop` chain has no check natively and runs as deep as its
  thread's stack), and below 256 levels QuickJS's parser gives up sooner
  in `engine.wasm` (see below); which build goes deeper for a given
  recursion can change with the platform. An app should not count on a
  depth between the two builds' limits.

  What both builds promise, and the browser tests check: every value drsh
  can hold round-trips, and an app that walks a 127-level `from json`
  value (the deepest drsh takes) with `reduce` or `map` recursion, or a
  128-level tree, gives the same result (`IN_EVERY_BUILD` in
  `tests/browser/web.spec.mjs`). Deeper recursion (`RESULT_OR_RANGE_ERROR`,
  at 300 to 10,000 levels) gives either the result or a caught
  `RangeError` in each build, never an engine kill.

  The frames cost time as well: a CPU-bound app line takes about a
  quarter longer in `engine.wasm` than without them.
- **Source nesting.** oxc parses `main.ts` by recursive descent with no
  depth check, and its frames are on the browser's stack too: nested
  function expressions end Chromium's stack from about 350 levels.
  So `compile.rs` counts how deep `main.ts` nests before oxc runs
  (`nesting.rs`), in both builds: one level for each open bracket, and one
  for each prefix or right-associative operator or one-statement keyword
  until its expression ends (`;`, `,`, its bracket, or a line break after
  a value when the next line starts with a name or a literal). Past 256
  levels the app does not compile (`drsh::app::syntax`: "main.ts nests
  more than 256 levels deep here …", at that place in `main.ts`). The
  count may be higher than oxc's depth, never lower: a chain of `?`, `:`,
  `=` or `**` split over lines still counts, and where a `/` may start a
  regular expression or be a division (after `}`, `>`, `of`, `satisfies`
  or `keyof`) and the text up to the next `/` holds more than names, the
  scan follows both readings. A file with more than 16 such places does
  not compile either. The worst shape measured ends Chromium's stack at
  about 700 of these levels; the largest file in the repo's dependencies
  (minified bundles included) nests 105, and none of about 9,000 `.js` and
  `.ts` files under 64 KiB on the dev machine is refused. Below 256,
  QuickJS's own parser still throws a `RangeError` for some shapes sooner
  in `engine.wasm` than natively (about 200 nested arrays, 128 nested
  template literals), as for any depth between the two builds' limits.
- **The watchdog** is the page (decision 0014): the Worker says when an
  app call starts, with its time limit. Past the limit and 1 s (a long
  native built-in), or on Ctrl-C while an app runs, the page ends the Worker
  and starts a new one from the store, with the same session key: the
  files, the folder and the history are kept, the variables are not, and
  the terminal says so in one red line. A trap in the kernel or the shell
  does the same.
- **The store** (`web/browser/store.js`) is the `Store` host calls on
  IndexedDB (the database `dream:<path>`, such as `dream:/`, so two Dream
  sites on one origin keep apart): `files`, `inputs`, `commits`, `lines`,
  `sessions` and `meta` (the last login and counters), with the same rules
  as `sqlite.rs` (unfinished inputs become `interrupted` at load,
  `changed_since`, the retention of `prune`), but no undo records (no
  shadow replay). Calls run on a copy in memory, as the kernel's
  synchronous calls need, and queue their writes; the Worker flushes them
  in one IndexedDB transaction (`durability: "strict"`) after an input is
  accepted and after each commit, before any output of the line, so files
  survive a reload. `/tmp` is empty at each boot, as natively. One tab runs
  the computer (the Web Lock `dream-computer:<path>`, like `dream.lock`);
  another tab says so in the status badge and starts when the first one
  closes. The page holds the lock for its whole life, so a Worker restart
  (Ctrl-C, the watchdog, a trap) keeps it. Web Locks exist only in a secure
  context, so on plain http from any host but localhost the page does not
  start Dream, and says it needs https or localhost.
- Left out, as a page has no port: agent RPC, MCP, `dream run`, the chat
  box (its button is hidden), kernel and shell swaps, and supervisor
  upgrades. `help agents` says why.

The Playwright projects `web-chromium` and `web-firefox` run
`tests/browser/web.spec.mjs` on the site, after the project `web-build`
(`web.setup.mjs`) runs `just web-build` (skipped on Windows, which has no
pinned wasi-sdk).

## Container image

`just docker` builds `dream:dev` from `docker/Dockerfile` (build context: the
repo root, filtered by `.dockerignore`).

- A `rust:1.100.1-alpine` stage builds a static musl `dream` (release,
  stripped). cargo-chef builds the dependencies in their own layer, so a
  source change rebuilds only the workspace crates. The build fails if the
  binary is not static.
- The final image is `alpine:3.24.4` with only `/usr/local/bin/dream`. It
  runs as the user `dream` (uid and gid 10001), with `DREAM_HOME=/data` as a
  volume, and exposes 7777. Its command is
  `dream up --host 0.0.0.0 --no-open`, and `dream` is PID 1.
- The image binds `0.0.0.0` and Dream has no authentication, so anyone who
  can reach the published port gets the terminal. Publish it only on
  `127.0.0.1` (`-p 127.0.0.1:7777:7777`) or on a trusted network.
- `HEALTHCHECK` runs busybox `wget` every 10 s on `http://127.0.0.1:<port>/`.
  `dream up` writes the port it listens on to `$DREAM_HOME/port`, and the
  check reads it, so `--port`, `port` in `config.toml` and the next-free-port
  fallback all work (7777 if the file is missing). Dream writes a temp file
  and renames it, so the check never reads a half-written port. If it cannot
  write the file, it prints one `dream: cannot write the port file` line on
  stderr and runs on.
- `STOPSIGNAL SIGINT`: `docker stop` shuts dream down cleanly (exit code 0).
- Build info: the context has no `.git`, so the build args
  `DREAM_BUILD_SHA` (short hash) and `DREAM_BUILD_DATE` (commit date, UTC)
  become environment variables for the cargo build, for
  `crates/dream/build.rs` to read. `just docker` and CI pass them from git.
- The image is about 10.7 MB (target: under 30 MB). CI reports the size in the
  job summary.

`just docker-test` runs the container e2e tests (`tests/e2e/tests/container.rs`)
against `dream:dev` (or `DREAM_IMAGE`). `Dream::container()` creates a temp
named volume, runs the image with `--publish 127.0.0.1::7777`, reads the
banner's `Local:` line from `docker logs`, maps it to the published host
port, and waits until `/` answers. It gives the same `get()` and
`terminal()` as `Dream`, plus `exec()`, `logs()` and `restart()` (a new
container on the same volume). Dropping it removes the container and the
volume. The tests skip with a printed reason unless `DREAM_CONTAINER_TESTS=1`
(set by `just docker-test`), when `DREAM_SKIP_CONTAINER=1`, or when Docker
is not available. Locally, colima provides Docker (`mise exec -- colima start`).

## Dream's filesystem (inside the OS)

Dream has its own layout. It is not POSIX (the PRD excludes POSIX
compatibility), but the names are familiar:

| Path | Holds |
|---|---|
| `/home` | Your files. The shell starts here. |
| `/apps` | Userland TypeScript apps, one folder each, on the command path |
| `/sys` | Live read-only views, made on demand and never stored: `procs`, `history`, `info`, `audit` (the apps' syscalls, F9-03), and `apps.d.ts` (the `dream` module types, F5-02); and `src/drsh`, the source of the running shell (F9-03, decision 0009) |
| `/config` | Shell and system config: `/config/shell.toml` |
| `/tmp` | Scratch space, empty at each boot |

`help paths` explains it. The details are in "Layout" in [drsh.md](drsh.md).

## Runtime locations (on the host)

`DREAM_HOME` defaults to `~/.config/dream/` on Linux and macOS, and to
`%APPDATA%\dream\` on Windows.

- `config.toml`: settings
- `computers/default/dream.db` (with `-wal` and `-shm`): the journal and
  state of one computer, in SQLite. Only the `dream` crate writes it.
- `computers/default/dream.lock`: held by the `dream` process that runs the
  computer, so there is one writer
- `computers/default/kernel/kernel.wasm`: the computer's stored active
  kernel, if there is one. `dream up` runs it instead of the built-in
  kernel (`➜  Kernel:  active, <path>` in the banner). It reads only a
  regular file (not a link, a pipe or a device) of at most 32 MiB
  (`home::read_kernel`). If it cannot read it or the kernel cannot start,
  `dream up` fails and says to run `dream rescue`, which boots with the
  built-in kernel. A `shell.wasm` here is refused (the shell is sealed).
- `computers/default/apps.moved/`: the old host folder of apps
  (`computers/default/apps/<name>/main.ts`, before F5-01), renamed. If the
  boot finds `computers/default/apps/`, it moves each `<name>/main.ts` of
  it into Dream's own `/apps/<name>/main.ts` as one journaled input
  (`move-apps`) and its transition, then renames the folder to
  `apps.moved` (or `apps.moved-2`, …), and the banner says what moved
  (`➜  Apps:`). A name that `/apps` has already keeps Dream's copy. If the
  rename fails, the next boot moves the folder again, and an app that is in
  `/apps` with the same text counts as moved. Nothing reads the renamed
  folder. (Apps and the shell config, `/config/shell.toml`, live in
  Dream's own filesystem, not in host files.)
- `token`: the RPC bearer token, 64 hex digits from the OS random source,
  made at the first boot. On Unix it is made with mode 0600, and a later
  boot sets a file that others can read back to 0600. On Windows it keeps
  the access rules of `DREAM_HOME` (`%APPDATA%` is the user's own). An
  empty file gets a new token; a token of fewer than 32 characters stops
  the boot. Delete the file to make a new one.
- `admin`: the administrator key (F9-04, PRD S-05), made and kept like
  `token`: staging a kernel or shell and rolling one back through the port
  need it as the header `Dream-Admin`, besides the token.
- `computers/default/supervisor/`: the supervisor upgrades (F9-06):
  `upgrade.json` (a request in flight), `log.jsonl` (the newest 20
  records) and `<sha12>/dream[.exe]` (the kept binaries).
- `run.json`: `{"url": "http://127.0.0.1:<port>", "pid": <n>}` (after an
  upgrade, the pid is still the launcher's, the process the user started), written
  (temp file and rename) once `dream up` listens, and removed on a clean
  exit: Ctrl-C or SIGTERM on Unix; Ctrl-C, Ctrl-Break, closing the console,
  logoff or shutdown on Windows. A crash or SIGKILL leaves it; the next
  start replaces it.

## Fonts

The terminal font stack, vendored in `web/fonts/` with the licenses (versions
and sources in `web/fonts/README.md`):

1. JetBrains Mono (SIL OFL 1.1): variable woff2, regular and italic. Ligatures
   are off.
2. Symbols Nerd Font Mono (MIT): powerline, devicons, codicons and Font Awesome
   glyphs, as a fallback, so the main font stays unpatched.
3. The system emoji font (Apple Color Emoji, Segoe UI Emoji or Noto Color
   Emoji). It is not shipped.

The xterm.js `unicode11` addon gives wide glyphs and emoji the right cell
width.
