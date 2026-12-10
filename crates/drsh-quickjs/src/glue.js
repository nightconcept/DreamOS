// The glue:
//
// - takes the JS built-ins that it calls later, once, before the app's code
//   runs, and calls them as local functions (prototype methods through
//   `apply`). An app that patches a built-in (`Object.is = () => true`,
//   `Array.prototype.map = …`) changes only what its own code sees. Nothing
//   below looks up a built-in's method at run time; keep it so.
// - makes every object it hands to the engine and reads later without a
//   prototype (`create(null)`), and freezes it: a proxy's handler, a
//   property descriptor, the object it returns. An app that adds a field
//   to `Object.prototype` (`Object.prototype.getPrototypeOf = …`, `get`,
//   `value`) cannot add a trap to a proxy or a field to a descriptor. The
//   glue calls no method that reads `Symbol.species` or a `then`.
// - makes time and randomness recorded: `Date` reads the recorded clock
//   (the moment the call started), `performance` is gone, and
//   `Math.random` is seeded.
// - reads the app's definition (`describe`), and calls its `run` and
//   writes its value as wire text (`call`). The wire format is in
//   `crates/drsh/src/value.rs`. Values from drsh into the app are built in
//   Rust (`sandbox.rs`), not here.

const RealDate = Date;
const { apply, construct, get: reflectGet, defineProperty: reflectDefine, deleteProperty } = Reflect;
const { defineProperty, freeze, getPrototypeOf, keys, is, create } = Object;
const { isSafeInteger, isInteger, isNaN: numberIsNaN } = Number;
const { isArray } = Array;
const { stringify: jsonStringify, parse: jsonParse } = JSON;
const { hasOwn } = Object;
const { slice: stringSlice, charAt } = String.prototype;
const { push: arrayPush } = Array.prototype;
const HOST_SYS = hostSys;
const { imul } = Math;
const { getTime } = RealDate.prototype;
const ObjectPrototype = Object.prototype;
const { toString: functionText } = Function.prototype;
const { startsWith } = String.prototype;
const { exec } = RegExp.prototype;
const BigIntOf = BigInt;
const NumberOf = Number;
const StringOf = String;
const RangeErrorOf = RangeError;
const TypeErrorOf = TypeError;
const ErrorOf = Error;

// The snapshot's fields, read once, before the app's code runs.
const NOW_MS = snapshot.now_ms;
const OFFSET_MIN = snapshot.offset_min;
const SEED = snapshot.seed;
const MAX_TEXT = snapshot.max_text;

// A data property's descriptor, with no prototype: a `get`, `set` or
// `value` that an app puts on `Object.prototype` is not one of its fields.
function data(value, writable, enumerable, configurable) {
  const d = create(null);
  d.value = value;
  d.writable = writable;
  d.enumerable = enumerable;
  d.configurable = configurable;
  return freeze(d);
}

function define(name, value) {
  defineProperty(globalThis, name, data(value, false, false, false));
}

// --- Time and randomness: only recorded sources -------------------------

