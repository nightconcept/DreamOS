const DB_VERSION = 1;
const TABLES = ["files", "inputs", "commits", "lines", "sessions", "meta"];
const KEYS = { files: "path", inputs: "id", commits: "seq", lines: "id", sessions: "key" };
const encoder = new TextEncoder();

function request(req) {
  return new Promise((done, fail) => {
    req.onsuccess = () => done(req.result);
    req.onerror = () => fail(req.error);
  });
}

function finished(tx) {
  return new Promise((done, fail) => {
    tx.oncomplete = () => done();
    tx.onabort = () => fail(tx.error ?? new Error("the transaction was aborted"));
    tx.onerror = () => fail(tx.error);
  });
}

function open(scope) {
  const req = indexedDB.open(`dream:${scope}`, DB_VERSION);
  req.onupgradeneeded = () => {
    const db = req.result;
    for (const table of TABLES) {
      if (!db.objectStoreNames.contains(table)) {
        db.createObjectStore(table, KEYS[table] ? { keyPath: KEYS[table] } : undefined);
      }
    }
  };
  return request(req);
}

const ok = (value) => ({ Ok: value ?? null });
const bytes = (text) => encoder.encode(text).length;

/**
 * The storage host calls of the browser build (decision 0005's `Store`), on
 * IndexedDB: the files, the journal of inputs and commits, the shared
 * history, the saved sessions and the last login. A host call runs on the
 * copy in memory, at once, as the kernel's synchronous calls need; each
 * change also queues a write, and `flush` makes the queued writes durable
 * in one IndexedDB transaction. The supervisor flushes after an input is
 * accepted and after each commit, before it shows any output of the line.
 */
export class BrowserStore {
  #db;
  #files = new Map();
  #inputs = new Map();
  #commits = new Map();
  #lines = [];
  #sessions = new Map();
  #meta = new Map();
  #queue = [];

  static async open(scope) {
    const store = new BrowserStore();
    store.#db = await open(scope);
    const tx = store.#db.transaction(TABLES, "readonly");
    const all = (table) => request(tx.objectStore(table).getAll());
    const [files, inputs, commits, lines, sessions] = await Promise.all(
      ["files", "inputs", "commits", "lines", "sessions"].map(all),
    );
    const metaKeys = await request(tx.objectStore("meta").getAllKeys());
    const metaValues = await request(tx.objectStore("meta").getAll());
    for (const entry of files) store.#files.set(entry.path, entry);
    for (const input of inputs) store.#inputs.set(input.id, input);
    for (const commit of commits) store.#commits.set(commit.seq, commit);
    store.#lines = lines.sort((a, b) => a.id - b.id);
    for (const session of sessions) store.#sessions.set(session.key, session);
    metaKeys.forEach((key, i) => store.#meta.set(key, metaValues[i]));
    return store;
  }

  #put(table, value) {
    this.#queue.push({ table, put: value });
  }

