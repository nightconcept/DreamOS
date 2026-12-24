// /sys/apps.d.ts: the types of the `dream` module, for agents and editors.
// Dream {{version}} makes this file each time it is read; it is read-only.
// A tool is /apps/<name>/main.ts, with no import: `command`, `app`, `sys`,
// `SysError`, `Filesize`, `Duration`, `Datetime` and `Float` are globals of
// its sandbox. Copy this file next to main.ts to check a tool in an editor.
// See `help agents`, and docs/repo/syscalls.md for `sys`.

declare module "dream" {
  /** A size in bytes, like `1kb`. It compares and adds like its bytes. */
  export class Filesize {
    constructor(bytes: number | bigint);
    readonly bytes: number | bigint;
    valueOf(): number;
  }

  /** A length of time in nanoseconds, like `2sec`. It compares and adds like its nanoseconds. */
  export class Duration {
    constructor(ns: number | bigint);
    readonly ns: number | bigint;
    valueOf(): number;
  }

  /** A moment, with the UTC offset (in minutes) it was taken in. Every `Date` method works on it. */
  export class Datetime extends Date {
    constructor(ms: number, offsetMin?: number);
    readonly offsetMin: number;
  }

  /** A float that is a whole number, like `2.0`, so that it stays a float. */
  export class Float {
    constructor(value: number);
    readonly value: number;
    valueOf(): number;
  }

  /** A record: a plain object, its keys in order. A table row is one. */
  export interface Record {
    [key: string]: Value;
  }

  /**
   * A drsh value, as a tool gets it and gives it back. An int is a number,
   * or a `bigint` past 2^53. `null` is nothing. A list of records is a table.
   */
  export type Value =
    | null
    | boolean
    | number
    | bigint
    | string
    | Float
    | Filesize
    | Duration
    | Date
    | Value[]
    | Record;

  /** The type of a param. */
  export type ParamType = {{param_types}};

  /** The value a param of each type gives to `run`. */
  export interface ParamValues {
{{param_values}}
  }

  /** One param: an argument by position (in the order of `params`), or a flag, `--<name>`. */
  export interface Param<T extends ParamType = ParamType> {
    type: T;
    /** The value when the call does not give it. With none, the param must be given; a bool is false. */
    default?: Value;
    /** One line, shown by `help <tool>`. */
    description?: string;
  }

  /** The params of a tool, by name: a letter, then letters, digits, `-` and `_`. */
  export interface Params {
    [name: string]: Param;
  }

  /** The args `run` gets: one field per param. */
  export type Args<P extends Params> = { [K in keyof P]: ParamValues[P[K]["type"]] };

  /** A capability an app declares in `caps`: the syscalls it lets the app make. */
  export type Cap = "clock" | "term" | "fs.read" | "fs.write" | "proc" | "app" | "audit";

  /** A tool's definition. */
  export interface Command<P extends Params = Params> {
    /** The command's name: the name of its folder, /apps/<name>. */
    name: string;
    /** One line that says what it does, shown by `apps` and `help <name>`. */
    description: string;
    params?: P;
    /** The syscall ABI the app needs, `"MAJOR.MINOR"`; `"1.0"` when not given. `sys` needs `"1.1"`. */
    abi?: string;
    /** The capabilities the app needs; a syscall whose capability it does not declare fails with `denied`. */
    caps?: Cap[];
    /**
     * It gets copies of the args and of the pipeline input (`null` with no
     * input), and returns a value. It reaches the system only through
     * `sys`, as far as its `caps` allow; it has no network and no host:
     * {{limits}}.
     */
    run(args: Args<P>, input: Value): Value | undefined;
  }

  /** A failed syscall. `code` says why; docs/repo/syscalls.md lists the codes. */
  export class SysError extends Error {
    readonly name: "SysError";
    readonly code: SysErrorCode;
  }

  export type SysErrorCode =
    | "denied" | "abi" | "not_found" | "not_a_dir" | "is_a_dir" | "exists" | "too_big"
    | "full" | "too_deep" | "too_long" | "changed" | "protected" | "read_only"
    | "into_itself" | "bad_path" | "bad_argument" | "limit" | "ended" | "no_terminal"
    | "busy" | "interrupted" | "not_an_app" | "app_failed";

  /** A file or folder, as `ls` lists it. */
  export interface Entry {
    name: string;
    type: "file" | "dir";
    size: Filesize;
    modified: Datetime;
  }

  /** A process: a session, or a running app. */
  export interface Proc {
    id: number;
    kind: string;
    app: string;
    session: number;
    started: Datetime;
  }

  /** One audited syscall. */
  export interface AuditRecord {
    at: Datetime;
    session: number;
    pid: number;
    app: string;
    call: string;
    subject: string;
    result: "ok" | SysErrorCode;
  }

