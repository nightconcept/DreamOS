# 0012 · Packages and distros live in a content-addressed store

- Status: Accepted (built after the MVP)
- Date: 2026-12-05
- Deciders: Danny (with the orchestrator); accepted 2026-12-05
- Related: PRD §8 (D-02, D-07), §11 (S-09), §15 (distros);
  [0001](0001-storage.md), [0010](0010-one-computer-per-person.md),
  [0011](0011-versioned-syscall-abi.md)

## Context

People will share apps and whole distros such as Apollo. Two packages can
need different versions of a third package, or different versions of the
syscall ABI. Two packages can also want the same command name. In
traditional package managers, a version conflict blocks the install or
silently breaks the other package.

## Decision

1. **A content-addressed store.** Every package version is stored once, under
   the hash of its content, in Dream's content-addressed store (the blob store
   from decision 0001). Versions never overwrite each other. Many versions can
   exist side by side.
2. **Dependencies are pinned when a package is built, not when it is
   installed.** A package's manifest pins its dependencies by hash (a
   lockfile), plus the syscall ABI it needs (decision 0011). At run time each
   app sees exactly its own pinned closure. Two apps can use different
   versions of the same dependency without conflict. This is the Nix and Guix
   model.
3. **Names point to hashes.** `/apps/<name>` points to a package hash.
   Installing, upgrading or rolling back moves that pointer atomically. Each
   change is a revision, so you can always go back. The only real conflict is
   two packages that want the same command name. Dream asks the owner to
   choose or to set an alias. Builtins and keywords always win (decision
   0009).
4. **A package is:**
   - the app source, plus a manifest with name, version, description,
     dependencies by hash, required ABI and requested capabilities
   - content-addressed and optionally signed (PRD S-09)

   Installing one goes through Dream's port or `install`, with no file shares
   (decision 0008). It shows the requested capabilities for consent.
5. **A distro is:**
   - a manifest that pins an exact sealed Dream release (shell, builtins,
     kernel ABI range), package hashes, startup apps, default configuration
     and requested capabilities
   - itself content-addressed, so it is reproducible from pinned inputs
   - never carrying personal secrets or user data (PRD A32)

   Installing a distro into a fresh computer gives the same result every
   time. Distros are a way to share a curated setup, not shared computers
   (decision 0010).
6. **Garbage collection.** Packages that nothing points to, and that no
   retained revision needs, are collected under the retention policy (PRD
   D-05).

## Alternatives

- **A single global version for each package** (apt- and npm-style
  resolution). Conflicts at install time, and fragile upgrades. Rejected.
- **Vendor everything into each app.** No sharing, large duplication, and no
  integrity per dependency. Rejected; content addressing removes duplicates
  automatically.

## Consequences

- Packages and distros are built after the MVP (PRD M5), together. ROADMAP
  holds them as a post-MVP feature.
- The blob store and revisions from decision 0001 carry most of the
  machinery, so the storage work in F3 and the revisions work after the MVP
  already lead here.
- Package formats, signing keys and a registry need their own decision
  records when they are built.
