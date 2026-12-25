// A small client for the Omni LCD API. Works in browsers and in Node.js 22 or newer.

export class OmniLcd {
  constructor(token, address = "http://127.0.0.1:47632") {
    this.token = token;
    this.base = `${address}/api/v1`;
  }

  async request(method, path, { body, lease } = {}) {
    const headers = { authorization: `Bearer ${this.token}` };
    if (lease) headers["x-omni-lcd-lease"] = lease;
    const response = await fetch(this.base + path, { method, headers, body });
    const text = await response.text();
    const data = text ? JSON.parse(text) : null;
    if (!response.ok) throw new Error(data?.message ?? `Omni LCD answered ${response.status}`);
    return data;
  }

  devices() {
    return this.request("GET", "/devices");
  }

  /** Takes a display for a while; the profile of the user returns afterwards. */
  acquire(id, options = {}) {
    return this.request("POST", `/devices/${id}/override`, { body: JSON.stringify(options) });
  }

  /** `body` is a PNG, JPEG or WebP picture as a Blob or an ArrayBuffer. */
  image(id, lease, body) {
    return this.request("POST", `/devices/${id}/image`, { body, lease });
  }

  release(id, lease) {
    return this.request("DELETE", `/devices/${id}/override`, { lease });
  }

  async stream(id, options = {}) {
    const { lease } = await this.acquire(id, { duration_ms: 5000, ...options });
    const socket = new WebSocket(`${this.base.replace("http", "ws")}/devices/${id}/stream`);
    const ready = await new Promise((resolve, reject) => {
      socket.onopen = () => socket.send(JSON.stringify({ api: 1, token: this.token, lease }));
      socket.onmessage = ({ data }) => {
        const message = JSON.parse(data);
        if (message.type === "ready") resolve(message);
        else reject(new Error(message.message));
      };
      socket.onclose = socket.onerror = () => reject(new Error("Omni LCD closed the connection."));
    });
    return new Stream(this, id, lease, socket, ready);
  }
}

// Browsers slow down the timers and `toBlob` of hidden pages, but not of workers.
const WORKER = `
  let canvas, context;
  onmessage = async ({ data: { wait, bitmap } }) => {
    if (wait !== undefined) return setTimeout(() => postMessage(null), wait);
    if (canvas?.width !== bitmap.width || canvas.height !== bitmap.height) {
      canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
      context = canvas.getContext("2d", { alpha: false });
    }
    context.drawImage(bitmap, 0, 0);
    bitmap.close();
    postMessage(await canvas.convertToBlob({ type: "image/jpeg", quality: 0.9 }));
  };`;

class Stream {
  onend = () => {};

  constructor(lcd, id, lease, socket, { width, height }) {
    Object.assign(this, { lcd, id, lease, socket, width, height, live: true });
    let reason = "the connection was closed";
    socket.onerror = null;
    socket.onmessage = ({ data }) => {
      const message = JSON.parse(data);
      if (message.type === "ended") reason = message.message;
      else console.warn("Omni LCD:", message.message);
    };
    socket.onclose = () => {
      this.live = false;
      this.onend(reason);
    };
  }

  /** Sends one JPEG. Returns false if it was skipped, because the last one is still on its way. */
  send(jpeg) {
    if (!this.live || this.socket.bufferedAmount > 0) return false;
    this.socket.send(jpeg);
    return true;
  }

  /**
   * Calls `draw` and sends the canvas `fps` times per second until the stream
   * ends, also while the page is hidden. Browsers only.
   */
  async run(canvas, draw, fps = 30) {
    const url = URL.createObjectURL(new Blob([WORKER], { type: "text/javascript" }));
    const worker = new Worker(url);
    const ask = (message, transfer = []) => new Promise((resolve, reject) => {
      worker.onmessage = ({ data }) => resolve(data);
      worker.onerror = () => reject(new Error("The page does not allow workers from blob: addresses."));
      worker.postMessage(message, transfer);
    });
    try {
      const start = performance.now();
      for (let frame = 1; this.live; frame++) {
        draw((performance.now() - start) / 1000);
        // Right after drawing, while WebGL still has the picture.
        const bitmap = await createImageBitmap(canvas);
        this.send(await ask({ bitmap }, [bitmap]));
        const now = performance.now() - start;
        if (now > (frame * 1000) / fps + 500) frame = Math.floor((now * fps) / 1000);
        await ask({ wait: Math.max(0, (frame * 1000) / fps - now) });
      }
    } finally {
      worker.terminate();
      URL.revokeObjectURL(url);
    }
  }

  async stop() {
    this.live = false;
    await this.lcd.release(this.id, this.lease).catch(() => {});
    this.socket.close();
  }
}
