# 0001 · Storage and versions: journal plus a Merkle state tree in SQLite

- Status: Accepted
- Date: 2026-12-05
- Deciders: Danny (with the orchestrator)
- Related: PRD §5 (execution sequence), §8 (unified persistence, D-01 to
  D-07), §9 (replay), §17 (performance); ROADMAP F3-02; drsh.md
  "Concurrency"

## Context

Dream keeps one logical computer: files, session variables, history, apps and
later processes, mailboxes and capabilities. The PRD asks for four things:

- every retained committed revision can be recovered (D-01)
- a revision can be forked without changing the live computer (D-03)
- a restore creates a new revision instead of rewriting history (D-04)
- a failure can be replayed exactly (§9)

A revision must commit in the same transaction as the state change, the
effect outbox and the event order (§5, step 5).

The load is small: one writer, one machine, about 10 events per second and
100 actors (§17). SQLite in WAL mode with `synchronous=FULL` commits in about
1 to 5 ms on an SSD, so the database engine is not the bottleneck. The real
cost risk is rewriting a large state on every change.

## Decision

1. **Event-sourced journal.** Each accepted input is appended to an ordered
   journal in SQLite before it runs. The journal is the source of truth for
   replay.
2. **Merkle state tree.** The state, including the filesystem, is a tree of
   content-addressed nodes in the style of Irmin and the Git object model. A
   change rewrites only the nodes from the changed leaf up to the root. A
   revision is a small record that points to the root hash and its parent
   revision. Revisions share every unchanged node.
3. **One SQLite database for each computer.** It holds the journal, the tree
   nodes, the revision records and the effect outbox. One transaction commits
   a revision. Large files are stored content-addressed in a blob store next
   to the database. Their blobs are synced before the transaction that refers
   to them (D-07).
4. **Checkpoints and retention.** Periodic checkpoints make restores fast.
   Garbage collection removes unreachable nodes only under explicit retention
   policies. Pinned revisions and crash references are never collected
   (D-05).
5. **Git only at the edges.** App source and configuration can be imported
   from and exported to Git. Runtime revisions are not Git commits (§8).
6. **Optimistic concurrency.** A line records the versions of the paths it
   reads and writes. It commits only if none of them changed meanwhile.
   Otherwise nothing is applied (F2-04, drsh.md "Concurrency"). With the
   tree, this check becomes a compare of node hashes.

## Alternatives

- **Git as the store.** A Git commit cannot join a SQLite transaction. Git
  slows down with thousands of commits per hour. It models only file trees,
  not process state or capabilities. Rejected; Git is kept for import and
  export.
- **Snapshot the whole state for each revision.** This is simple, but the
  cost grows with the size of the state on every change. Rejected.
- **Journal only, with no state tree.** A restore would have to replay all
  of history, and forks would be costly. Rejected. Checkpoints over the tree
  give fast restores.
- **Datomic-style database of immutable facts.** It is a good model for
  "as of" reads. A full fact store and query layer is too much for the MVP.
  We borrow the idea, not the system.
- **Prolly trees (Dolt, Noms).** They diff and merge very large maps fast.
  Dream merges source, not state (A18), so this is not needed now. Revisit
  if a state merge becomes necessary.
- **CRDTs (Automerge).** These are for multi-device sync, which is a PRD
  non-goal. Revisit if that changes.
- **Another storage engine (LMDB, RocksDB, sled).** SQLite gives more speed
  than Dream needs, plus WAL durability, easy backups and inspection. No
  reason to change.

## Consequences

- **F3-02 (the MVP)** builds the first slice: the journal and atomic per-line
  commits in SQLite, keeping the F2-04 concurrency rule. A flat table of files
  is acceptable in F3-02, if its schema leaves room for tree nodes and
  revision records without a breaking migration.
- **After the MVP**, revisions, fork, restore and the Merkle tree build on
  that slice, behind the same Host filesystem primitives. drsh does not
  change.
- **If more speed is needed**, group commit (one fsync for several
  transitions) gives a further 10x or more, before any change of engine.
- **Exports** (D-02) serialize the reachable nodes, the blobs and the
  manifests of one revision. Secrets are stored as references, not inside
  the tree (S-06).