  /** The syscalls of the DreamKernel, syscall ABI 1.1. Each throws a `SysError` when it fails. */
  export interface Sys {
    fs: {
      /** "fs.read" */ stat(path: string): Entry;
      /** "fs.read" */ list(path?: string): Entry[];
      /** "fs.read" */ read(path: string): string;
      /** "fs.write" */ write(path: string, text: string): null;
      /** "fs.write" */ mkdir(path: string): null;
      /** "fs.write" */ remove(path: string): null;
      /** "fs.write" */ move(from: string, to: string): null;
      /** "fs.write" */ copy(from: string, to: string): null;
    };
    proc: {
      /** No capability: the app's own process. */
      self(): { pid: number; session: number; app: string; caps: Cap[]; abi: string };
      /** "proc" */ list(): Proc[];
      /** "proc": whether a session with this id was killed. */
      kill(id: number): boolean;
    };
    term: {
      /** "term" */ size(): { cols: number; rows: number };
      /** "term": write text to the terminal now. */
      write(text: string): null;
      /** "term": the next keys typed; it waits for them. */
      read(): string;
      /** "term": one line, echoed, with Backspace; Enter ends it. */
      readLine(prompt?: string): string;
    };
    app: {
      /** "app": the apps in /apps. */
      list(): string[];
      /** "app": run another app, with its params by name, and give its value. */
      run(name: string, args?: Record, input?: Value): Value;
    };
    clock: {
      /** "clock": the time now, from the kernel's clock. */
      now(): Datetime;
      /** "clock": milliseconds since the kernel booted. */
      monotonic(): number;
    };
    audit: {
      /** "audit": the last audited syscalls, oldest first. */
      list(): AuditRecord[];
    };
  }

  /** Define the tool, once, as the default export: `export default command({ name, description, params, run })`. */
  export function command<const P extends Params = {}>(definition: Command<P>): Command<P>;

  /** An effect an app asks for. Dream defines none an app may ask for, so `effects` is always `[]`. */
  export type Effect = never;

  /** What `init` and `update` give (PRD §5): the next state, and the effects to carry out. */
  export type Transition<S extends Value = Value> = Readonly<{
    state: S;
    effects: readonly Effect[];
  }>;

  /** A node of a surface/1 tree: a type, a stable id unique in the tree, and the props of its type (docs/repo/surfaces.md). */
  export type SurfaceNode =
    | { type: "text"; id: string; text: string; tone?: "body" | "strong" | "muted" | "success" | "warning" | "error" | "info" }
    | { type: "button"; id: string; label: string; primary?: boolean; disabled?: boolean }
    | { type: "input"; id: string; label: string; value?: string; placeholder?: string; disabled?: boolean }
    | { type: "list" | "row" | "column"; id: string; children?: SurfaceNode[] }
    | { type: "table"; id: string; columns: string[]; rows?: SurfaceCell[][]; sortable?: boolean }
    | { type: "panel"; id: string; title?: string; children?: SurfaceNode[] };

  /** A table cell: a value, or the text to show and the key to sort by. */
  export type SurfaceCell = string | number | boolean | null | { text: string; sort?: number | string };

  /** What `view` gives: a surface/1 tree, drawn beside the terminal, or a string (one text node). No HTML: drsh refuses it. */
  export type Surface = { surface: "surface/1"; title?: string; root: SurfaceNode } | string;

  /** The message `update` gets for a UI event on the app's surface. */
  export type UiEvent =
    | { type: "click"; id: string }
    | { type: "change"; id: string; value: string }
    | { type: "submit"; id: string; value: string };

  /**
   * An app with a state, a process (PRD §5): `run <name>` starts it, each
   * message (`app send <name> <msg>`, or the port's `app.send`) goes to
   * `update`, and `kill <name>` stops it. Its state is a drsh value, saved
   * with each message, so a restart finds it. Each handler runs in a fresh
   * sandbox, with the limits of a tool's call, and reads main.ts as it is
   * then: an edit takes effect at the next message, and the state stays.
   */
  export interface Process<S extends Value = Value, M extends Value = Value> {
    /** The app's name: the name of its folder, /apps/<name>. */
    name: string;
    /** One line that says what it does, shown by `apps` and `help <name>`. */
    description?: string;
    /** The syscall ABI the app needs, as for a tool. */
    abi?: string;
    /** The capabilities its handlers need, as for a tool. */
    caps?: Cap[];
    /** Its first state, when `run <name>` starts it with no saved state. */
    init(): Transition<S>;
    /** The next state from a message. If it throws, the state stays as it was, and the app runs on. */
    update(state: Readonly<S>, msg: Readonly<M>): Transition<S>;
    /** The state's surface, shown beside the terminal while the app runs; its UI events come to `update` as a `UiEvent`. */
    view?(state: Readonly<S>): Surface;
  }

  /** Define an app with a state, once, as the default export: `export default app({ name, init, update, view })`. */
  export function app<S extends Value = Value, M extends Value = Value>(
    definition: Process<S, M>,
  ): Process<S, M>;
}

declare const command: typeof import("dream").command;
declare const app: typeof import("dream").app;
declare const sys: import("dream").Sys;
declare const SysError: typeof import("dream").SysError;
type SysError = import("dream").SysError;
declare const Filesize: typeof import("dream").Filesize;
declare const Duration: typeof import("dream").Duration;
declare const Datetime: typeof import("dream").Datetime;
declare const Float: typeof import("dream").Float;
type Filesize = import("dream").Filesize;
type Duration = import("dream").Duration;
type Datetime = import("dream").Datetime;
type Float = import("dream").Float;
type Surface = import("dream").Surface;
type SurfaceNode = import("dream").SurfaceNode;
type UiEvent = import("dream").UiEvent;
