# P2 rows waiting for F3-05 (add as backlog files after it merges)

From F3-04 r1–r3 (see reviews/F3-04-r1.md, r2.md, r3.md):
- Two helpers running at once lose updates to `current.json`, so run numbers repeat
- A saved pid is trusted without checking that it is still dream (pid reuse after a reboot)
- `down` probes only 127.0.0.1, not `[::1]`
- `waitForPrompt` in screenshot.mjs makes a typed shot fail when the page has no `❯`
- Some feature-file recipes need POSIX tools on Windows
- The killed-`restart` path of the state fix has no test
- The kill-before-ready test is skipped on Windows
- After a killed `restart`, dream is ready but `run`/`doctor` refuse until `down` + `up`
- A small window in `up` can leave an empty temp folder
- SKILL.md:36-37: "It prints the URL…" now reads as if `down` prints it; line not wrapped
- tests/browser/pixel-ratio.spec.mjs:36 (DPR 2, dom renderer) is flaky: reads the last column before it is drawn (failed in F3-05 CI and after the F3-04 merge) → F3-07
- crates/dream e2e `files.rs a_waiting_line_checks_the_limits_again_when_it_commits` flaked once under load ("filesystem is full", load ~7–8; 5/5 reruns green); likely the unidentified row merge-f3-03c-01
- Timing-based e2e tests fail under heavy machine load (load 20–27 during F3-07's repeat runs): `apps.rs an_app_that_needs_too_much_memory_is_stopped` hit `time_limit`; see also files.rs waiting-line flake
