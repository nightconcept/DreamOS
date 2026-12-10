// The terminal page: xterm.js on /ws/terminal, with Tokyo Night colors.
// No bundler: the vendored ES modules load as they are.

import { Terminal } from "./vendor/xterm/xterm.mjs";
import { FitAddon } from "./vendor/xterm/addon-fit.mjs";
import { Unicode11Addon } from "./vendor/xterm/addon-unicode11.mjs";
import { WebLinksAddon } from "./vendor/xterm/addon-web-links.mjs";
import { WebglAddon } from "./vendor/xterm/addon-webgl.mjs";
import { ChatChannel } from "./chat.js";
import { isChatToggle, mountChatBox } from "./chat-box.js";
import { isPaneSwitch, mountSurfaces } from "./surfaces.js";
import { BrowserLink, findServer } from "./browser/host.js";

// JetBrains Mono, then Nerd Font symbols, then the system emoji font.
const FONT_FAMILY = [
  '"JetBrains Mono"',
  '"Symbols Nerd Font Mono"',
  '"Apple Color Emoji"',
  '"Segoe UI Emoji"',
  '"Noto Color Emoji"',
  "monospace",
].join(", ");
const FONT_SIZE = 15;
// Under 600 px wide (a phone): a smaller font. style.css uses the same query
// for the smaller padding.
const NARROW_FONT_SIZE = 13;
const narrowQuery = matchMedia("(width < 600px)");
const fontSize = () => (narrowQuery.matches ? NARROW_FONT_SIZE : FONT_SIZE);
// The page title when the shell has not set one (OSC 0 or 2).
const DEFAULT_TITLE = "Dream";
// Reconnect delays after the socket closes, in ms. The last one repeats.
const RETRY_MS = [250, 500, 1000, 2000, 4000];

async function loadJson(url) {
  const response = await fetch(url);
  if (!response.ok) throw new Error(`GET ${url}: HTTP ${response.status}`);
  return response.json();
}

// If the theme file or the config cannot load, still render: the dark theme.
const FALLBACK_THEME = "tokyo-night-dark";
async function tryJson(url) {
  try {
    return await loadJson(url);
  } catch (e) {
    console.error(e);
    return null;
  }
}
const [palette, { server, config }] = await Promise.all([
  tryJson("theme/tokyo-night.json"),
  findServer(),
]);
document.body.dataset.host = server ? "server" : "browser";

// The CSS picks the page colors from data-theme. "auto" follows the OS.
const configured = config?.theme ?? (palette ? "auto" : FALLBACK_THEME);
document.documentElement.dataset.theme = configured;
const lightQuery = matchMedia("(prefers-color-scheme: light)");

const ANSI_NAMES = [
  "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
  "brightBlack", "brightRed", "brightGreen", "brightYellow", "brightBlue",
  "brightMagenta", "brightCyan", "brightWhite",
];

/** The xterm theme read from the CSS tokens, when the theme file is missing. */
function xtermThemeFromCss() {
  const css = getComputedStyle(document.documentElement);
  const token = (name) => css.getPropertyValue(name).trim();
  const theme = {
    background: token("--bg"),
    foreground: token("--fg"),
    cursor: token("--cursor"),
    cursorAccent: token("--cursor-accent"),
    selectionBackground: token("--selection"),
    selectionForeground: token("--fg"),
  };
  ANSI_NAMES.forEach((name, i) => (theme[name] = token(`--ansi-${i}`)));
  return theme;
}

/** A "#rrggbb" token as an rgba() color with this alpha. */
function withAlpha(hex, alpha) {
  const n = parseInt(hex.trim().slice(1), 16);
  return `rgba(${n >> 16}, ${(n >> 8) & 255}, ${n & 255}, ${alpha})`;
}

/** The overlay scrollbar slider: `fg-subtle`, and `fg-muted` while dragged. */
function scrollbarColors(token) {
  return {
    scrollbarSliderBackground: withAlpha(token("fg-subtle"), 0.4),
    scrollbarSliderHoverBackground: withAlpha(token("fg-subtle"), 0.67),
    scrollbarSliderActiveBackground: withAlpha(token("fg-muted"), 0.67),
  };
}

function xtermTheme() {
  if (!palette) {
    const css = getComputedStyle(document.documentElement);
    return { ...xtermThemeFromCss(), ...scrollbarColors((name) => css.getPropertyValue(`--${name}`)) };
  }
  const name =
    configured === "auto"
      ? lightQuery.matches ? "tokyo-night-light" : "tokyo-night-dark"
      : configured;
  const { xterm, tokens } = palette.themes[name];
  return { ...xterm, ...scrollbarColors((token) => tokens[token]) };
}

