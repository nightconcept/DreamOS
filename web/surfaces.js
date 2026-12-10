const NODE_TYPES = new Set(["text", "button", "input", "list", "table", "row", "column", "panel"]);
const TONES = new Set(["body", "strong", "muted", "success", "warning", "error", "info"]);
const CONTAINERS = new Set(["list", "row", "column", "panel"]);

function element(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function textOf(value) {
  return typeof value === "string" ? value : "";
}

function cellText(cell) {
  if (cell === null || cell === undefined) return "";
  if (typeof cell === "object") return textOf(cell.text);
  return String(cell);
}

function cellKey(cell) {
  if (cell !== null && typeof cell === "object") return cell.sort ?? textOf(cell.text);
  return cell;
}

function compareCells(a, b) {
  const x = cellKey(a);
  const y = cellKey(b);
  const missing = (v) => v === null || v === undefined || v === "";
  if (missing(x) || missing(y)) return missing(x) - missing(y);
  if (typeof x === "number" && typeof y === "number") return x - y;
  if (typeof x === "boolean" && typeof y === "boolean") return Number(x) - Number(y);
  return String(x).localeCompare(String(y), undefined, { numeric: true, sensitivity: "base" });
}

function isNumeric(cell) {
  const key = cellKey(cell);
  return typeof key === "number";
}

/**
 * The surface pane beside the terminal (F6-02, docs/repo/surfaces.md): one
 * tab for each running app's surface and for each surface a line opened.
 * It draws `surface/1` nodes with DOM elements and text nodes only, never
 * markup from the tree, and applies the server's patches node by node, so
 * focus and typed text stay where they are. `send` takes a UI event to send;
 * `onLeave` gives the focus back to the terminal.
 */
export function mountSurfaces({ send, onLeave }) {
  const aside = document.getElementById("surfaces");
  const tablist = document.getElementById("surface-tabs");
  const panels = document.getElementById("surface-panels");
  const surfaces = new Map();
  let active = null;
  let serial = 0;

  function showPane() {
    const open = surfaces.size > 0;
    aside.hidden = !open;
    document.body.dataset.surfaces = open ? "open" : "closed";
  }

  function select(key, focus) {
    const surface = surfaces.get(key);
    if (!surface) return;
    active = key;
    for (const s of surfaces.values()) {
      const on = s === surface;
      s.tab.setAttribute("aria-selected", on ? "true" : "false");
      s.tab.tabIndex = on ? 0 : -1;
      s.panel.hidden = !on;
    }
    if (focus) surface.tab.focus();
  }

  function create(key, app, title) {
    serial += 1;
    const tabId = `surface-tab-${serial}`;
    const panelId = `surface-panel-${serial}`;
    const tab = element("button", "surface-tab");
    tab.type = "button";
    tab.id = tabId;
    tab.setAttribute("role", "tab");
    tab.setAttribute("aria-controls", panelId);
    const label = element("span", "surface-tab-label", title);
    tab.append(label);
    const panel = element("section", "surface-panel");
    panel.id = panelId;
    panel.setAttribute("role", "tabpanel");
    panel.setAttribute("aria-labelledby", tabId);
    panel.tabIndex = 0;
    panel.hidden = true;
    const alert = element("div", "surface-alert");
    alert.setAttribute("role", "alert");
    alert.hidden = true;
    const body = element("div", "surface-body");
    if (!app) {
      const head = element("div", "surface-head");
      const close = element("button", "surface-close", "Close");
      close.type = "button";
      close.setAttribute("aria-label", `Close ${title}`);
      close.addEventListener("click", () => remove(key, true));
      head.append(close);
      panel.append(head);
    }
    panel.append(alert, body);
    tab.addEventListener("click", () => select(key, false));
    tablist.append(tab);
    panels.append(panel);
    const surface = { key, app, title, tab, label, panel, alert, body, nodes: new Map(), root: null };
    surfaces.set(key, surface);
    showPane();
    select(key, false);
    return surface;
  }

  function remove(key, focus) {
    const surface = surfaces.get(key);
    if (!surface) return;
    const keys = [...surfaces.keys()];
    const at = keys.indexOf(key);
    surface.tab.remove();
    surface.panel.remove();
    surfaces.delete(key);
    if (active === key) {
      active = null;
      const next = keys[at + 1] ?? keys[at - 1];
      if (next !== undefined && surfaces.has(next)) select(next, focus);
    }
    showPane();
    if (focus && surfaces.size === 0) onLeave();
  }

  function emit(surface, id, type, value) {
    if (!surface.app) return;
    const event = { app: surface.app, id, type };
    if (value !== undefined) event.value = value;
    send({ event });
  }

  function build(surface, node) {
    let el;
    let children = null;
    switch (node.type) {
      case "text":
        el = element("p", "s-text");
        break;
      case "button":
        el = element("button", "s-button");
        el.type = "button";
        el.addEventListener("click", () => emit(surface, node.id, "click"));
        break;
      case "input": {
        el = element("label", "s-input");
        const caption = element("span", "s-input-label");
        const field = element("input", "s-input-field");
        field.type = "text";
        field.spellcheck = false;
        field.autocomplete = "off";
        const report = () => {
          if (field.value === field.dataset.reported) return;
          field.dataset.reported = field.value;
          emit(surface, node.id, "change", field.value);
        };
        field.addEventListener("change", report);
        field.addEventListener("keydown", (event) => {
          if (event.key === "Enter" && !event.isComposing) {
            event.preventDefault();
            report();
            emit(surface, node.id, "submit", field.value);
          }
        });
        el.append(caption, field);
        break;
      }
      case "list":
        el = element("ul", "s-list");
        children = el;
        break;
      case "table":
        el = element("div", "s-table-wrap");
        el.sort = null;
        break;
      case "row":
        el = element("div", "s-row");
        children = el;
        break;
      case "column":
        el = element("div", "s-column");
        children = el;
        break;
      case "panel": {
        el = element("section", "s-panel");
        const title = element("h3", "s-panel-title");
        const body = element("div", "s-panel-body");
        el.append(title, body);
        children = body;
        break;
      }
    }
    el.dataset.node = node.type;
    el.dataset.id = node.id;
    return { node: null, el, children, li: null };
  }

  function update(surface, entry, node) {
    const old = entry.node ?? {};
    const el = entry.el;
    switch (node.type) {
      case "text":
        if (old.text !== node.text) el.textContent = textOf(node.text);
        el.dataset.tone = TONES.has(node.tone) ? node.tone : "body";
        break;
      case "button":
        if (old.label !== node.label) el.textContent = textOf(node.label);
        el.disabled = node.disabled === true;
        el.dataset.primary = node.primary === true ? "true" : "false";
        break;
      case "input": {
        const [caption, field] = el.children;
        if (old.label !== node.label) caption.textContent = textOf(node.label);
        field.placeholder = textOf(node.placeholder);
        field.disabled = node.disabled === true;
        if (old.value !== node.value) {
          field.value = textOf(node.value);
          field.dataset.reported = field.value;
        }
        break;
      }
      case "panel": {
        const title = el.firstElementChild;
        title.textContent = textOf(node.title);
        title.hidden = textOf(node.title) === "";
        break;
      }
      case "table":
        entry.node = node;
        drawTable(entry);
        return;
    }
    entry.node = node;
  }

  function drawTable(entry) {
    const node = entry.node;
    const columns = Array.isArray(node.columns) ? node.columns : [];
    const rows = Array.isArray(node.rows) ? node.rows.filter(Array.isArray) : [];
    const sortable = node.sortable === true;
    const sort = entry.el.sort;
    const order = rows.map((_, i) => i);
    if (sortable && sort && sort.column < columns.length) {
      order.sort((a, b) => {
        const c = compareCells(rows[a][sort.column], rows[b][sort.column]);
        return (sort.descending ? -c : c) || a - b;
      });
    }
    const table = element("table", "s-table");
    const head = element("thead");
    const headRow = element("tr");
    columns.forEach((name, i) => {
      const th = element("th");
      th.scope = "col";
      if (sortable) {
        const button = element("button", "s-sort", textOf(name));
        button.type = "button";
        const mark = element("span", "s-sort-mark");
        mark.setAttribute("aria-hidden", "true");
        if (sort && sort.column === i) {
          th.setAttribute("aria-sort", sort.descending ? "descending" : "ascending");
          mark.textContent = sort.descending ? " ▼" : " ▲";
        }
        button.append(mark);
        button.addEventListener("click", () => {
          const descending = sort && sort.column === i ? !sort.descending : false;
          entry.el.sort = { column: i, descending };
          drawTable(entry);
          entry.el.querySelectorAll("th button")[i]?.focus();
        });
        th.append(button);
      } else {
        th.textContent = textOf(name);
      }
      if (rows.length > 0 && rows.every((row) => row[i] === null || isNumeric(row[i]))) th.className = "s-num";
      headRow.append(th);
    });
    head.append(headRow);
    const body = element("tbody");
    for (const r of order) {
      const tr = element("tr");
      columns.forEach((_, i) => {
        const cell = rows[r][i];
        const td = element("td", isNumeric(cell) ? "s-num" : "", cellText(cell));
        if (cell === null || cell === undefined) td.classList.add("s-empty");
        tr.append(td);
      });
      body.append(tr);
    }
    table.append(head, body);
    entry.el.replaceChildren(table);
  }

  function placed(entry, inList) {
    if (!inList) return entry.el;
    if (!entry.li) entry.li = element("li", "s-item");
    if (entry.el.parentElement !== entry.li) entry.li.replaceChildren(entry.el);
    return entry.li;
  }

  function arrange(surface, entry) {
    if (!entry.children) return;
    const inList = entry.node.type === "list";
    const ids = Array.isArray(entry.node.children) ? entry.node.children : [];
    const want = ids.map((id) => surface.nodes.get(id)).filter(Boolean).map((child) => placed(child, inList));
    const have = [...entry.children.children];
    if (have.length === want.length && have.every((el, i) => el === want[i])) return;
    entry.children.replaceChildren(...want);
  }

  function valid(node) {
    return node !== null && typeof node === "object" && NODE_TYPES.has(node.type) && typeof node.id === "string";
  }

  function patch(message) {
    let surface = surfaces.get(message.key);
    const title = textOf(message.title) || "surface";
    if (!surface) surface = create(message.key, typeof message.app === "string" ? message.app : null, title);
    if (message.full) {
      surface.nodes.clear();
      surface.body.replaceChildren();
    }
    surface.alert.hidden = true;
    surface.alert.replaceChildren();
    for (const id of Array.isArray(message.removed) ? message.removed : []) {
      const gone = surface.nodes.get(id);
      if (!gone) continue;
      (gone.li ?? gone.el).remove();
      surface.nodes.delete(id);
    }
    const touched = [];
    for (const node of Array.isArray(message.nodes) ? message.nodes : []) {
      if (!valid(node)) continue;
      let entry = surface.nodes.get(node.id);
      if (entry && entry.node.type !== node.type) {
        const fresh = build(surface, node);
        entry.el.replaceWith(fresh.el);
        fresh.li = entry.li;
        entry = fresh;
        surface.nodes.set(node.id, entry);
      } else if (!entry) {
        entry = build(surface, node);
        surface.nodes.set(node.id, entry);
      }
      update(surface, entry, node);
      touched.push(entry);
    }
    for (const entry of touched) arrange(surface, entry);
    const root = surface.nodes.get(message.root);
    if (root && surface.body.firstElementChild !== root.el) surface.body.replaceChildren(root.el);
  }

  function failed(message) {
    let surface = surfaces.get(message.key);
    if (!surface) surface = create(message.key, typeof message.app === "string" ? message.app : null, textOf(message.title) || "surface");
    const error = message.error ?? {};
    const name = element("span", "surface-alert-name", textOf(error.name));
    const text = element("span", "surface-alert-message", textOf(error.message));
    surface.alert.replaceChildren(name, text);
    surface.alert.hidden = false;
  }

  function handle(message) {
    if (message === null || typeof message !== "object" || typeof message.key !== "string") return;
    if (message.closed === true) remove(message.key, aside.contains(document.activeElement));
    else if (message.error) failed(message);
    else patch(message);
  }

  function reset() {
    for (const key of [...surfaces.keys()]) remove(key, false);
  }

  function focus() {
    const surface = surfaces.get(active);
    if (!surface) return false;
    surface.tab.focus();
    return true;
  }

  function has(target) {
    return aside.contains(target);
  }

  tablist.addEventListener("keydown", (event) => {
    const keys = [...surfaces.keys()];
    const at = keys.indexOf(active);
    let next = null;
    if (event.key === "ArrowRight") next = keys[(at + 1) % keys.length];
    else if (event.key === "ArrowLeft") next = keys[(at - 1 + keys.length) % keys.length];
    else if (event.key === "Home") next = keys[0];
    else if (event.key === "End") next = keys[keys.length - 1];
    if (next === null || next === undefined) return;
    event.preventDefault();
    select(next, true);
  });

  showPane();
  return { handle, reset, focus, has, get size() { return surfaces.size; } };
}

/** Whether a key event moves the focus between the terminal and the surface pane: F6, as between the panes of a window. */
export function isPaneSwitch(event) {
  return event.type === "keydown" && event.key === "F6" && !event.ctrlKey && !event.altKey && !event.metaKey;
}