// Local time is the recorded UTC offset of the call (`offset_min`), not the
// host's time zone: the local-time methods of `Date` (`getHours`,
// `setDate`, `toString`, `getTimezoneOffset`, …), the constructor with
// year, month, … and parsing a time with no zone all use that one fixed
// offset, with no daylight saving rules. So a replayed call sees the same
// local time, and the host's time zone never reaches the app.
const DateProto = RealDate.prototype;
const {
  setTime,
  getTimezoneOffset: hostZoneOffset,
  getUTCFullYear, getUTCMonth, getUTCDate, getUTCDay, getUTCHours, getUTCMinutes, getUTCSeconds,
  getUTCMilliseconds, setUTCFullYear, setUTCMonth, setUTCDate, setUTCHours, setUTCMinutes,
  setUTCSeconds, setUTCMilliseconds,
} = DateProto;
const { UTC: realUTC, parse: realParse } = RealDate;
const OFFSET_MS = OFFSET_MIN * 60000;
// A date whose UTC fields are `d`'s local fields.
const shifted = (d) => new RealDate(apply(getTime, d, []) + OFFSET_MS);
const fromLocal = (ms) => ms - OFFSET_MS;
// A time with a zone (`Z`, `GMT`, `UTC`, `+01:00`), or a date-only ISO
// form (`2024-01-15`, UTC by the spec), is parsed as it is; any other time
// was read in the host's zone, so it is moved to the recorded offset.
const HAS_ZONE = /(?:Z|GMT|UTC|UT|[+-]\d{2}(?::?\d{2})?)(?:\s*\([^)]*\))?\s*$/i;
function localParse(text) {
  const s = StringOf(text);
  const t = realParse(s);
  if (numberIsNaN(t) || apply(exec, HAS_ZONE, [s]) !== null) return t;
  const host = apply(hostZoneOffset, new RealDate(t), []);
  return t - host * 60000 - OFFSET_MS;
}
const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const pad = (n, width) => {
  let t = StringOf(n);
  while (t.length < width) t = `0${t}`;
  return t;
};
const yearText = (y) => (y < 0 ? `-${pad(-y, 4)}` : pad(y, 4));
const zoneText = () => {
  const m = OFFSET_MIN < 0 ? -OFFSET_MIN : OFFSET_MIN;
  return `GMT${OFFSET_MIN < 0 ? "-" : "+"}${pad((m / 60) | 0, 2)}${pad(m % 60, 2)}`;
};
// The local fields of a date, or `undefined` if it is invalid.
function fields(d) {
  const s = shifted(d);
  if (numberIsNaN(apply(getTime, s, []))) return undefined;
  return {
    y: apply(getUTCFullYear, s, []),
    mo: apply(getUTCMonth, s, []),
    d: apply(getUTCDate, s, []),
    wd: apply(getUTCDay, s, []),
    h: apply(getUTCHours, s, []),
    mi: apply(getUTCMinutes, s, []),
    se: apply(getUTCSeconds, s, []),
  };
}
const dateOnly = (f) => `${DAYS[f.wd]} ${MONTHS[f.mo]} ${pad(f.d, 2)} ${yearText(f.y)}`;
const timeOnly = (f) => `${pad(f.h, 2)}:${pad(f.mi, 2)}:${pad(f.se, 2)} ${zoneText()}`;
const localeDate = (f) => `${pad(f.mo + 1, 2)}/${pad(f.d, 2)}/${yearText(f.y)}`;
const localeTime = (f) => `${pad(f.h % 12 === 0 ? 12 : f.h % 12, 2)}:${pad(f.mi, 2)}:${pad(f.se, 2)} ${f.h < 12 ? "AM" : "PM"}`;
function text(make) {
  return function () {
    const f = fields(this);
    return f === undefined ? "Invalid Date" : make(f);
  };
}
const localString = text((f) => `${dateOnly(f)} ${timeOnly(f)}`);
const local = create(null);
local.toString = localString;
local.toDateString = text(dateOnly);
local.toTimeString = text(timeOnly);
local.toLocaleString = text((f) => `${localeDate(f)}, ${localeTime(f)}`);
local.toLocaleDateString = text(localeDate);
local.toLocaleTimeString = text(localeTime);
local.getTimezoneOffset = function getTimezoneOffset() {
  return numberIsNaN(apply(getTime, this, [])) ? NaN : -OFFSET_MIN;
};
for (const [name, utc] of [
  ["getFullYear", getUTCFullYear], ["getMonth", getUTCMonth], ["getDate", getUTCDate],
  ["getDay", getUTCDay], ["getHours", getUTCHours], ["getMinutes", getUTCMinutes],
  ["getSeconds", getUTCSeconds], ["getMilliseconds", getUTCMilliseconds],
]) {
  local[name] = function () {
    return apply(utc, shifted(this), []);
  };
}
for (const [name, utc] of [
  ["setFullYear", setUTCFullYear], ["setMonth", setUTCMonth], ["setDate", setUTCDate],
  ["setHours", setUTCHours], ["setMinutes", setUTCMinutes], ["setSeconds", setUTCSeconds],
  ["setMilliseconds", setUTCMilliseconds],
]) {
  local[name] = function (...args) {
    const s = shifted(this);
    apply(utc, s, args);
    return apply(setTime, this, [fromLocal(apply(getTime, s, []))]);
  };
}
local.getYear = function getYear() {
  return apply(getUTCFullYear, shifted(this), []) - 1900;
};
for (const name of keys(local)) {
  defineProperty(DateProto, name, data(local[name], true, false, true));
}
// `Date.parse` reads a time with no zone at the recorded offset too.
defineProperty(RealDate, "parse", data(localParse, true, false, true));

