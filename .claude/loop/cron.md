# Cron

job: 7df7764f
created: 2026-12-04
cadence: 7,27,47 * * * *
session: started from the home repo; agents run as general-purpose with role files, and worktrees are created by hand
cleaned: 2026-12-05

## Paused 2026-12-05 22:29
Danny paused the loop. Cron job 7df7764f deleted. F3-10's r1 fixer is finishing (c54d8d8, just ready READY, CI running); no new agents start. To resume: re-create the cron tick and start F3-10's r2 review.

## Resumed 2026-12-06 08:19
Cron job 4d435801 (7,27,47 * * * *), expires after 7 days.

## 2026-12-06 08:52
Tick prompt now uses loop.py for mechanical steps. Cron job 5d263ae6 replaces 4d435801 (same schedule, expires after 7 days).

## Paused 2026-12-06 15:30
Cron 5d263ae6 deleted. Follow HANDOFF.md to resume on another computer.

## Resumed 2026-12-07 21:13 on tidus (NixOS)
Cron job 7c169692 (7,27,47 * * * *), session-only. Panel seats restarted: F4-03 opus/fable/sonnet, F5-01 opus/sonnet (F5-01 fable r1 already done).
Machine notes: mise python/node installed with MISE_ALL_COMPILE=false (nix-ld); Playwright Chromium libs via untracked mise.local.toml (NIX_LD_LIBRARY_PATH, GC roots in ~/.local/share/dreamos-nixld); docker is native (no colima); gh not yet logged in.

## 2026-12-07 22:45
Hourly keep-going cron 9af178ff (53 * * * *) added at Danny's request, alongside the tick 7c169692. Both session-only.

## Paused 2026-12-11 08:14
Danny turned off the ticks. Crons 7c169692 (tick) and 9af178ff (hourly check) deleted. Nothing in flight; only F8-02 is open, blocked on Danny: the macOS quick-start check and `mise exec -- just release 0.1.0` (docs/repo/release-0.1.0.md). After the release, mark F8-02 done. To resume, re-create the tick cron.
