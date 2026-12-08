// /sys/apps.d.ts: the types of the `dream` module, for agents and editors.
// Dream {{version}} makes this file each time it is read; it is read-only.
// A tool is /apps/<name>/main.ts, with no import: `command`, `Filesize`,
// `Duration`, `Datetime` and `Float` are globals of its sandbox. Copy this
// file next to main.ts to check a tool in an editor. See `help agents`.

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

  /** A tool's definition. */
  export interface Command<P extends Params = Params> {
    /** The command's name: the name of its folder, /apps/<name>. */
    name: string;
    /** One line that says what it does, shown by `apps` and `help <name>`. */
    description: string;
    params?: P;
    /**
     * A pure transform: it gets copies of the args and of the pipeline
     * input (`null` with no input), and returns a value. It has no files,
     * no network and no host: {{limits}}.
     */
    run(args: Args<P>, input: Value): Value | undefined;
  }

  /** Define the tool, once, as the default export: `export default command({ name, description, params, run })`. */
  export function command<const P extends Params = {}>(definition: Command<P>): Command<P>;
}

declare const command: typeof import("dream").command;
declare const Filesize: typeof import("dream").Filesize;
declare const Duration: typeof import("dream").Duration;
declare const Datetime: typeof import("dream").Datetime;
declare const Float: typeof import("dream").Float;
type Filesize = import("dream").Filesize;
type Duration = import("dream").Duration;
type Datetime = import("dream").Datetime;
type Float = import("dream").Float;
