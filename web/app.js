// TTPal control panel. No frameworks and no external resources.

const params = new URLSearchParams(location.hash.slice(1));
if (params.get("token")) {
  localStorage.setItem("token", params.get("token"));
  // Keeps the token out of the address bar and the history.
  history.replaceState(null, "", "/");
}
const token = localStorage.getItem("token") ?? "";

const $ = (id) => document.getElementById(id);
/** Creates an element: h("div", {class: "x", onclick: f}, ...children). */
function h(tag, props = {}, ...children) {
  const element = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (key.startsWith("on")) element.addEventListener(key.slice(2), value);
    else if (key in element && key !== "list") element[key === "class" ? "className" : key] = value;
    else if (key === "class") element.className = value;
    else element.setAttribute(key, value);
  }
  element.append(...children.flat().filter((c) => c != null && c !== false));
  return element;
}

let socket;
let state = null;
let page = params.get("page") || null; // a page name or "device:<id>"
let drafts = {}; // unsaved configurations by device ID
let errors = [];
let refresh = () => {}; // updates the current page from `state`
let rates = {};
let connection = "connecting";

const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const currentDevice = () => state?.devices.find((d) => `device:${d.id}` === page);
const send = (cmd, data = {}) => {
  if (socket?.readyState === WebSocket.OPEN) socket.send(JSON.stringify({ cmd, ...data }));
};

function connect() {
  socket = new WebSocket(`ws://${location.host}/panel/socket`);
  socket.binaryType = "arraybuffer";
  socket.onopen = () => {
    socket.send(token);
    watch();
  };
  socket.onmessage = ({ data }) => {
    if (typeof data !== "string") return drawFrame(data);
    const message = JSON.parse(data);
    if (message.type === "denied") {
      connection = "denied";
      banners();
    } else if (message.type === "error") {
      showError(message.message);
    } else {
      connection = "ok";
      update(message);
    }
  };
  socket.onclose = () => {
    if (connection === "denied") return;
    connection = "lost";
    banners();
    setTimeout(connect, 2000);
  };
}

/** Pictures are only requested while the page is visible. */
function watch() {
  const device = currentDevice();
  const visible = device && !document.hidden;
  send("watch", { device: visible ? device.id : null });
  if (visible && drafts[device.id]) send("draft", { config: drafts[device.id] });
}
document.addEventListener("visibilitychange", watch);

function update(next) {
  const now = performance.now();
  for (const device of next.devices) {
    const last = rates[device.id];
    if (!last) rates[device.id] = { at: now, sent: device.sent, fps: 0 };
    else if (now - last.at > 1500) {
      const fps = Math.max(0, (device.sent - last.sent) * 1000 / (now - last.at));
      rates[device.id] = { at: now, sent: device.sent, fps };
    }
    // A draft that matches the saved configuration is no longer one.
    if (same(drafts[device.id], device.config)) delete drafts[device.id];
  }
  const cpu = state && now - state.at > 0 ? (next.cpu_ms - state.cpu_ms) / (now - state.at) * 100 : 0;
  next.at = now;
  next.cpu = state ? state.cpu * 0.8 + cpu * 0.2 : 0;
  const first = !state;
  state = next;
  if (first || !page || (page.startsWith("device:") && !currentDevice())) {
    if (!["settings", "diagnostics", "about"].includes(page)) {
      page = state.devices[0] ? `device:${state.devices[0].id}` : null;
    }
    open(page);
  }
  sidebar();
  banners();
  refresh();
}

function open(next) {
  page = next;
  const device = currentDevice();
  const pages = { settings: settingsPage, diagnostics: diagnosticsPage, about: aboutPage };
  refresh = () => {};
  $("page").replaceChildren(device ? devicePage(device.id) : (pages[page] ?? emptyPage)());
  watch();
  sidebar();
  refresh();
}