  #delete(table, key) {
    this.#queue.push({ table, delete: key });
  }

  #setMeta(key, value) {
    this.#meta.set(key, value);
    this.#queue.push({ table: "meta", put: value, key });
  }

  #maxId(map) {
    let max = 0;
    for (const id of map.keys()) max = Math.max(max, id);
    return max;
  }

  async flush() {
    if (this.#queue.length === 0) return;
    const writes = this.#queue;
    this.#queue = [];
    const tx = this.#db.transaction(TABLES, "readwrite", { durability: "strict" });
    for (const write of writes) {
      const table = tx.objectStore(write.table);
      if ("put" in write) {
        if (write.key === undefined) table.put(write.put);
        else table.put(write.put, write.key);
      } else {
        table.delete(write.delete);
      }
    }
    await finished(tx);
  }

  serve(call) {
    switch (call.op) {
      case "load":
        return this.#load();
      case "session": {
        const saved = this.#sessions.get(call.key);
        return ok(saved ? { cwd: saved.cwd } : null);
      }
      case "history":
        return ok(this.#history(call.max_lines, call.max_bytes));
      case "prune":
        this.#prune(call.keep);
        return ok();
      case "prune_failed":
        console.warn(`dream: cannot prune the store: ${call.error}`);
        return null;
      case "accept":
        return ok(this.#accept(call));
      case "begin":
        return ok();
      case "changed_since":
        return ok(this.#changedSince(call.seq, call.max));
      case "commit":
        this.#commit(call.transition);
        return ok();
      case "rollback":
        return null;
      default:
        throw new Error(`the browser store has no host call ${call.op}`);
    }
  }

  #load() {
    for (const input of this.#inputs.values()) {
      if (input.status === "accepted") {
        input.status = "interrupted";
        this.#put("inputs", input);
      }
    }
    return ok({
      entries: [...this.#files.values()],
      seq: this.#maxId(this.#commits),
      last_login: this.#meta.get("last_login") ?? null,
    });
  }

  #history(maxLines, maxBytes) {
    const lines = [];
    let total = 0;
    for (let i = this.#lines.length - 1; i >= 0 && lines.length < maxLines; i--) {
      total += bytes(this.#lines[i].line);
      if (total > maxBytes) break;
      lines.push(this.#lines[i].line);
    }
    return lines.reverse();
  }

  #accept(input) {
    const id = Math.max(this.#maxId(this.#inputs), this.#meta.get("last_input") ?? 0) + 1;
    const row = { id, session: input.session, kind: input.kind, data: input.data, at_ms: input.at.unix_ms, status: "accepted" };
    this.#inputs.set(id, row);
    this.#put("inputs", row);
    this.#setMeta("last_input", id);
    return id;
  }

  #changedSince(seq, max) {
    const changed = [];
    const seqs = [...this.#commits.keys()].filter((s) => s > seq).sort((a, b) => a - b);
    for (const s of seqs) {
      for (const change of this.#commits.get(s).changed) {
        changed.push(change);
        if (changed.length > max) return { changed: changed.slice(0, max), more: true };
      }
    }
    return { changed, more: false };
  }

  #removeFiles(path) {
    const below = path === "/" ? "/" : `${path}/`;
    for (const key of [...this.#files.keys()]) {
      if (path === "/" || key === path || key.startsWith(below)) {
        this.#files.delete(key);
        this.#delete("files", key);
      }
    }
  }

  #commit(t) {
    const at = t.at ? t.at.unix_ms : Date.now();
    if (t.input != null && this.#inputs.has(t.input)) {
      const input = this.#inputs.get(t.input);
      input.status = "done";
      this.#put("inputs", input);
    }
    for (const commit of t.commits) {
      const seen = new Set();
      const changed = commit.changed.filter((c) => !seen.has(c.path) && seen.add(c.path));
      const row = { seq: commit.seq, input: t.input ?? null, at_ms: at, changed };
      this.#commits.set(commit.seq, row);
      this.#put("commits", row);
    }
    for (const change of t.files) {
      if ("Remove" in change) {
        this.#removeFiles(change.Remove);
      } else if ("Put" in change) {
        this.#files.set(change.Put.path, change.Put);
        this.#put("files", change.Put);
      } else if ("Touch" in change) {
        const entry = this.#files.get(change.Touch.path);
        if (entry) {
          entry.modified = change.Touch.modified;
          this.#put("files", entry);
        }
      }
    }
    if (t.session) {
      const old = this.#sessions.get(t.session.key);
      const row = { key: t.session.key, cwd: t.session.cwd, created_ms: old?.created_ms ?? at, used_ms: at };
      this.#sessions.set(row.key, row);
      this.#put("sessions", row);
      let id = Math.max(this.#lines.at(-1)?.id ?? 0, this.#meta.get("last_line") ?? 0);
      for (const line of t.session.lines) {
        const row = { id: ++id, session: t.session.key, line };
        this.#lines.push(row);
        this.#put("lines", row);
      }
      this.#setMeta("last_line", id);
    }
    if (t.login) this.#setMeta("last_login", t.login);
  }

  #prune(keep) {
    const cutSeq = this.#maxId(this.#commits) - keep.commits;
    const kept = new Set();
    for (const [seq, commit] of this.#commits) {
      if (seq <= cutSeq) {
        this.#commits.delete(seq);
        this.#delete("commits", seq);
      } else if (commit.input != null) {
        kept.add(commit.input);
      }
    }
    const cutInput = this.#maxId(this.#inputs) - keep.inputs;
    for (const [id, input] of this.#inputs) {
      if (id <= cutInput && input.status === "done" && !kept.has(id)) {
        this.#inputs.delete(id);
        this.#delete("inputs", id);
      }
    }
    let total = 0;
    let first = this.#lines.length;
    while (first > 0 && this.#lines.length - first < keep.lines) {
      total += bytes(this.#lines[first - 1].line);
      if (total > keep.line_bytes) break;
      first--;
    }
    for (const row of this.#lines.slice(0, first)) this.#delete("lines", row.id);
    this.#lines = this.#lines.slice(first);
    const sessions = [...this.#sessions.values()].sort(
      (a, b) => b.used_ms - a.used_ms || b.created_ms - a.created_ms,
    );
    for (const session of sessions.slice(keep.sessions)) {
      this.#sessions.delete(session.key);
      this.#delete("sessions", session.key);
    }
  }
}
