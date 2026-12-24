const APP = "app:";

function nodeId(node) {
  return typeof node?.id === "string" ? node.id : "";
}

function flatten(tree) {
  const nodes = new Map();
  const todo = [tree];
  while (todo.length > 0) {
    const node = todo.pop();
    if (node === null || typeof node !== "object" || Array.isArray(node)) continue;
    const flat = {};
    for (const [key, value] of Object.entries(node)) {
      if (key === "children") {
        const children = Array.isArray(value) ? value : [];
        flat.children = children.map(nodeId);
        todo.push(...children);
      } else {
        flat[key] = value;
      }
    }
    nodes.set(nodeId(node), flat);
  }
  return { root: nodeId(tree), nodes };
}

const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

/**
 * The surfaces of the browser build's one page, as the native `surface.rs`
 * sends them: the running apps' trees (the board), and what the page was
 * sent, so each message carries only the nodes that changed.
 */
export class Pane {
  #board = new Map();
  #sent = new Map();
  #lines = 0;

  apply(surface) {
    const view = surface.view;
    if (surface.app != null) {
      if (view.tree !== undefined) this.#board.set(surface.app, view.tree);
      else if (view === "closed") this.#board.delete(surface.app);
      else if (view.failed) return [this.#failed(surface.app, view.failed)];
      return [];
    }
    if (view.tree === undefined) return [];
    this.#lines += 1;
    const message = this.#changes(`line:${this.#lines}`, null, surface.title, flatten(view.tree));
    return message ? [message] : [];
  }

  sync() {
    const out = [];
    for (const key of [...this.#sent.keys()]) {
      if (key.startsWith(APP) && !this.#board.has(key.slice(APP.length))) {
        this.#sent.delete(key);
        out.push({ surface: { key, closed: true } });
      }
    }
    for (const [app, tree] of [...this.#board.entries()].sort(([a], [b]) => (a < b ? -1 : 1))) {
      const message = this.#changes(`${APP}${app}`, app, app, flatten(tree));
      if (message) out.push(message);
    }
    return out;
  }

  #failed(app, { name, message }) {
    return { surface: { key: `${APP}${app}`, app, title: app, error: { name, message } } };
  }

  #changes(key, app, title, flat) {
    const old = this.#sent.get(key);
    if (old && old.root === flat.root && old.nodes.size === flat.nodes.size
      && [...flat.nodes].every(([id, node]) => same(old.nodes.get(id), node))) {
      return null;
    }
    const full = !old || old.root !== flat.root;
    const base = full ? null : old;
    const ids = [...flat.nodes.keys()].sort();
    const nodes = ids.filter((id) => !base || !same(base.nodes.get(id), flat.nodes.get(id))).map((id) => flat.nodes.get(id));
    const removed = base ? [...base.nodes.keys()].filter((id) => !flat.nodes.has(id)).sort() : [];
    this.#sent.set(key, flat);
    return { surface: { key, app, title, full, root: flat.root, nodes, removed } };
  }
}