let sidebarKey = "";
function sidebar() {
  if (!state) return;
  const items = state.devices.map((d) => [d.id, d.name.replace("Thermaltake ", ""), linkState(d)]);
  const key = JSON.stringify([items, page]);
  if (key === sidebarKey) return;
  sidebarKey = key;
  $("devices").replaceChildren(...items.map(([id, name, [color, text]]) =>
    h("button", { class: page === `device:${id}` ? "on" : "", title: text, style: "width:100%", onclick: () => open(`device:${id}`) },
      h("span", { class: `dot ${color}` }), name)));
  for (const button of document.querySelectorAll("#sidebar [data-page]")) {
    button.className = button.dataset.page === page ? "on" : "";
  }
}
for (const button of document.querySelectorAll("#sidebar [data-page]")) {
  button.onclick = () => state && open(button.dataset.page);
}

function linkState(device) {
  if (device.connected) return ["good", "Connected"];
  if (state.vendor_running) return ["warn", "In use by TT RGB PLUS"];
  return ["", "Disconnected"];
}

function showError(message) {
  errors = [...errors.filter((e) => e !== message), message].slice(-3);
  banners();
}

let bannerKey = "";
function banners() {
  const list = [];
  if (connection === "denied") {
    list.push(["", "This page has no access. Open the control panel from the TTPal icon next to the clock."]);
  } else if (connection === "lost") {
    list.push(["warn", "TTPal is not running. This page reconnects by itself."]);
  }
  if (state?.vendor_running) {
    list.push(["warn", "TT RGB PLUS is running and controls the same displays. Close it to continue; TTPal connects by itself."]);
  }
  if (state?.notice) list.push(["", state.notice, () => send("dismiss_notice")]);
  for (const error of errors) {
    list.push(["", error, () => { errors = errors.filter((e) => e !== error); banners(); }]);
  }
  const key = JSON.stringify(list);
  if (key === bannerKey) return;
  bannerKey = key;
  $("banners").replaceChildren(...list.map(([kind, text, dismiss]) =>
    h("div", { class: `banner ${kind}` }, text, dismiss && h("button", { onclick: dismiss }, "Dismiss"))));
}

// ---- Display page ----

let canvas = null;

/** The first byte says how often the picture was turned clockwise for the hardware. */
async function drawFrame(buffer) {
  const target = canvas;
  if (!target) return;
  const turns = new Uint8Array(buffer, 0, 1)[0];
  const picture = await createImageBitmap(new Blob([new Uint8Array(buffer, 1)], { type: "image/jpeg" }));
  const sideways = turns % 2 === 1;
  const [width, height] = sideways ? [picture.height, picture.width] : [picture.width, picture.height];
  if (target.width !== width || target.height !== height) Object.assign(target, { width, height });
  const context = target.getContext("2d");
  context.setTransform(1, 0, 0, 1, width / 2, height / 2);
  context.rotate(-turns * Math.PI / 2);
  context.drawImage(picture, -picture.width / 2, -picture.height / 2);
  picture.close();
}

