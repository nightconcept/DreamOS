# HANDOFF (delete me when you resume)

Paused by Danny on 2026-12-06 to move to another computer. The loop is stopped:
no cron tick, no agents. Everything needed is pushed to GitHub.

**Resume rule:** the session that resumes the loop follows this file, then
deletes it in its first commit (`git rm HANDOFF.md`,
`chore(loop): resume on <machine>; remove HANDOFF.md`). The orchestrate skill
says the same.

## 1. Set up the machine

1. Clone or pull: `git clone https://github.com/nightconcept/DreamOS ~/git/DreamOS`,
   then `git -C ~/git/DreamOS switch dev/0.1.0` and `git pull`.
2. `cd ~/git/DreamOS && mise trust && mise install` (Rust 1.100.1, Python 3.13.14,
   Node 24.18.0, just, colima, docker-cli).
3. `gh auth status` (the loop pushes item branches and reads CI), and `claude`
   on PATH (F4-03's chat box uses it).
4. `mise exec -- just test` once. It must be green before anything else.
5. Docker for container tests: `mise exec -- colima start`.

## 2. Where the loop stands

Done: F1, F2, F3 (all 13 items), F4-01 (RPC), F4-02 (MCP, `dream run`,
dream-instance skill), F4-04 (WebSocket origin + framing).

In review, both pushed (`item/F4-03` @ e879ee9, `item/F5-01` @ 79ed71b). Their
worktrees were on the old machine only. Recreate each with
`git worktree add .claude/worktrees/<id> item/<id>` and `mise trust` its `mise.toml`.

- **F4-03 · Chat box** (`status: reviewing`, round 1, panel). Built, with the
  corner button Danny asked for. The three panel seats were stopped mid-run,
  with no verdicts. Restart the full panel (Opus, Fable, Sonnet). The seat
  prompts are in the orchestrate skill's "Review panel" section, plus its panel
  hygiene rules.
- **F5-01 · Tools in /apps** (`status: reviewing`, round 1, panel). The Fable
  seat finished: `.claude/loop/reviews/F5-01-r1-fable.md`, CHANGES_REQUESTED,
  one P1 (`apps` shares the line's 10 s budget, so with looping tools it reports
  a working tool as "does not load" and exits 0). The Opus and Sonnet seats were
  stopped with no verdict; rerun those two, then merge the three into
  `F5-01-r1.md`. Fold this P2 into the fix round: the first-boot move follows
  symlinks in the old host folder (`home.rs:246`), so don't follow them.

Next after those: F5-02 (build tools from inside Dream, deps F5-01), then F9
(self-hosting; F9-07 chat repo mode was added with Danny), F6, F7.

## 3. Known traps (read before reviewing)

- `cargo test -p dream-e2e` does not rebuild `dream`. A reviewer who reverts
  product code must `cargo build -p dream` first, or the revert test is a
  false green (backlog row `loop-2026-12-06-02`).
- `loop.py merge` reads only a review section titled exactly
  `## P2 for the hardening backlog` (row `loop-2026-12-06-01`).
- When `merge` refuses (red CI, conflict), it does not move the item to
  `fixing`. Set `status: fixing` by hand, then `loop.py start <id> fixer`.
- DreamOS's `loop.py` has no `--seat`. Start the reviewer once (it pushes and
  starts CI), then spawn the three seats yourself.
- Windows CI catches what macOS does not (CRLF, connect timeouts). The merge
  checks CI on the exact commit, so wait for it.

## 4. Re-arm the loop

From a Claude Code session, recreate the tick with CronCreate (`7,27,47 * * * *`):

> DreamOS orchestrator tick. Follow the Tick procedure in
> ~/git/DreamOS/.claude/skills/orchestrate/SKILL.md. Use its loop script
> (`mise exec -- python3 .claude/skills/orchestrate/scripts/loop.py status|start|merge|log`,
> run in ~/git/DreamOS) for every mechanical step; it prints each agent's model
> and prompt. Spawn agents with the Agent tool as subagent_type general-purpose,
> that model, run_in_background true. Keep the tick short. If nothing changed and
> nothing is ready, say nothing beyond one line.

Record the cron id in `.claude/loop/cron.md`.

## 5. Not in this repo (on the old machine only)

- **dstack** (`~/git/dstack`): Danny's extracted loop kit, a local git repo with
  no remote, so it was not pushed. Danny decided home is the single source of
  truth: dstack's skills and scripts move into `~/git/home/skills` with a
  `dstack.toml` manifest of the portable kit, using plain skill names. Still
  open with Danny: which old `~/.claude/skills` to merge into home (the table is
  in the session), and whether to archive or delete the dstack repo after the move.
- **home repo**: the poteto research doc
  (`docs/research/poteto-agent-method.md`) and other changes may be uncommitted there.
- Six old skills (`implement`, `code-review`, `validate`, `plan`, `dispatch`,
  `handoff`) were deleted from `~/.claude/skills` and `~/.agents/skills` on the
  old machine. Don't reinstall them; dstack replaces them.