// xterm measures the cell size when it opens, so load the fonts first.
await Promise.all([
  document.fonts.load(`${FONT_SIZE}px "JetBrains Mono"`),
  document.fonts.load(`600 ${FONT_SIZE}px "JetBrains Mono"`),
  document.fonts.load(`italic ${FONT_SIZE}px "JetBrains Mono"`),
  document.fonts.load(`${FONT_SIZE}px "Symbols Nerd Font Mono"`, ""),
]).catch(() => {});

// Reduced motion: no blinking cursor, and it follows live changes.
const motionQuery = matchMedia("(prefers-reduced-motion: reduce)");

const term = new Terminal({
  allowProposedApi: true, // term.unicode (the unicode11 addon)
  cursorStyle: "bar",
  cursorWidth: 2,
  cursorBlink: !motionQuery.matches,
  cursorInactiveStyle: "outline",
  screenReaderMode: config?.screen_reader === true,
  fontFamily: FONT_FAMILY,
  fontSize: fontSize(),
  // 1.1 of JetBrains Mono's own line height: 22 px rows at 15 px.
  lineHeight: 1.1,
  letterSpacing: 0,
  fontWeight: 400,
  fontWeightBold: 600,
  // Bold keeps its color: `1;34` (a folder) stays blue, not bright blue.
  drawBoldTextInBrightColors: false,
  // WCAG AA for all text: xterm lifts a color that has less than 4.5:1 on
  // its background (dark muted text, 4.18:1) just enough to pass. Box drawing
  // glyphs (table borders) are exempt, so they keep their color.
  // See docs/repo/design.md#contrast.
  minimumContrastRatio: 4.5,
  scrollback: 5000,
  theme: xtermTheme(),
});
const fit = new FitAddon();
term.loadAddon(fit);
term.loadAddon(new Unicode11Addon());
term.unicode.activeVersion = "11";
term.loadAddon(new WebLinksAddon());
term.open(document.getElementById("terminal"));
useWebgl();
fit.fit();
term.focus();
new ResizeObserver(() => fit.fit()).observe(document.getElementById("screen"));
motionQuery.addEventListener("change", () => {
  term.options.cursorBlink = !motionQuery.matches;
});
narrowQuery.addEventListener("change", () => {
  term.options.fontSize = fontSize();
  fit.fit();
});

/**
 * The GPU renderer: crisp glyphs, and table borders drawn as one line. If it
 * cannot start, or the GPU context is lost later, the DOM renderer takes over.
 * `data-renderer` on <body> says which one draws.
 */
function useWebgl() {
  const webgl = new WebglAddon();
  try {
    term.loadAddon(webgl);
  } catch (e) {
    console.warn("WebGL renderer unavailable, using the DOM renderer:", e);
    webgl.dispose();
    document.body.dataset.renderer = "dom";
    return;
  }
  webgl.onContextLoss(() => {
    webgl.dispose();
    document.body.dataset.renderer = "dom";
  });
  document.body.dataset.renderer = "webgl";
}

// The shell sets the title with OSC 0 or 2. An empty title gives the default.
term.onTitleChange((title) => {
  document.title = title.trim() || DEFAULT_TITLE;
});
lightQuery.addEventListener("change", () => {
  term.options.theme = xtermTheme();
});

// The socket: keystrokes go up as text, output comes down. The terminal size
// goes in the URL, and a resize goes up as a binary JSON message. The server's
// first message is a binary JSON `{"session":"<key>"}`: the tab keeps the key
// (sessionStorage) and sends it when it reconnects, so the session goes on
// with its history and folder, also after a server restart. Reconnect on
// close.
const SESSION_KEY = "dream-session";
// The close code of a socket refused because Dream has the most sessions.
const FULL = 1013;

/** The tab's saved session key, or null. Storage can be off: then none. */
function savedSession() {
  try {
    return sessionStorage.getItem(SESSION_KEY);
  } catch {
    return null;
  }
}

