# Supervisor upgrade: `dream upgrade` and `supervisor.upgrade`

## What it is

The running supervisor (the `dream` process) is replaced by another dream
build without losing state (F9-06). It parks every session, commits them
to the store, hands its listening sockets to the new binary, which
resumes every session on the same URL and port. The process you started
stays as a small launcher; if the new binary fails its health check, the
launcher goes back to the old one and says why. Details: "Supervisor
upgrade by re-exec" in `docs/repo/architecture.md`.

## How to drive it

Start Dream with a temp `DREAM_HOME` (`--no-open --ready-json`), open a
terminal, `let x = 1`, `cd` somewhere. Then make a release and upgrade:

```sh
just supervisor-release            # target/supervisor/dream + its receipt
DREAM_HOME=<home> target/debug/dream upgrade target/supervisor/dream
```

Or as the administrator on `/rpc`: `supervisor.upgrade` with `binary` (an
absolute path) and `receipt` (JSON), header `Dream-Admin: <admin file>`.
`supervisor.status` shows the pid, the binary and the log. For a rollback,
upgrade to a binary that exits at once (the e2e fixture
`target/debug/broken-dream`, with a receipt for its sha256).

## What proves it works

- `dream upgrade` prints `Upgrading the supervisor to …` then `upgraded:
  the supervisor is now …`; the tab shows "Dream is upgrading its
  supervisor; this tab reconnects in a moment." and comes back with `$x`
  and the folder kept, in under 2 s.
- With no receipt: `the upgrade was refused: it has no test receipt …`,
  and nothing restarts.
- A broken binary: the log says `rolled back: it failed its health check:
  …` with the binary's own stderr, and the old supervisor serves again.
- `tests/e2e/tests/upgrade.rs` and `tests/browser/upgrade.spec.mjs`.

## Known limits

- The first fallback goes back to the binary that `dream up` was started
  from, by its path: if that file was replaced since, the fallback runs
  the replacement.
- A new binary that changes the store's schema cannot be rolled back to
  an older one that does not know it.
- One computer (`default`) and one upgrade at a time; an upgrade waits
  for no kernel swap and is refused while one is under way.
- The pause is measured on the reference machine; a much slower host may
  exceed 2 s.