// `Date` reads the recorded clock, not the host's. A proxy keeps
// `Date.prototype`, so `instanceof Date` still holds for every date, a
// `Datetime` too. It is installed before `Datetime` is defined, so
// `Datetime` extends it, and `Date.prototype.constructor` points at it: no
// path leads to the host clock.
//
// The handler has no prototype and is frozen. A proxy looks up each trap
// on its handler when it is used, so with `Object.prototype` above the
// handler, an app could add the traps this one does not define
// (`getPrototypeOf`, `has`, `ownKeys`, …) and get the real `Date` as
// their `target`.
const recordedNow = () => NOW_MS;
const dateHandler = create(null);
dateHandler.construct = (target, args, newTarget) => {
  if (args.length === 0) return construct(target, [recordedNow()], newTarget);
  if (args.length === 1) {
    const v = args[0];
    return construct(target, [typeof v === "string" ? localParse(v) : v], newTarget);
  }
  // Year, month, … are local time.
  return construct(target, [fromLocal(apply(realUTC, RealDate, args))], newTarget);
};
dateHandler.apply = () => apply(localString, new RealDate(recordedNow()), []);
dateHandler.get = (target, key, receiver) => (key === "now" ? recordedNow : reflectGet(target, key, receiver));
const RecordedDate = new Proxy(RealDate, freeze(dateHandler));
defineProperty(RealDate, "now", data(recordedNow, false, false, false));
defineProperty(RealDate.prototype, "constructor", data(RecordedDate, false, false, false));
defineProperty(globalThis, "Date", data(RecordedDate, true, false, true));

// `performance.now()` reads the host clock.
deleteProperty(globalThis, "performance");

// --- No eval and no Function constructors (PRD §5 safety profile) ---------

// An app may not compile code at run time: `eval`, `new Function(…)`, and
// the constructors of generator, async and async generator functions
// (reachable as `(function* () {}).constructor`). Each is replaced by a
// proxy whose call and construct throw an `EvalError`; the proxy keeps
// `.prototype`, so `instanceof Function` still holds.
const EvalErrorOf = EvalError;
const noEval = (what) => () => {
  throw new EvalErrorOf(`an app may not use ${what}: it compiles code at run time (PRD §5)`);
};
const evalHandler = (what) => {
  const h = create(null);
  h.apply = noEval(what);
  h.construct = noEval(what);
  return freeze(h);
};
defineProperty(globalThis, "eval", data(new Proxy(eval, evalHandler("`eval`")), true, false, true));
for (const sample of [function () {}, function* () {}, async function () {}, async function* () {}]) {
  const proto = getPrototypeOf(sample);
  const Real = proto.constructor;
  const blocked = new Proxy(Real, evalHandler("the Function constructor"));
  defineProperty(proto, "constructor", data(blocked, false, false, false));
  if (Real === Function) defineProperty(globalThis, "Function", data(blocked, true, false, true));
}

// `Math.random` is seeded, so a replayed call draws the same numbers.
// Mulberry32: small and fast, not for cryptography.
let randomState = SEED >>> 0;
reflectDefine(
  Math,
  "random",
  data(
    function random() {
      randomState = (randomState + 0x6d2b79f5) >>> 0;
      let t = randomState;
      t = imul(t ^ (t >>> 15), t | 1);
      t ^= t + imul(t ^ (t >>> 7), t | 61);
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    },
    true,
    false,
    true,
  ),
);