function saveSession(key) {
  try {
    sessionStorage.setItem(SESSION_KEY, key);
  } catch {
    // Storage is off: a reconnect starts a new session.
  }
}
const status = document.getElementById("status");
let socket = null;
let link = null;
const surfaces = mountSurfaces({
  send: (message) => {
    if (link) {
      if (message.event) link.event(message.event);
    } else if (socket && socket.readyState === WebSocket.OPEN) {
      socket.send(new TextEncoder().encode(JSON.stringify(message)));
    }
  },
  onLeave: () => term.focus(),
});
let failures = 0;
const HELD_MAX = 65536;
let held = "";
let holding = false;

function sendHeld() {
  holding = false;
  if (held !== "" && socket && socket.readyState === WebSocket.OPEN) {
    socket.send(held);
    held = "";
  }
}
// Some output has arrived: a later socket is a reconnect.
let hadOutput = false;

/** The status badge is a live region: a text change is announced. "" hides it. */
function setStatus(text) {
  status.textContent = text;
  status.dataset.visible = text === "" ? "false" : "true";
}

function connect() {
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  let query = `cols=${term.cols}&rows=${term.rows}`;
  const saved = savedSession();
  if (saved) query += `&session=${encodeURIComponent(saved)}`;
  const ws = new WebSocket(`${scheme}://${location.host}/ws/terminal?${query}`);
  ws.binaryType = "arraybuffer";
  // A reconnect greets again: start that on its own line, not right after
  // the old prompt.
  let breakFirst = hadOutput;
  ws.onopen = () => {
    socket = ws;
    failures = 0;
    holding = true;
    setStatus("");
    surfaces.reset();
  };
  ws.onmessage = (event) => {
    if (typeof event.data === "string") {
      if (breakFirst) term.write("\r\n");
      breakFirst = false;
      hadOutput = true;
      term.write(event.data);
      return;
    }
    try {
      const { session, hold, surface } = JSON.parse(new TextDecoder().decode(event.data));
      if (surface !== undefined) {
        surfaces.handle(surface);
      } else if (typeof session === "string") {
        saveSession(session);
        sendHeld();
      } else if (hold === true) {
        holding = true;
        ws.send(new TextEncoder().encode(JSON.stringify({ held: true })));
      } else if (hold === false) {
        sendHeld();
      }
    } catch {
      // Not a control message this page knows.
    }
  };
  ws.onclose = (event) => {
    if (socket === ws) {
      socket = null;
      holding = true;
    }
    // 1013: Dream already has the most sessions it allows. It said so in
    // the terminal; a reconnect would be refused again, so wait for a reload.
    if (event.code === FULL) {
      setStatus("Dream is full. Reload the page to try again.");
      return;
    }
    setStatus("Disconnected. Reconnecting…");
    setTimeout(connect, RETRY_MS[Math.min(failures++, RETRY_MS.length - 1)]);
  };
}

function connectBrowser() {
  link = new BrowserLink({
    size: { cols: term.cols, rows: term.rows },
    key: savedSession(),
    onText: (text) => term.write(text),
    onControl: ({ session, surface, status: note, app }) => {
      if (typeof app === "boolean") document.body.dataset.app = app ? "running" : "idle";
      else if (surface !== undefined) surfaces.handle(surface);
      else if (typeof session === "string") {
        saveSession(session);
        setStatus("");
      } else if (typeof note === "string") setStatus(note);
    },
  });
}

term.onData((data) => {
  if (link) {
    link.send(data);
  } else if (!holding && socket && socket.readyState === WebSocket.OPEN) {
    socket.send(data);
  } else if (held.length + data.length <= HELD_MAX) {
    held += data;
  }
});
term.onResize(({ cols, rows }) => {
  if (link) {
    link.resize({ cols, rows });
  } else if (socket && socket.readyState === WebSocket.OPEN) {
    socket.send(new TextEncoder().encode(JSON.stringify({ resize: { cols, rows } })));
  }
});
if (server) connect();
else connectBrowser();

term.attachCustomKeyEventHandler((event) => !isChatToggle(event) && !isPaneSwitch(event));
document.addEventListener("keydown", (event) => {
  if (!isPaneSwitch(event)) return;
  event.preventDefault();
  if (surfaces.has(document.activeElement)) term.focus();
  else surfaces.focus();
});
if (server) {
  const chatChannel = new ChatChannel();
  const chatBox = mountChatBox({ channel: chatChannel, onClose: () => term.focus() });
  window.dreamChat = { channel: chatChannel, box: chatBox };
} else {
  document.getElementById("chat-open").hidden = true;
}

// For the browser tests: the xterm buffer API.
window.dreamTerminal = term;
window.dreamSurfaces = surfaces;
