// The terminal page: xterm.js on /ws/terminal, with Tokyo Night colors.
// No bundler: the vendored ES modules load as they are.

import { Terminal } from "/vendor/xterm/xterm.mjs";
import { FitAddon } from "/vendor/xterm/addon-fit.mjs";
import { Unicode11Addon } from "/vendor/xterm/addon-unicode11.mjs";
import { WebLinksAddon } from "/vendor/xterm/addon-web-links.mjs";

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
const [palette, config] = await Promise.all([
  tryJson("/theme/tokyo-night.json"),
  tryJson("/api/config"),
]);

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

function xtermTheme() {
  if (!palette) return xtermThemeFromCss();
  const name =
    configured === "auto"
      ? lightQuery.matches ? "tokyo-night-light" : "tokyo-night-dark"
      : configured;
  return palette.themes[name].xterm;
}

// xterm measures the cell size when it opens, so load the fonts first.
await Promise.all([
  document.fonts.load(`${FONT_SIZE}px "JetBrains Mono"`),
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
  screenReaderMode: config?.screen_reader === true,
  fontFamily: FONT_FAMILY,
  fontSize: FONT_SIZE,
  // WCAG AA for all text: xterm lifts a color that has less than 4.5:1 on
  // its background (dark muted text, 4.18:1) just enough to pass.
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
fit.fit();
term.focus();
new ResizeObserver(() => fit.fit()).observe(document.getElementById("screen"));
motionQuery.addEventListener("change", () => {
  term.options.cursorBlink = !motionQuery.matches;
});
lightQuery.addEventListener("change", () => {
  term.options.theme = xtermTheme();
});

// The socket: keystrokes go up as text, output comes down. The terminal size
// goes in the URL, and a resize goes up as a binary JSON message. Reconnect on
// close.
const status = document.getElementById("status");
let socket = null;
let failures = 0;

/** The status badge is a live region: a text change is announced. "" hides it. */
function setStatus(text) {
  status.textContent = text;
  status.dataset.visible = text === "" ? "false" : "true";
}

function connect() {
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  const size = `cols=${term.cols}&rows=${term.rows}`;
  const ws = new WebSocket(`${scheme}://${location.host}/ws/terminal?${size}`);
  ws.binaryType = "arraybuffer";
  ws.onopen = () => {
    socket = ws;
    failures = 0;
    setStatus("");
  };
  ws.onmessage = (event) => {
    term.write(typeof event.data === "string" ? event.data : new Uint8Array(event.data));
  };
  ws.onclose = () => {
    if (socket === ws) socket = null;
    setStatus("Disconnected. Reconnecting…");
    setTimeout(connect, RETRY_MS[Math.min(failures++, RETRY_MS.length - 1)]);
  };
}

term.onData((data) => {
  if (socket && socket.readyState === WebSocket.OPEN) socket.send(data);
});
term.onResize(({ cols, rows }) => {
  if (socket && socket.readyState === WebSocket.OPEN) {
    socket.send(new TextEncoder().encode(JSON.stringify({ resize: { cols, rows } })));
  }
});
connect();

// For the browser tests: the xterm buffer API.
window.dreamTerminal = term;