// --- The value types ------------------------------------------------------

const I64_MIN = -9223372036854775808n;
const I64_MAX = 9223372036854775807n;

// Define the field `key` of a new value: defined, not set, so a setter that
// an app puts on `Object.prototype` does not run.
function field(object, key, value) {
  reflectDefine(object, key, data(value, true, true, true));
}

// A whole number as drsh keeps it: a number when it is safe, else a BigInt.
function whole(n, what) {
  if (typeof n === "bigint") {
    if (n < I64_MIN || n > I64_MAX) throw new RangeErrorOf(`${what} must fit in 64 bits`);
    return isSafeInteger(NumberOf(n)) ? NumberOf(n) : n;
  }
  if (!isSafeInteger(n)) throw new RangeErrorOf(`${what} must be a whole number`);
  return n;
}

// A size in bytes. It compares and adds like its number of bytes.
class Filesize {
  constructor(bytes) {
    field(this, "bytes", whole(bytes, "a Filesize"));
    freeze(this);
  }
  valueOf() {
    return NumberOf(this.bytes);
  }
}

// A length of time in nanoseconds. It compares and adds like its number of
// nanoseconds.
class Duration {
  constructor(ns) {
    field(this, "ns", whole(ns, "a Duration"));
    freeze(this);
  }
  valueOf() {
    return NumberOf(this.ns);
  }
}

// A moment, with the UTC offset (in minutes) it was taken in. It is a
// `Date`, so every `Date` method works on it.
class Datetime extends RecordedDate {
  constructor(ms, offsetMin = 0) {
    super(ms);
    if (numberIsNaN(apply(getTime, this, []))) throw new RangeErrorOf("a Datetime must be a valid time");
    if (!isInteger(offsetMin)) throw new RangeErrorOf("a UTC offset is whole minutes");
    field(this, "offsetMin", offsetMin);
  }
}

// A float that is a whole number, like `2.0`. JS has one number type, so a
// whole float comes to the app as a `Float`, to stay a float when the app
// returns it. Other floats are plain numbers.
class Float {
  constructor(value) {
    field(this, "value", NumberOf(value));
    freeze(this);
  }
  valueOf() {
    return this.value;
  }
  toString() {
    return StringOf(this.value);
  }
  toJSON() {
    return this.value;
  }
}

for (const type of [Filesize, Duration, Datetime, Float]) {
  freeze(type.prototype);
  freeze(type);
}

// --- command() -------------------------------------------------------------

let defined;
let kind = "command";
let calls = 0;

// `export default command({ name, description, params, run })`. The
// compiler turns the export into a plain call, so this records the
// definition.
function command(definition) {
  calls++;
  if (calls > 1) throw new ErrorOf("main.ts calls command() more than once; an app defines one command");
  if (definition === null || typeof definition !== "object") {
    throw new TypeErrorOf("command() needs an object: command({ name, description, params, run })");
  }
  defined = definition;
  return definition;
}
freeze(command);

function app(definition) {
  calls++;
  if (calls > 1) throw new ErrorOf("main.ts calls command() or app() more than once; an app defines one");
  if (definition === null || typeof definition !== "object") {
    throw new TypeErrorOf("app() needs an object: app({ name, init, update, view })");
  }
  kind = "app";
  defined = definition;
  return definition;
}
freeze(app);

define("command", command);
define("app", app);
define("Filesize", Filesize);
define("Duration", Duration);
define("Datetime", Datetime);
define("Float", Float);


