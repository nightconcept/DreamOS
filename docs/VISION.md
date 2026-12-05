# Vision

**DreamOS: A Dream of Personal Computing.**

## Mission

Make a computer that is truly personal: one you shape by asking for what you
want, and that grows into exactly yours.

## Vision

Dream is a fantasy OS, the way PICO-8 is a fantasy console. It is a small,
complete computer, built on purpose from a few restricted primitives:

- one shell
- structured values
- a sealed set of builtins
- sandboxed apps
- one journal of everything that happened

The limits are the point. They make the whole system small enough to
understand, safe to change, and fun to explore.

Dream is AI-native. Later, a chat box stays open at all times. You talk to it
(by voice too, through speech to text and text to speech), and an AI agent
builds and extends the system for you while it runs. It is the "no-code" of
operating systems: you describe the tool you want, and it appears in Dream,
made from the same primitives you could use yourself. In the far future that
agent lives inside Dream. For now it is Claude, outside the OS, talking in
through Dream's port.

Dream is an experiment in a new kind of computer, not a replacement for the
one you have. We build it to find out what personal computing feels like when
the computer can grow with you.

## How we decide

Danny does not watch every step. When a choice is open, decide by these
principles, in this order:

1. **Safe and recoverable.** Never lose the user's data. Never let untrusted
   code out of its sandbox. Every change can be undone or replayed
   (threat model; decision 0003).
2. **Small and legible.** Prefer fewer, deeper primitives over more features.
   A part that only an expert can follow does not belong in a fantasy OS. If
   the primitives can build it, do not add a new one.
3. **Personal.** Defaults serve one person shaping their own computer. Make
   it easy to extend with new apps under new names. The base stays a sealed
   reference.
4. **Predictable for humans and agents.** Behave the way an LLM agent would
   expect: Nushell first, then POSIX and CLI conventions (decision 0006).
   Humans and agents use the same interfaces.
5. **Delightful.** A calm, premium, flat terminal: Tokyo Night, crisp type, no
   noise (decision 0004). The details are the product.
6. **Built to learn.** Ship the smallest version that teaches us something.
   Record real decisions (`docs/decisions/`). Move the rest to the backlog.

If a choice still needs Danny after these principles, block that one item and
ask. Keep the rest of the loop moving.
