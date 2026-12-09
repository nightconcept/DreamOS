const TOOL_PREFIX = "dream_";
const NEAR_BOTTOM_PX = 48;
const MAX_INPUT_ROWS = 8;
const OPEN_LABEL = "Open the chat box (Ctrl+`)";
const OPEN_TITLE = "Chat with Claude Code (Ctrl+`)";

/**
 * Whether a key event is the chat box's toggle, Ctrl+` (the key under Esc,
 * whatever the layout). VS Code toggles its panel with it, and no shell,
 * readline or Dream key uses it.
 */
export function isChatToggle(event) {
  return event.type === "keydown" && event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey && event.code === "Backquote";
}

function element(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function toolSummary(name, input) {
  if (input === null || typeof input !== "object") return input === undefined ? "" : String(input);
  if (name === "dream_run" && typeof input.line === "string") return input.line;
  if (typeof input.path === "string" && name.startsWith(TOOL_PREFIX)) return input.path;
  if (name.startsWith(TOOL_PREFIX) && Object.keys(input).length === 0) return "";
  return JSON.stringify(input);
}

/**
 * The chat box: the `#chat` panel in index.html, drawn from a ChatChannel's
 * events, with a typed input that calls `channel.say`. Collapsed by default;
 * the corner button `#chat-open` or Ctrl+` opens it, Ctrl+` closes it, and Escape in it closes it. `onClose` gives the
 * focus back (to the terminal).
 */
export function mountChatBox({ channel, onClose }) {
  const panel = document.getElementById("chat");
  const log = document.getElementById("chat-log");
  const status = document.getElementById("chat-status");
  const form = document.getElementById("chat-form");
  const input = document.getElementById("chat-text");
  const opener = document.getElementById("chat-open");
  const closer = document.getElementById("chat-close");
  const repoBar = document.getElementById("chat-repo");
  const repoPath = document.getElementById("chat-repo-path");
  const tools = new Map();
  const state = { online: false, attached: false, model: null, busy: false, repo: null };

  function isOpen() {
    return !panel.hidden;
  }

  function setOpen(open) {
    if (open === isOpen()) return;
    panel.hidden = !open;
    opener.hidden = open;
    document.body.dataset.chat = open ? "open" : "closed";
    if (open) {
      input.focus();
      log.scrollTop = log.scrollHeight;
    } else {
      onClose();
    }
  }

  function toggle() {
    setOpen(!isOpen());
  }

  function showStatus() {
    let text;
    if (!state.online) text = "reconnecting…";
    else if (!state.attached) text = "no session · run dream chat on the host";
    else if (state.busy) text = "working…";
    else text = state.model ? `ready · ${state.model}` : "ready";
    status.textContent = text;
    status.dataset.state = !state.online || !state.attached ? "off" : state.busy ? "busy" : "on";
    showRepo();
  }

  function showRepo() {
    const repo = state.attached ? state.repo : null;
    repoBar.hidden = repo === null;
    repoPath.textContent = repo ?? "";
    if (repo === null) {
      repoBar.removeAttribute("title");
      delete opener.dataset.repo;
      opener.setAttribute("aria-label", OPEN_LABEL);
      opener.title = OPEN_TITLE;
    } else {
      repoBar.title = `Repo mode: this Claude Code session can edit ${repo} and run its just recipes there, on the host.`;
      opener.dataset.repo = repo;
      opener.setAttribute("aria-label", `${OPEN_LABEL}, in repo mode on ${repo}`);
      opener.title = `Chat with Claude Code, in repo mode on ${repo} (Ctrl+\`)`;
    }
  }

  function add(node) {
    const atBottom = log.scrollHeight - log.scrollTop - log.clientHeight < NEAR_BOTTOM_PX;
    log.append(node);
    if (atBottom) log.scrollTop = log.scrollHeight;
    return node;
  }

  function line(kind, text) {
    return add(element("div", `chat-msg chat-${kind}`, text));
  }

  function show(event) {
    switch (event.type) {
      case "reset":
        log.replaceChildren();
        tools.clear();
        state.online = true;
        break;
      case "offline":
        state.online = false;
        break;
      case "status":
        state.attached = event.attached === true;
        state.model = typeof event.model === "string" ? event.model : null;
        state.busy = event.busy === true;
        state.repo = typeof event.repo === "string" ? event.repo : null;
        break;
      case "user": {
        const node = element("div", "chat-msg chat-user");
        node.append(element("span", "chat-mark", "❯"), element("span", "chat-said", event.text ?? ""));
        add(node);
        break;
      }
      case "text":
        line("text", event.text ?? "");
        break;
      case "tool": {
        const name = event.name ?? "";
        const node = element("div", "chat-msg chat-tool");
        const head = element("div", "chat-call");
        head.append(element("span", "chat-tool-name", name));
        const summary = toolSummary(name, event.input);
        if (summary !== "") head.append(element("span", "chat-tool-input", summary));
        node.append(head);
        tools.set(event.id, node);
        add(node);
        break;
      }
      case "result": {
        const text = event.text ?? "";
        const kind = event.error ? "chat-result chat-failed" : text === "" ? "chat-result chat-empty" : "chat-result";
        const out = element("pre", kind, text === "" ? "(no output)" : text);
        const call = tools.get(event.id);
        if (call) {
          const atBottom = log.scrollHeight - log.scrollTop - log.clientHeight < NEAR_BOTTOM_PX;
          call.append(out);
          if (atBottom) log.scrollTop = log.scrollHeight;
        } else {
          add(out);
        }
        break;
      }
      case "done":
        if (event.error) line("error", event.text ? `The turn failed: ${event.text}` : "The turn failed.");
        break;
      case "error":
        line("error", event.text ?? "");
        break;
      case "note":
        line("note", event.text ?? "");
        break;
      case "joined":
        line("note", typeof event.repo === "string" ? `Claude Code joined, in repo mode on ${event.repo}.` : "Claude Code joined.");
        break;
      case "left":
        line("note", "Claude Code left.");
        break;
      case "session": {
        const toolList = Array.isArray(event.tools) && event.tools.length > 0 ? event.tools.join(", ") : "none";
        line("note", `${event.model || "Claude Code"} · tools: ${toolList}`);
        break;
      }
      default:
        return;
    }
    showStatus();
  }

  function grow() {
    input.style.height = "auto";
    const rowPx = parseFloat(getComputedStyle(input).lineHeight) || 20;
    input.style.height = `${Math.min(input.scrollHeight, rowPx * MAX_INPUT_ROWS)}px`;
  }

  function send() {
    if (channel.say(input.value)) {
      input.value = "";
      grow();
    }
  }

  opener.addEventListener("click", () => setOpen(true));
  closer.addEventListener("click", () => setOpen(false));
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    send();
  });
  input.addEventListener("input", grow);
  input.addEventListener("keydown", (event) => {
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      send();
    } else if (event.key === "Escape") {
      event.preventDefault();
      setOpen(false);
    }
  });
  window.addEventListener(
    "keydown",
    (event) => {
      if (!isChatToggle(event)) return;
      event.preventDefault();
      event.stopPropagation();
      toggle();
    },
    { capture: true },
  );
  channel.subscribe(show);
  document.body.dataset.chat = "closed";
  showStatus();
  return { open: () => setOpen(true), close: () => setOpen(false), toggle, isOpen };
}