function decode(w) {
  if (w === null || typeof w === "boolean" || typeof w === "string") return w;
  if (isArray(w)) {
    const out = [];
    for (let i = 0; i < w.length; i++) reflectDefine(out, i, data(decode(w[i]), true, true, true));
    return out;
  }
  const own = (key) => hasOwn(w, key);
  const wholeOf = (text) => {
    const n = BigIntOf(text);
    return isSafeInteger(NumberOf(n)) ? NumberOf(n) : n;
  };
  if (own("int")) return wholeOf(w.int);
  if (own("float")) {
    const f = NumberOf(w.float);
    return isInteger(f) && !is(f, -0) ? new Float(f) : f;
  }
  if (own("filesize")) return new Filesize(wholeOf(w.filesize));
  if (own("duration")) return new Duration(wholeOf(w.duration));
  if (own("datetime")) return new Datetime(NumberOf(w.datetime.ms), w.datetime.offset);
  if (own("record")) {
    const out = {};
    const pairs = w.record;
    for (let i = 0; i < pairs.length; i++) field(out, pairs[i][0], decode(pairs[i][1]));
    return out;
  }
  if (own("table")) {
    const { columns, rows } = w.table;
    const out = [];
    for (let r = 0; r < rows.length; r++) {
      const row = {};
      for (let c = 0; c < columns.length; c++) field(row, columns[c], decode(rows[r][c]));
      reflectDefine(out, r, data(row, true, true, true));
    }
    return out;
  }
  throw new TypeErrorOf("a syscall gave a value with no JS form");
}

class SysError extends ErrorOf {
  constructor(code, message) {
    super(message);
    reflectDefine(this, "name", data("SysError", true, false, true));
    reflectDefine(this, "code", data(StringOf(code), false, true, false));
  }
}
freeze(SysError.prototype);
freeze(SysError);

function syscall(request) {
  const answer = jsonParse(HOST_SYS(request));
  if (hasOwn(answer, "error")) throw new SysError(answer.error.code, answer.error.message);
  return decode(answer.ok);
}

const LONE = /[\uD800-\uDFFF]/u;

function str(value, what) {
  if (typeof value !== "string") throw new TypeErrorOf(`${what} must be a string`);
  if (apply(exec, LONE, [value]) !== null) throw new TypeErrorOf(`${what} has a lone surrogate`);
  return jsonStringify(value);
}

function valueText(value, what) {
  const wire = encode(value);
  if (!apply(startsWith, wire, ['{"value":'])) throw new TypeErrorOf(`${what} has no drsh value`);
  return wire;
}

const sysCall = (name, rest = "") => syscall(`{"call":${jsonStringify(name)}${rest}}`);

const sysFs = create(null);
sysFs.stat = (path) => sysCall("fs.stat", `,"path":${str(path, "path")}`);
sysFs.list = (path = ".") => sysCall("fs.list", `,"path":${str(path, "path")}`);
sysFs.read = (path) => sysCall("fs.read", `,"path":${str(path, "path")}`);
sysFs.write = (path, text) => sysCall("fs.write", `,"path":${str(path, "path")},"text":${str(text, "text")}`);
sysFs.mkdir = (path) => sysCall("fs.mkdir", `,"path":${str(path, "path")}`);
sysFs.remove = (path) => sysCall("fs.remove", `,"path":${str(path, "path")}`);
sysFs.move = (from, to) => sysCall("fs.move", `,"from":${str(from, "from")},"to":${str(to, "to")}`);
sysFs.copy = (from, to) => sysCall("fs.copy", `,"from":${str(from, "from")},"to":${str(to, "to")}`);

const sysProc = create(null);
sysProc.self = () => sysCall("proc.self");
sysProc.list = () => sysCall("proc.list");
sysProc.kill = (id) => {
  if (!isSafeInteger(id) || id < 0) throw new TypeErrorOf("id must be a whole number");
  return sysCall("proc.kill", `,"id":${StringOf(id)}`);
};

