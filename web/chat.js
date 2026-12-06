const RETRY_MS = [250, 500, 1000, 2000, 4000];

/**
 * The chat channel on `/ws/chat`, with no DOM. Inputs call `say(text)`: the
 * typed box now, voice input later. Outputs call `subscribe(listener)` and get
 * every event: the box now, speech output later. On each (re)connect it sends
 * `{type: "reset"}`, then Dream replays the transcript and the status.
 */
export class ChatChannel {
  #listeners = new Set();
  #socket = null;
  #failures = 0;

  constructor() {
    this.#connect();
  }

  subscribe(listener) {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  say(text) {
    if (text.trim() === "") return false;
    if (this.#socket?.readyState !== WebSocket.OPEN) {
      this.#emit({ type: "error", text: "Not connected to Dream. Reconnecting…" });
      return false;
    }
    this.#socket.send(JSON.stringify({ type: "say", text }));
    return true;
  }

  #emit(event) {
    for (const listener of this.#listeners) listener(event);
  }

  #connect() {
    const scheme = location.protocol === "https:" ? "wss" : "ws";
    const ws = new WebSocket(`${scheme}://${location.host}/ws/chat`);
    ws.onopen = () => {
      this.#socket = ws;
      this.#failures = 0;
      this.#emit({ type: "reset" });
    };
    ws.onmessage = (message) => {
      let event;
      try {
        event = JSON.parse(message.data);
      } catch {
        return;
      }
      if (event && typeof event.type === "string") this.#emit(event);
    };
    ws.onclose = () => {
      if (this.#socket === ws) this.#socket = null;
      this.#emit({ type: "offline" });
      setTimeout(() => this.#connect(), RETRY_MS[Math.min(this.#failures++, RETRY_MS.length - 1)]);
    };
  }
}