function devicePage(id) {
  const device = () => state.devices.find((d) => d.id === id);
  const config = () => drafts[id] ?? device().config;
  const syncs = []; // each one updates a control from the configuration

  let timer = null;
  /** Edits a copy of the configuration and previews it. */
  const edit = (change) => {
    const next = structuredClone(config());
    change(next.profile, next);
    if (same(next, device().config)) {
      delete drafts[id];
      send("draft");
    } else {
      drafts[id] = next;
      // Dragging produces many changes; the preview gets the latest one.
      timer ??= setTimeout(() => {
        timer = null;
        if (drafts[id]) send("draft", { config: drafts[id] });
      }, 60);
    }
    refresh();
  };

  const segments = (options, get, set) => {
    const buttons = options.map(([value, text, hint]) =>
      h("button", { title: hint ?? "", onclick: () => edit((p, c) => set(p, c, value)) }, text));
    syncs.push(() => buttons.forEach((b, i) => {
      const on = get(config().profile, config()) === options[i][0];
      b.className = on ? "on" : "";
      b.setAttribute("aria-pressed", on);
    }));
    return h("div", { class: "segments" }, buttons);
  };
  const slider = (label, props, format, get, set) => {
    const input = h("input", { type: "range", ...props, "aria-label": label, oninput: () => edit((p) => set(p, Number(input.value))) });
    const output = h("output");
    syncs.push(() => {
      const value = get(config().profile);
      if (Number(input.value) !== value) input.value = value;
      output.textContent = format(value);
    });
    return [h("span", {}, label), h("div", { class: "slider" }, input, output)];
  };
  const check = (label, get, set) => {
    const input = h("input", { type: "checkbox", onchange: () => edit((p) => set(p, input.checked)) });
    syncs.push(() => { input.checked = get(config().profile); });
    return h("label", { class: "check" }, input, label);
  };

  // Preview with mouse cropping.
  canvas = h("canvas", { class: device().round ? "round" : "", title: "Drag to move the picture, use the mouse wheel to zoom" });
  const manual = (p) => p.transform.scaling.manual ?? { scale: 1, x: 0, y: 0 };
  const crop = (change) => edit((p) => { p.transform.scaling = { manual: change(manual(p)) }; });
  const zoomTo = (m, scale) => {
    const next = Math.min(20, Math.max(0.05, scale));
    return { scale: next, x: m.x * next / m.scale, y: m.y * next / m.scale };
  };
  canvas.onpointerdown = (e) => canvas.setPointerCapture(e.pointerId);
  canvas.onpointermove = (e) => {
    if (!canvas.hasPointerCapture(e.pointerId) || !config().profile.media) return;
    const factor = canvas.width / canvas.clientWidth;
    crop((m) => ({ ...m, x: m.x + e.movementX * factor, y: m.y + e.movementY * factor }));
  };
  canvas.addEventListener("wheel", (e) => {
    e.preventDefault();
    if (config().profile.media) crop((m) => zoomTo(m, m.scale * Math.exp(-e.deltaY / 800)));
  }, { passive: false });

  const link = h("span");
  const status = h("div", { class: "status" });
  const problems = h("div", { class: "error" });
  const play = h("button", { onclick: () => send(device().playing && !device().paused ? "pause" : "play", { device: id }) });
  const stop = h("button", { title: "The display returns to its own screen", onclick: () => send("stop", { device: id }) }, "Stop");
  const apply = h("button", { class: "primary", onclick: () => send("apply", { device: id, config: config() }) }, "Apply and save");
  const discard = h("button", { onclick: () => { delete drafts[id]; send("draft"); refresh(); } }, "Discard changes");

  // Media library.
  const library = h("div", { class: "media" });
  let libraryKey = "";
  const addFiles = async (files) => {
    for (const file of files) {
      const response = await request(`/panel/media/${encodeURIComponent(file.name)}`, { method: "POST", body: file });
      const text = await response.text();
      if (response.ok) edit((p) => { p.media = text; });
      else showError(`${file.name}: ${text}`);
    }
  };
  const picker = h("input", { type: "file", multiple: true, accept: ".png,.jpg,.jpeg,.bmp,.gif,.webp", hidden: true, onchange: () => { addFiles([...picker.files]); picker.value = ""; } });
  dropTarget = addFiles;
  const remove = h("button", { class: "danger", onclick: () => {
    const name = config().profile.media;
    if (remove.dataset.sure !== name) {
      remove.dataset.sure = name;
      remove.textContent = "Really delete?";
      setTimeout(() => { remove.dataset.sure = ""; remove.textContent = "Delete from library"; }, 3000);
    } else {
      send("delete_media", { name });
      edit((p) => { p.media = device().config.profile.media; });
    }
  } }, "Delete from library");
  syncs.push(() => {
    const selected = config().profile.media;
    remove.disabled = !selected || state.devices.some((d) => d.config.profile.media === selected);
    const key = JSON.stringify([state.media, selected]);
    if (key === libraryKey) return;
    libraryKey = key;
    library.replaceChildren(...state.media.map(({ name, bytes }) => {
      const image = h("img", { alt: "" });
      thumbnail(name, bytes).then((url) => { image.src = url; }, () => {});
      return h("button", { class: `tile ${name === selected ? "on" : ""}`, title: name, onclick: () => edit((p) => { p.media = name; }) }, image, h("span", {}, name));
    }));
  });

  // Profile files stay in the browser; the media name must exist in the library.
  const importer = h("input", { type: "file", accept: ".json", hidden: true, onchange: async () => {
    try {
      const profile = JSON.parse(await importer.files[0].text());
      edit((p) => {
        for (const key of Object.keys(p)) if (key in profile) p[key] = profile[key];
        if (!state.media.some((m) => m.name === p.media)) p.media = device().config.profile.media;
      });
    } catch {
      showError("This is not a TTPal profile.");
    }
    importer.value = "";
  } });

  const scalings = [
    ["fit", "Fit", "Show the whole picture"],
    ["fill", "Fill", "Cover the display and cut off the edges"],
    ["stretch", "Stretch", "Cover the display without keeping proportions"],
    ["center_crop", "Original size", "One picture pixel per display pixel"],
    ["manual", "Custom crop", "Drag the preview and zoom with the mouse wheel"],
  ];
  const scalingName = (p) => typeof p.transform.scaling === "string" ? p.transform.scaling : "manual";
  const zoom = h("div", { class: "grid", style: "margin-top:12px" }, slider("Zoom", { min: -3, max: 3, step: 0.01 }, () => `${manual(config().profile).scale.toFixed(2)}x`,
    (p) => Math.round(Math.log(manual(p).scale) * 100) / 100, (p, v) => { p.transform.scaling = { manual: zoomTo(manual(p), Math.exp(v)) }; }));
  syncs.push(() => { zoom.hidden = scalingName(config().profile) !== "manual"; zoom.style.display = zoom.hidden ? "none" : ""; });

  const turns = [["R0", "0°"], ["R90", "90°"], ["R180", "180°"], ["R270", "270°"]];
  const background = h("input", { type: "color", oninput: () => edit((p) => {
    p.transform.background = [1, 3, 5].map((i) => parseInt(background.value.slice(i, i + 2), 16));
  }), "aria-label": "Background colour" });
  syncs.push(() => {
    background.value = "#" + config().profile.transform.background.map((v) => v.toString(16).padStart(2, "0")).join("");
  });
  const custom = check("Set brightness", (p) => p.brightness != null, (p, on) => { p.brightness = on ? 100 : null; });
  const brightness = slider("Brightness", { min: 0, max: 100 }, (v) => `${v}%`, (p) => p.brightness ?? 100, (p, v) => { p.brightness = v; });
  syncs.push(() => { brightness[1].firstChild.disabled = config().profile.brightness == null; });

  refresh = () => {
    const d = device();
    if (!d) return;
    const draft = drafts[id];
    const [color, text] = linkState(d);
    link.replaceChildren(h("span", { class: `dot ${color}` }), text);
    canvas.classList.toggle("draft", !!draft);
    const portrait = ["R90", "R270"].includes(config().orientation);
    const size = portrait ? [d.height, d.width] : [d.width, d.height];
    canvas.style.width = `${308 * size[0] / Math.max(...size)}px`;
    canvas.style.height = `${308 * size[1] / Math.max(...size)}px`;
    status.className = `status ${draft ? "draft" : "muted"}`;
    status.textContent = draft ? "Preview only, not on the display yet"
      : !d.playing ? "Stopped" : d.paused ? "Paused" : `On the display, ${rates[id].fps.toFixed(1)} FPS`;
    problems.textContent = [...d.errors, ...(draft && state.preview_error ? [state.preview_error] : [])].join(" ");
    play.textContent = d.playing && !d.paused ? "Pause" : "Play";
    play.disabled = !d.connected || (!d.playing && !d.config.profile.media);
    stop.disabled = !d.playing;
    apply.disabled = discard.disabled = !draft;
    if (!config().profile.media || (!draft && !d.playing)) {
      canvas.getContext("2d").clearRect(-999, -999, 1999, 1999);
    }
    syncs.forEach((sync) => sync());
  };

  return h("div", {},
    h("div", { class: "row title" }, h("h1", {}, device().name), h("span", { class: "muted" }, `${device().width} × ${device().height}`), link),
    h("div", { class: "columns" },
      h("div", {},
        h("div", { class: "card" }, h("div", { class: "stage" }, canvas), status, problems,
          h("div", { class: "row", style: "justify-content:center" }, play, stop),
          h("div", { class: "row", style: "justify-content:center;margin-top:10px" }, apply, discard)),
        h("div", { class: "card" }, h("h2", {}, "How the display is mounted"),
          segments(turns, (_, c) => c.orientation, (_, c, v) => { c.orientation = v; }),
          h("p", { class: "hint" }, "If pictures look upside down or sideways on the hardware, turn them here. The preview always shows how it should look."))),
      h("div", {},
        h("div", { class: "card" }, h("h2", {}, "Media"),
          h("div", { class: "row" }, h("button", { onclick: () => picker.click() }, "Add files…"), remove, picker,
            h("span", { class: "grow" }),
            h("button", { onclick: () => importer.click() }, "Import profile…"), importer,
            h("button", { onclick: () => save("ttpal-profile.json", JSON.stringify(config().profile, null, 2)) }, "Export")),
          library, h("p", { class: "hint" }, "PNG, JPEG, BMP, GIF or WebP. You can also drop files on this page.")),
        h("div", { class: "card" }, h("h2", {}, "Picture"),
          segments(scalings, scalingName, (p, _, v) => { p.transform.scaling = v === "manual" ? { manual: manual(p) } : v; }), zoom,
          h("div", { class: "grid", style: "margin-top:12px" },
            h("span", {}, "Turn picture"), h("div", {}, segments(turns, (p) => p.transform.rotation, (p, _, v) => { p.transform.rotation = v; })),
            h("span", {}, "Mirror"), h("div", { class: "row" },
              check("Horizontally", (p) => p.transform.flip_horizontal, (p, v) => { p.transform.flip_horizontal = v; }),
              check("Vertically", (p) => p.transform.flip_vertical, (p, v) => { p.transform.flip_vertical = v; })),
            h("span", {}, "Background"), h("div", {}, background),
            slider("JPEG quality", { min: 30, max: 100 }, String, (p) => p.quality, (p, v) => { p.quality = v; }))),
        h("div", { class: "card" }, h("h2", {}, "Playback"),
          h("div", { class: "grid" },
            slider("FPS limit", { min: 1, max: 60 }, String, (p) => p.max_fps, (p, v) => { p.max_fps = v; }),
            slider("Speed", { min: 0.1, max: 4, step: 0.05 }, (v) => `${v.toFixed(2)}x`, (p) => p.speed, (p, v) => { p.speed = v; }),
            device().brightness && [custom, brightness[1]]),
          check("Repeat", (p) => p.looping, (p, v) => { p.looping = v; }),
          h("p", { class: "hint" }, "Slower animations keep their own speed. The round display accepts about 34 frames per second at most.")))));
}