const sysTerm = create(null);
sysTerm.size = () => sysCall("term.size");
sysTerm.write = (text) => sysCall("term.write", `,"text":${str(text, "text")}`);
sysTerm.read = () => sysCall("term.read");
sysTerm.readLine = (prompt) => {
  if (prompt !== undefined) sysTerm.write(prompt);
  let line = "";
  for (;;) {
    const keys = sysTerm.read();
    if (apply(charAt, keys, [0]) === "\x1b") continue;
    let echo = "";
    for (let i = 0; i < keys.length; i++) {
      const key = apply(charAt, keys, [i]);
      if (key === "\r" || key === "\n") {
        sysTerm.write(`${echo}\r\n`);
        return line;
      }
      if (key === "\x7f" || key === "\b") {
        if (line.length > 0) {
          line = apply(stringSlice, line, [0, -1]);
          echo += "\b \b";
        }
      } else if (key >= " ") {
        line += key;
        echo += key;
      }
    }
    if (echo !== "") sysTerm.write(echo);
  }
};

const sysApp = create(null);
sysApp.list = () => sysCall("app.list");
sysApp.run = (name, args = {}, input = null) =>
  sysCall("app.run", `,"name":${str(name, "name")},"args":${valueText(args, "args")},"input":${valueText(input, "input")}`);

const sysClock = create(null);
sysClock.now = () => sysCall("clock.now");
sysClock.monotonic = () => sysCall("clock.monotonic");

const sysAudit = create(null);
sysAudit.list = () => sysCall("audit.list");

const sys = create(null);
sys.fs = freeze(sysFs);
sys.proc = freeze(sysProc);
sys.term = freeze(sysTerm);
sys.app = freeze(sysApp);
sys.clock = freeze(sysClock);
sys.audit = freeze(sysAudit);
freeze(sys);

define("sys", sys);
define("SysError", SysError);

// --- Values to wire text ---------------------------------------------------

const MAX_DEPTH = 128;

function floatText(n) {
  return is(n, -0) ? "-0" : StringOf(n);
}

// The fields of a value type, checked: an app can make an object with such
// a prototype (`Object.setPrototypeOf({ bytes: "x" }, Filesize.prototype)`).
function wholeText(n, what) {
  const ok = typeof n === "number" ? isSafeInteger(n) : typeof n === "bigint" && n >= I64_MIN && n <= I64_MAX;
  return ok ? StringOf(n) : unsupported(`a broken ${what}`);
}

// `v instanceof C`, without `Symbol.hasInstance`, which an app can define.
function isA(v, C) {
  const target = C.prototype;
  for (let p = getPrototypeOf(v); p !== null; p = getPrototypeOf(p)) {
    if (p === target) return true;
  }
  return false;
}

// The time of a `Date` (a `Datetime` too), or `undefined` for anything else.
// `getTime` checks the internal date slot, which no app can fake.
function dateTime(v) {
  try {
    return apply(getTime, v, []);
  } catch {
    return undefined;
  }
}

function isPlain(v) {
  const proto = getPrototypeOf(v);
  return proto === ObjectPrototype || proto === null;
}

// A lone surrogate (half of a UTF-16 pair) is no Rust string.
const LONE_SURROGATE = /[\uD800-\uDFFF]/u;

function stringText(s) {
  if (apply(exec, LONE_SURROGATE, [s]) !== null) return unsupported("a string with a lone surrogate");
  return jsonStringify(s);
}

// Thrown inside `encode` to stop it. App code never sees it.
const stop = create(null);
stop.wire = "";

function unsupported(what) {
  stop.wire = `{"unsupported":${jsonStringify(what)}}`;
  throw stop;
}

