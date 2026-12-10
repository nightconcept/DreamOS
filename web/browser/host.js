const GRACE_MS = 500;
const SLACK_MS = 500;
const RED = (text) => `\x1b[1;31m${text}\x1b[0m`;
const NOTES = {
  interrupt: "Stopped: Ctrl-C ended the app, and Dream restarted its shell from the last saved state.",
  time: "Stopped: the app ran past its time limit inside a long built-in, and Dream restarted its shell from the last saved state.",
};
const ANOTHER_TAB =
  "Dream is open in another tab of this browser, and one tab at a time runs its computer. Close that tab, and this one starts.";
const NO_LOCKS =
  "Dream did not start: in the browser it needs https or localhost (a secure context), where the browser lets one tab at a time run its computer. Open this site over https, or from localhost.";

const SITE_PATH = new URL(".", location.href).pathname;

/**
 * The Dream server's page settings (`api/config`), or `server: false` on a
 * static site, which has no such file. A network error is not proof (a
 * server that restarts), so it keeps the server, with no settings.
 */
export async function findServer() {
  let response;
  try {
    response = await fetch("api/config", { cache: "no-store" });
  } catch {
    return { server: true, config: null };
  }
  if (response.status === 404) return { server: false, config: null };
  if (!response.ok) return { server: true, config: null };
  try {
    return { server: true, config: await response.json() };
  } catch {
    return { server: false, config: null };
  }
}

/**
 * Dream with no server: drsh, the DreamKernel and the app engine run in a
 * dedicated Worker (worker.js), and the page is its watchdog (decision
 * 0014). Past an app call's time limit and a grace, or on Ctrl-C while an
 * app runs, the page ends the Worker and starts a new one, which goes on
 * from the store with the same session key: its folder and the files are
 * kept, its variables are not. The page holds the Web Lock that lets one
 * tab run the computer for its whole life, across those restarts; with no
 * Web Locks (plain http on another host), it does not start. It speaks to
 * terminal.js as the socket does:
 * `onText` gets terminal text, `onControl` the socket's JSON messages.
 */
export class BrowserLink {
  #worker = null;
  #size;
  #key;
  #onText;
  #onControl;
  #watchdog = null;
  #inApp = false;
  #queued = [];
  #ready = false;

  constructor({ size, key, onText, onControl }) {
    this.#size = size;
    this.#key = key;
    this.#onText = onText;
    this.#onControl = onControl;
    this.#claim();
  }

  #claim() {
    if (!navigator.locks) {
      this.#onText(`\r\n${RED(NO_LOCKS)}\r\n`);
      this.#onControl({ status: "Dream needs https or localhost to run in the browser." });
      return;
    }
    const name = `dream-computer:${SITE_PATH}`;
    const hold = () => {
      this.#start();
      return new Promise(() => {});
    };
    navigator.locks.request(name, { ifAvailable: true }, (lock) => {
      if (lock) return hold();
      this.#onControl({ status: ANOTHER_TAB });
      navigator.locks.request(name, hold);
      return null;
    });
  }

  #start() {
    this.#ready = false;
    this.#inApp = false;
    const worker = new Worker(new URL("./worker.js", import.meta.url), { type: "module" });
    worker.onmessage = (event) => this.#receive(event.data);
    worker.onerror = (event) => this.#restart(`Dream stopped (${event.message ?? "an error in its Worker"}), and restarted its shell from the last saved state.`);
    worker.postMessage({ start: { size: this.#size, key: this.#key, scope: SITE_PATH } });
    this.#worker = worker;
  }

  #restart(note) {
    clearTimeout(this.#watchdog);
    this.#queued = [];
    this.#onControl({ app: false });
    this.#worker?.terminate();
    this.#onText(`\r\n${RED(note)}\r\n`);
    this.#start();
  }

  #receive(message) {
    if (typeof message.text === "string") {
      this.#onText(message.text);
    } else if (typeof message.session === "string") {
      this.#key = message.session;
      this.#ready = true;
      this.#onControl({ session: message.session });
      for (const queued of this.#queued.splice(0)) this.#worker.postMessage(queued);
    } else if (message.surface !== undefined) {
      this.#onControl({ surface: message.surface });
    } else if ("app" in message) {
      clearTimeout(this.#watchdog);
      this.#inApp = message.app !== null;
      this.#onControl({ app: this.#inApp });
      if (this.#inApp) {
        this.#watchdog = setTimeout(() => this.#restart(NOTES.time), message.app.limit_ms + GRACE_MS + SLACK_MS);
      }
    } else if (typeof message.failed === "string") {
      this.#onText(`${RED(`Dream did not start in this browser: ${message.failed}`)}\r\n`);
      this.#onControl({ status: "Dream did not start. Reload the page to try again." });
    } else if (typeof message.restart === "string") {
      this.#restart(`Dream stopped (${message.restart}), and restarted its shell from the last saved state.`);
    } else if (typeof message.ended === "string") {
      this.#onText(`\r\n${RED(message.ended)}\r\n`);
      this.#key = null;
      this.#worker.terminate();
      this.#start();
    }
  }

  #post(message) {
    if (this.#ready) this.#worker.postMessage(message);
    else this.#queued.push(message);
  }

  send(keys) {
    if (this.#inApp && keys.includes("\x03")) {
      this.#onText("^C");
      this.#restart(NOTES.interrupt);
      return;
    }
    this.#post({ keys });
  }

  resize(size) {
    this.#size = size;
    this.#post({ resize: size });
  }

  event(event) {
    this.#post({ event });
  }
}