const request = (url, options = {}) => fetch(url, { ...options, headers: { "x-ttpal-token": token } });

const thumbnails = new Map();
function thumbnail(name, bytes) {
  const key = `${name}:${bytes}`;
  if (!thumbnails.has(key)) {
    thumbnails.set(key, request(`/panel/media/${encodeURIComponent(name)}`).then(async (response) => {
      if (!response.ok) throw new Error(response.status);
      return URL.createObjectURL(await response.blob());
    }));
  }
  return thumbnails.get(key);
}

function save(name, text) {
  const url = URL.createObjectURL(new Blob([text], { type: "text/plain" }));
  h("a", { href: url, download: name }).click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

let dropTarget = null;
addEventListener("dragover", (e) => {
  e.preventDefault();
  document.body.classList.toggle("dropping", !!currentDevice());
});
addEventListener("dragleave", (e) => { if (!e.relatedTarget) document.body.classList.remove("dropping"); });
addEventListener("drop", (e) => {
  e.preventDefault();
  document.body.classList.remove("dropping");
  if (currentDevice()) dropTarget?.([...e.dataTransfer.files]);
});

// ---- Other pages ----

function emptyPage() {
  return h("div", {}, h("h1", {}, "No supported display found"),
    h("p", { class: "muted" }, "TTPal supports the Thermaltake displays with the USB IDs 264A:233C and 264A:233D."),
    h("button", { onclick: () => send("rescan") }, "Search again"));
}

function settingsPage() {
  const change = (key, value) => send("settings", { settings: { ...state.settings, [key]: value } });
  const syncs = [];
  const check = (label, get, set) => {
    const input = h("input", { type: "checkbox", onchange: () => set(input.checked) });
    syncs.push(() => { input.checked = get(); });
    return h("label", { class: "check" }, input, label);
  };
  const number = (label, key, min, max, unit) => {
    const input = h("input", { type: "number", min, max, "aria-label": label, onchange: () => {
      change(key, Math.round(Math.min(max, Math.max(min, Number(input.value) || min))));
    } });
    syncs.push(() => { if (document.activeElement !== input) input.value = state.settings[key]; });
    return [h("span", {}, label), h("div", { class: "row" }, input, h("span", { class: "muted" }, unit))];
  };
  const level = h("select", { "aria-label": "Log level", onchange: () => change("log_level", level.value) },
    ["OFF", "ERROR", "WARN", "INFO", "DEBUG", "TRACE"].map((v) => h("option", { value: v }, v)));
  syncs.push(() => { level.value = state.settings.log_level; });
  refresh = () => syncs.forEach((sync) => sync());
  return h("div", { style: "max-width:640px" }, h("h1", { style: "margin-bottom:16px" }, "Settings"),
    h("div", { class: "card" }, h("h2", {}, "Start"),
      check("Launch with Windows (stays next to the clock)", () => state.autostart, (v) => send("autostart", { enabled: v })),
      check("Open this panel when TTPal is started by hand", () => state.settings.open_panel, (v) => change("open_panel", v))),
    h("div", { class: "card" }, h("h2", {}, "Displays"),
      check("Reconnect displays automatically", () => state.settings.auto_reconnect, (v) => change("auto_reconnect", v)),
      h("div", { class: "grid", style: "grid-template-columns:220px 1fr" },
        number("FPS limit for new displays", "default_fps", 1, 60, "FPS"),
        number("Animation cache per display", "cache_mb", 0, 256, "MB"),
        h("span", {}, "Log level"), h("div", {}, level)),
      h("p", { class: "hint" }, "Animations that do not fit in the cache are decoded again on every pass, which uses more CPU.")),
    h("button", { onclick: () => send("settings", { settings: {} }) }, "Restore default settings"),
    h("p", { class: "hint" }, "Display profiles are kept."));
}

function diagnosticsPage() {
  const usage = h("p", { class: "muted" });
  const text = h("pre", {}, "Loading…");
  const load = async () => {
    const response = await request("/panel/report");
    text.textContent = response.ok ? await response.text() : "The report is not available.";
  };
  load();
  refresh = () => { usage.textContent = `Memory ${(state.memory / 1e6).toFixed(1)} MB, CPU ${state.cpu.toFixed(1)}% of one core (this panel included, the browser not)`; };
  return h("div", {}, h("h1", {}, "Diagnostics"), usage,
    h("div", { class: "row" }, h("button", { onclick: load }, "Refresh"),
      h("button", { onclick: () => send("rescan") }, "Search for displays"),
      h("button", { onclick: () => save("ttpal-diagnostics.txt", text.textContent) }, "Save report")),
    h("p", { class: "hint" }, "The report stays on this computer. It contains no media names or serial numbers."), text);
}

function aboutPage() {
  return h("div", { style: "max-width:640px" }, h("h1", {}, "TTPal"),
    h("p", { class: "muted" }, `Version ${state.version}`),
    h("p", {}, "A lightweight, open-source LCD controller for Thermaltake devices."),
    // Links are added once the project owner has provided them.
    h("p", { class: "muted" }, "GitHub repository: not published yet. Ko-fi: not set up yet."),
    h("div", { class: "card" }, h("h2", {}, "License"), "MIT License. See LICENSE and THIRD_PARTY_NOTICES.md for details."),
    h("div", { class: "card" }, h("h2", {}, "Disclaimer"),
      "TTPal is an independent, unofficial open-source project. It is not affiliated with, endorsed by, or sponsored by Thermaltake. Thermaltake and related product names belong to their respective owners."));
}

connect();