// Any JS value as `{"value": <wire>}`, or `{"unsupported": "<what>"}`, or
// `{"too_big": true}` past `MAX_TEXT` bytes. The text is built by hand, so
// an app that sets `toJSON` on a prototype cannot change it.
function encode(value) {
  let text = "";
  const put = (s) => {
    text += s;
    if (text.length > MAX_TEXT) {
      stop.wire = '{"too_big":true}';
      throw stop;
    }
  };
  const ancestors = [];
  const walk = (v) => {
    switch (typeof v) {
      case "undefined":
        return put("null");
      case "boolean":
        return put(v ? "true" : "false");
      case "string":
        return put(stringText(v));
      case "number":
        if (isSafeInteger(v) && !is(v, -0)) return put(`{"int":"${StringOf(v)}"}`);
        return put(`{"float":"${floatText(v)}"}`);
      case "bigint":
        if (v >= I64_MIN && v <= I64_MAX) return put(`{"int":"${StringOf(v)}"}`);
        return unsupported("an integer that does not fit in 64 bits");
      case "function":
        return unsupported(apply(startsWith, apply(functionText, v, []), ["class"]) ? "a class" : "a function");
      case "symbol":
        return unsupported("a symbol");
    }
    if (v === null) return put("null");
    for (let i = 0; i < ancestors.length; i++) {
      if (ancestors[i] === v) return unsupported("a value that contains itself");
    }
    if (ancestors.length >= MAX_DEPTH) return unsupported(`a value nested deeper than ${MAX_DEPTH} levels`);
    if (isA(v, Float)) {
      const n = v.value;
      return put(`{"float":"${typeof n === "number" ? floatText(n) : unsupported("a broken Float")}"}`);
    }
    if (isA(v, Filesize)) return put(`{"filesize":"${wholeText(v.bytes, "Filesize")}"}`);
    if (isA(v, Duration)) return put(`{"duration":"${wholeText(v.ns, "Duration")}"}`);
    const ms = dateTime(v);
    if (ms !== undefined) {
      if (numberIsNaN(ms)) return unsupported("an invalid Date");
      const offset = isA(v, Datetime) ? v.offsetMin : 0;
      if (!isSafeInteger(offset) || offset < -2147483648 || offset > 2147483647) {
        return unsupported("a broken Datetime");
      }
      return put(`{"datetime":{"ms":"${StringOf(ms)}","offset":${StringOf(offset)}}}`);
    }
    const depth = ancestors.length;
    reflectDefine(ancestors, depth, data(v, true, true, true));
    if (isArray(v)) {
      put("[");
      const length = v.length;
      for (let i = 0; i < length; i++) {
        if (i > 0) put(",");
        walk(v[i]);
      }
      put("]");
    } else if (isPlain(v)) {
      put('{"record":[');
      const fields = keys(v);
      for (let i = 0; i < fields.length; i++) {
        if (i > 0) put(",");
        put(`[${stringText(fields[i])},`);
        walk(v[fields[i]]);
        put("]");
      }
      put("]}");
    } else {
      const ctor = getPrototypeOf(v).constructor;
      const name = typeof ctor === "function" && typeof ctor.name === "string" ? ctor.name : "";
      return unsupported(name ? `a ${name}` : "an object with a prototype");
    }
    ancestors.length = depth;
  };
  try {
    walk(value);
  } catch (e) {
    if (e === stop) return stop.wire;
    throw e;
  }
  return `{"value":${text}}`;
}

// --- What `sandbox.rs` calls ----------------------------------------------

const NAME = /^[A-Za-z][A-Za-z0-9_-]*$/;
const ABI = /^[0-9]{1,5}\.[0-9]{1,5}$/;

// The definition as JSON text: `{"ok": {name, description, params}}`, or
// `{"error": "<what is wrong>"}`. Reading it runs the app's getters, if it
// has any, inside the sandbox's limits.
function describe() {
  try {
    return describeText();
  } catch (e) {
    if (e === stop) return errorText("a name or a description is not valid text (it has a lone surrogate)");
    throw e;
  }
}

// `{"error": "<message>"}`, built by hand.
function errorText(message) {
  return `{"error":${jsonStringify(StringOf(message))}}`;
}

