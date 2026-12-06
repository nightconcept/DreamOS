# Sessions, reconnects, shared history and concurrency

## What it is

Each terminal socket is one session. The server's first message is its
key; a reconnect with `?session=<key>` goes on in its saved folder, with
the shared history but no variables. History is shared by all sessions.
`ps` lists the open sessions and `kill <id>` ends another one. At most 64
sessions are open at once. All sessions share one filesystem; a line that
waits (`sleep`) commits only if nothing it used changed. See "History",
"Sessions and their cost" and "Concurrency" in `docs/repo/drsh.md`.

## How to drive it

Each `run` reconnects with the saved key (`resumed` in `--json`);
`--new-session` opens a new one, which starts in `~`.

```sh
just verify run 'cd /tmp' && just verify run 'pwd'                       # same session
just verify run --new-session 'echo from-session-a'
just verify run --new-session 'history | last 2'                # shared history
```

`ps` and `kill` need two sessions at once: run one in the background. The
session that started first has the lowest id:

```sh
just verify run --new-session 'sleep 20sec' > target/verify/bg.txt &
just verify run --new-session 'ps | select id kind' 'kill (ps | first | get id)'
cat target/verify/bg.txt
```

Concurrency: a waiting line whose files another session changes saves
nothing.

```sh
just verify run --new-session '"note" | save note.txt' 'mkdir d'
just verify run --new-session 'mv note.txt d | sleep 4sec' > target/verify/bg.txt &
just verify run --new-session 'rm --recursive d' '"f" | save d'
sleep 5; cat target/verify/bg.txt; just verify run --new-session 'cat note.txt'
```

## What proves it works

- `pwd` prints `/tmp`, and the transcript head of that run says `resumed`.
- `history | last 2` in the new session shows `echo from-session-a`, a
  line of another session.
- `ps | select id kind` lists two `browser` sessions. After the `kill`,
  the background run ends with:

  ```text
  ❯ sleep 20sec
  Session ended: killed by session 5.
  [closed]
  ```

- Concurrency: the waiting `mv` ends with
  `Error: drsh::shell::files_changed` and `× files changed by another
  session while this line waited; nothing was saved — run it again`, and
  `cat note.txt` still gives `note`.

## Known limits

- The helper closes its socket after each `run`, so a session stays open
  only while a `run` is in progress.
- A reconnect that comes before the server noticed the old socket close
  gets a new session; `run` then says `new: the old one was gone`.
- Testing 64 sessions needs 64 sockets at once: use the e2e harness.