function describeText() {
  const bad = errorText;
  if (calls === 0) return bad("main.ts never calls command()");
  const { name, params, run } = defined;
  const description = kind === "app" ? defined.description ?? "" : defined.description;
  if (typeof name !== "string") return bad("`name` must be a string");
  if (typeof description !== "string") return bad("`description` must be a string");
  let kindText = '"command"';
  if (kind === "app") {
    const { init, update, view } = defined;
    if (typeof init !== "function") return bad("`init` must be a function: init() { return { state, effects: [] }; }");
    if (typeof update !== "function") {
      return bad("`update` must be a function: update(state, msg) { return { state, effects: [] }; }");
    }
    if (view !== undefined && typeof view !== "function") return bad("`view` must be a function: view(state) { … }");
    if (params !== undefined) return bad("an app({ … }) has no `params`: it gets messages, through update(state, msg)");
    if (run !== undefined) return bad("an app({ … }) has no `run`: its handlers are init, update and view");
    kindText = `{"process":{"view":${view === undefined ? "false" : "true"}}}`;
  } else if (typeof run !== "function") {
    return bad("`run` must be a function: run(args, input) { … }");
  }
  const { abi, caps } = defined;
  if (abi !== undefined && (typeof abi !== "string" || apply(exec, ABI, [abi]) === null)) {
    return bad('`abi` must be the syscall ABI the app needs, like "1.1"');
  }
  if (caps !== undefined && !isArray(caps)) return bad('`caps` must be a list of capabilities, like ["fs.read"]');
  let capsText = "";
  for (let i = 0; i < (caps === undefined ? 0 : caps.length); i++) {
    if (typeof caps[i] !== "string") return bad('`caps` must be a list of capabilities, like ["fs.read"]');
    capsText += `${i > 0 ? "," : ""}${stringText(caps[i])}`;
  }
  let text = `{"ok":{"kind":${kindText},"name":${stringText(name)},"description":${stringText(description)},"abi":${stringText(abi ?? "1.0")},"caps":[${capsText}],"params":[`;
  if (params !== undefined) {
    if (params === null || typeof params !== "object" || isArray(params)) {
      return bad("`params` must be an object, like { top: { type: \"int\", default: 10 } }");
    }
    const names = keys(params);
    for (let i = 0; i < names.length; i++) {
      const key = names[i];
      if (apply(exec, NAME, [key]) === null) {
        return bad(`the param \`${key}\` needs a name of letters, digits, \`-\` and \`_\` that starts with a letter`);
      }
      const spec = params[key];
      if (spec === null || typeof spec !== "object") {
        return bad(`the param \`${key}\` must be an object, like { type: "int" }`);
      }
      const { type, description: about } = spec;
      if (typeof type !== "string") return bad(`the param \`${key}\` needs a \`type\`, like "int"`);
      if (about !== undefined && typeof about !== "string") {
        return bad(`the \`description\` of the param \`${key}\` must be a string`);
      }
      if (i > 0) text += ",";
      text += `{"name":${stringText(key)},"type":${stringText(type)},"description":${stringText(about ?? "")}`;
      if (spec.default !== undefined) {
        const wire = encode(spec.default);
        if (!apply(startsWith, wire, ['{"value":'])) return bad(`the default of the param \`${key}\` has no drsh value`);
        text += `,"default":${wire}`;
      }
      text += "}";
    }
  }
  return `${text}]}}`;
}

function call(args, input, handler) {
  if (kind === "command") {
    const { run } = defined;
    if (handler !== "run") return errorText(`a command has no \`${handler}\`: it is not an app({ … })`);
    if (typeof run !== "function") return errorText("`run` must be a function");
    return encode(apply(run, defined, [args, input]));
  }
  const f = handler === "run" ? undefined : defined[handler];
  if (typeof f !== "function") {
    return errorText(handler === "run" ? "an app({ … }) is not a command: start it with `run`" : `\`${handler}\` must be a function`);
  }
  if (handler === "init") return encode(apply(f, defined, []));
  if (handler === "view") return encode(apply(f, defined, [args]));
  return encode(apply(f, defined, [args, input]));
}

const api = create(null);
api.describe = describe;
api.call = call;
api.Filesize = Filesize;
api.Duration = Duration;
api.Datetime = Datetime;
api.Float = Float;
return freeze(api);
