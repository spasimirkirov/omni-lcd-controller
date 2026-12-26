// The page in the Omni LCD window. No frameworks and no external resources.

const { invoke } = window.__TAURI__.core;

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

let state = null;
let page = location.hash.slice(1) || "dashboard"; // a page name or "device:<id>"
let drafts = {}; // changes on their way to the display, by device ID
const past = {}; // earlier configurations for "Undo", by device ID
let errors = [];
let refresh = () => {}; // updates the current page from `state`
let rates = {};
let watched = "";
const canvases = new Map(); // visible previews by device ID

/** Compares values regardless of the order of object keys. */
const sorted = (_, v) => (v && typeof v === "object" && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort(([a], [b]) => (a < b ? -1 : 1))) : v);
const same = (a, b) => JSON.stringify(a, sorted) === JSON.stringify(b, sorted);
const ICONS = {
  dashboard: "M4 4h7v9H4zM13 4h7v5h-7zM13 11h7v9h-7zM4 15h7v5H4z",
  cpu_cooler: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8z",
  external_display: "M3 7h18v10H3zM8 20h8",
  settings: "M4 7h9M17 7h3M4 17h3M11 17h9M15 4.5v5M9 14.5v5",
  diagnostics: "M3 12h4l3-7 4 14 3-7h4",
  profiles: "M12 3l9 5-9 5-9-5zM3 12.5l9 5 9-5M3 17l9 5 9-5",
  request: "M12 5v14M5 12h14",
  about: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 11v5M12 8v.01",
};
const KINDS = [["cpu_cooler", "CPU Cooler"], ["external_display", "External Display"]];
const SVG = "http://www.w3.org/2000/svg";
function svg(tag, attributes, ...children) {
  const element = document.createElementNS(SVG, tag);
  for (const [key, value] of Object.entries(attributes)) element.setAttribute(key, value);
  element.append(...children);
  return element;
}
const icon = (name) => svg("svg", { viewBox: "0 0 24 24", class: "icon", "aria-hidden": "true" }, svg("path", { d: ICONS[name] }));

const currentDevice = () => state?.devices.find((d) => `device:${d.id}` === page);
/** Commands run one after another, because the order matters. */
let commands = Promise.resolve();
const send = (cmd, data = {}) => {
  commands = commands.then(() => invoke("command", { command: { cmd, ...data } })).catch((e) => showError(String(e))).then(load).catch(console.error);
};
const load = async () => update(await invoke("state"));
/** Shows the latest change on the display at once. While that takes time, newer changes
    replace each other. The file is written after the last one. */
const pushing = new Set();
let saveTimer = 0;
async function push(id) {
  if (pushing.has(id)) return;
  pushing.add(id);
  while (drafts[id]) {
    const config = drafts[id];
    const scene = state.active_scene;
    commands = commands.then(() => invoke("command", { command: { cmd: "apply", device: id, scene, config } })).catch((e) => showError(String(e))).then(load).catch(console.error);
    await commands;
    if (drafts[id] === config) delete drafts[id];
    await sleep(40);
  }
  pushing.delete(id);
  refresh();
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => send("save"), 600);
}
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** Repeats a task for the life of the window; each run waits for the last one. */
async function repeat(task, ms) {
  for (;;) {
    try {
      await task();
    } catch (e) {
      console.error(e);
    }
    await sleep(ms);
  }
}

async function loadPictures() {
  if (!watched || document.hidden) return;
  const data = await invoke("pictures");
  const view = new DataView(data);
  for (let at = 0; at < data.byteLength;) {
    const [turns, idLength, length] = [view.getUint8(at), view.getUint8(at + 1), view.getUint32(at + 2, true)];
    const id = new TextDecoder().decode(new Uint8Array(data, at + 6, idLength));
    at += 6 + idLength;
    drawFrame(id, turns, new Uint8Array(data, at, length));
    at += length;
  }
}

/** Pictures are only requested while the page is visible. */
function watch() {
  const device = currentDevice();
  const dashboard = page === "dashboard";
  const devices = document.hidden ? [] : device ? [device.id] : dashboard ? state?.devices.map((d) => d.id) ?? [] : [];
  watched = devices.join();
  send("watch", { devices, sensors: dashboard && !document.hidden });
}
document.addEventListener("visibilitychange", watch);

function update(next) {
  const now = performance.now();
  if (state && next.active_scene !== state.active_scene) {
    // Unsent changes and "Undo" belong to the profile that was shown before.
    drafts = {};
    for (const id of Object.keys(past)) delete past[id];
  }
  for (const device of next.devices) {
    const last = rates[device.id];
    if (!last) rates[device.id] = { at: now, sent: device.sent, fps: 0 };
    else if (now - last.at > 1500) {
      const fps = Math.max(0, (device.sent - last.sent) * 1000 / (now - last.at));
      rates[device.id] = { at: now, sent: device.sent, fps };
    }
    // The change has arrived.
    if (same(drafts[device.id], device.config)) delete drafts[device.id];
  }
  const cpu = state && now - state.at > 0 ? (next.cpu_ms - state.cpu_ms) / (now - state.at) * 100 : 0;
  next.at = now;
  next.cpu = state ? state.cpu * 0.8 + cpu * 0.2 : 0;
  const first = !state;
  state = next;
  record();
  if (first || (page.startsWith("device:") && !currentDevice())) open(PAGES[page] ? page : "dashboard");
  else if (page === "dashboard" && !document.hidden && watched !== state.devices.map((d) => d.id).join()) open(page);
  sidebar();
  banners();
  refresh();
}

function open(next) {
  page = next;
  const device = currentDevice();
  refresh = () => {};
  dropTarget = undoLast = null;
  canvases.clear();
  $("page").replaceChildren(device ? devicePage(device.id) : PAGES[page]());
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
  $("devices").replaceChildren(...KINDS.flatMap(([kind, title]) => {
    const own = items.filter((_, i) => state.devices[i].kind === kind);
    return [h("h2", {}, title), ...own.map(([id, name, [color, text]]) =>
      h("button", { class: page === `device:${id}` ? "on" : "", title: text, onclick: () => open(`device:${id}`) },
        icon(kind), h("span", { class: "grow" }, name), h("span", { class: `dot ${color}`, role: "img", "aria-label": text }))),
      !own.length && h("p", { class: "hint none" }, "Not connected")].filter(Boolean);
  }));
  for (const button of document.querySelectorAll("#sidebar [data-page]")) {
    button.className = button.dataset.page === page ? "on" : "";
  }
}
for (const button of document.querySelectorAll("#sidebar [data-page]")) {
  button.prepend(icon(button.dataset.page));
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

/** What the update function is doing, and the button that fits. */
function updateState() {
  const { phase, available, checked, error } = state.update;
  const percent = phase.downloading;
  if (percent !== undefined) return { text: `Downloading version ${available}: ${percent}%` };
  if (phase === "installing") return { text: "Installing. Omni LCD closes and starts again by itself." };
  const install = available && ["Update now", () => send("install_update")];
  if (error) return { text: error, action: install || ["Try again", () => send("check_update")], error };
  if (available) return { text: `Version ${available} is available.`, action: install };
  if (phase === "checking") return { text: "Looking for a new version…" };
  return { text: checked ? "You have the newest version." : "", action: ["Check for updates", () => send("check_update")] };
}

let bannerKey = "";
function banners() {
  const list = [];
  if (state?.vendor_running) {
    list.push(["warn", "TT RGB PLUS is running and controls the same displays. Close it to continue; Omni LCD connects by itself."]);
  }
  if (state?.update.available) {
    const { text, action, error } = updateState();
    list.push([error ? "" : "update", text, ...(action ? [action[1], action[0]] : [])]);
  }
  if (state?.notice) list.push(["", state.notice, () => send("dismiss_notice")]);
  for (const error of errors) {
    list.push(["", error, () => { errors = errors.filter((e) => e !== error); banners(); }]);
  }
  const key = JSON.stringify(list);
  if (key === bannerKey) return;
  bannerKey = key;
  $("banners").replaceChildren(...list.map(([kind, text, act, label = "Dismiss"]) =>
    h("div", { class: `banner ${kind}` }, text, act && h("button", { class: kind === "update" ? "primary" : "", onclick: act }, label))));
}

// ---- Display page ----

/** Bytes: clockwise quarter turns for the hardware, length of the device ID, the ID, the JPEG. */
async function drawFrame(id, turns, jpeg) {
  const target = canvases.get(id);
  if (!target) return;
  const picture = await createImageBitmap(new Blob([jpeg], { type: "image/jpeg" }));
  const sideways = turns % 2 === 1;
  const [width, height] = sideways ? [picture.height, picture.width] : [picture.width, picture.height];
  if (target.width !== width || target.height !== height) Object.assign(target, { width, height });
  const context = target.getContext("2d");
  context.setTransform(1, 0, 0, 1, width / 2, height / 2);
  context.rotate(-turns * Math.PI / 2);
  context.drawImage(picture, -picture.width / 2, -picture.height / 2);
  picture.close();
}

const SENSORS = {
  cpu_load: { name: "CPU load", label: "CPU", unit: "%", max: 100 },
  coolant_temperature: { name: "Coolant temperature", label: "Water", unit: "°C", max: 70, digits: 1 },
  cpu_temperature: { name: "CPU temperature", label: "CPU", unit: "°C", max: 100 },
  gpu_temperature: { name: "GPU temperature", label: "GPU", unit: "°C", max: 100 },
  gpu_load: { name: "GPU load", label: "GPU", unit: "%", max: 100 },
  gpu_memory: { name: "GPU memory", label: "VRAM", unit: " GB", digits: 1 },
  gpu_power: { name: "GPU power", label: "GPU", unit: " W" },
  memory_used: { name: "Memory", label: "RAM", unit: " GB", digits: 1 },
};
/** Arrangements: names of the sections, and the lines between them as an SVG path on 100 x 100. */
const LAYOUTS = {
  off: ["Off", [], ""],
  whole: ["Whole display", ["Whole display"], ""],
  rows2: ["2 rows", ["Top", "Bottom"], "M0 50H100"],
  rows3: ["3 rows", ["Top", "Middle", "Bottom"], "M0 33.3H100M0 66.7H100"],
  rows4: ["4 rows", ["Row 1", "Row 2", "Row 3", "Row 4"], "M0 25H100M0 50H100M0 75H100"],
  columns2: ["2 columns", ["Left", "Right"], "M50 0V100"],
  columns3: ["3 columns", ["Left", "Middle", "Right"], "M33.3 0V100M66.7 0V100"],
  columns4: ["4 columns", ["Column 1", "Column 2", "Column 3", "Column 4"], "M25 0V100M50 0V100M75 0V100"],
  grid: ["4 quarters", ["Top left", "Top right", "Bottom left", "Bottom right"], "M0 50H100M50 0V100"],
  diagonal_up: ["Diagonal /", ["Top left", "Bottom right"], "M0 100L100 0"],
  diagonal_down: ["Diagonal \\", ["Top right", "Bottom left"], "M0 0L100 100"],
  cross: ["Both diagonals", ["Top", "Right", "Bottom", "Left"], "M0 0L100 100M0 100L100 0"],
};
/** What new sections show, in this order. */
const FIRST = [["cpu_temperature", [248, 113, 113]], ["gpu_temperature", [251, 146, 60]], ["cpu_load", [34, 211, 238]], ["gpu_load", [74, 222, 128]], ["coolant_temperature", [96, 165, 250]]];
const COLORS = [["White", "#ffffff"], ["Cyan", "#22d3ee"], ["Green", "#4ade80"], ["Yellow", "#fde047"], ["Orange", "#fb923c"], ["Red", "#f87171"], ["Pink", "#f472b6"], ["Purple", "#c084fc"], ["Blue", "#60a5fa"]];
const toHex = (rgb) => "#" + rgb.map((v) => v.toString(16).padStart(2, "0")).join("");
const fromHex = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
/** The sections that show something. */
const shown = ({ overlay }) => overlay.sections.slice(0, LAYOUTS[overlay.layout][1].length).filter((s) => s.sensor);
let tab = "sensors";

function devicePage(id) {
  const device = () => state.devices.find((d) => d.id === id);
  const config = () => drafts[id] ?? device().config;
  const syncs = []; // each one updates a control from the configuration

  let changed = 0;
  /** Changes a copy of the configuration, which goes to the display at once. */
  const edit = (change) => {
    const next = structuredClone(config());
    change(next.profile, next);
    if (same(next, config())) return;
    // One step back undoes a whole movement of a slider.
    if (performance.now() - changed > 700) past[id] = [...(past[id] ?? []).slice(-49), structuredClone(config())];
    changed = performance.now();
    put(next);
  };
  const put = (next) => {
    drafts[id] = next;
    push(id);
    refresh();
  };
  const back = () => {
    const last = past[id]?.pop();
    changed = 0;
    if (last) put(last);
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
  const canvas = h("canvas", { class: device().round ? "round" : "", title: "Drag to move the picture, use the mouse wheel to zoom" });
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
  canvases.set(id, canvas);
  const status = h("div", { class: "status muted" });
  const problems = h("div", { class: "error" });
  const play = h("button", { onclick: () => send(device().playing && !device().paused && !device().guest ? "pause" : "play", { device: id }) });
  const stop = h("button", { title: "The display returns to its own screen", onclick: () => send("stop", { device: id }) }, "Stop");
  const undo = h("button", { title: "Ctrl+Z", onclick: back }, "Undo");
  undoLast = back;

  const visible = () => {
    const d = device();
    return ["R90", "R270"].includes(config().orientation) ? [d.height, d.width] : [d.width, d.height];
  };
  const color = (label, get, set) => {
    const input = h("input", { type: "color", title: label, "aria-label": label, oninput: () => edit((p) => set(p, fromHex(input.value))) });
    syncs.push(() => { input.value = toHex(get(config().profile)); });
    return input;
  };

  // Sensor values in ready-made arrangements.
  const layouts = h("div", { class: "layouts", role: "group", "aria-label": "Arrangement" });
  let layoutsKey = "";
  const chooseLayout = (layout) => edit(({ overlay }) => {
    overlay.layout = layout;
    LAYOUTS[layout][1].forEach((_, i) => {
      const first = FIRST.filter(([name]) => state.cpu_temperature || name !== "cpu_temperature");
      const [sensor, color] = first.find(([name]) => !overlay.sections.some((s) => s?.sensor === name)) ?? first[i];
      overlay.sections[i] ??= { sensor, color };
    });
  });
  syncs.push(() => {
    const [width, height] = visible();
    const { layout } = config().profile.overlay;
    const key = [width, height, layout].join();
    if (key === layoutsKey) return;
    layoutsKey = key;
    const scale = 44 / Math.max(width, height);
    const unreadable = [...(width < 200 ? ["columns3", "columns4"] : []), ...(height < 200 ? ["rows4"] : [])];
    layouts.replaceChildren(...Object.entries(LAYOUTS).filter(([name]) => name === layout || !unreadable.includes(name)).map(([name, [title, , lines]]) => {
      const picture = svg("svg", { viewBox: "0 0 100 100", preserveAspectRatio: "none", class: device().round ? "round" : "", "aria-hidden": "true" }, svg("path", { d: name === "off" ? "M30 30L70 70M70 30L30 70" : lines }));
      Object.assign(picture.style, { width: `${width * scale}px`, height: `${height * scale}px` });
      return h("button", { class: name === layout ? "on" : "", "aria-pressed": name === layout, onclick: () => chooseLayout(name) }, h("span", { class: "shape" }, picture), title);
    }));
  });
  const swatches = (set, count = COLORS.length) => COLORS.slice(0, count).map(([name, hex]) => h("button", { class: "swatch", style: `background:${hex}`, title: name, "aria-label": name, onclick: () => edit((p) => set(p, fromHex(hex))) }));
  const rows = [0, 1, 2, 3].map((i) => {
    const section = (p) => p.overlay.sections[i];
    const name = h("b");
    const value = h("select", { onchange: () => edit((p) => { section(p).sensor = value.value || null; }) },
      h("option", { value: "" }, "Nothing"), Object.entries(SENSORS).map(([key, { name }]) => h("option", { value: key }, name)));
    const row = h("div", { class: "section" }, name, value,
      h("div", { class: "row" }, swatches((p, v) => { section(p).color = v; }, 6), color("Own color", (p) => section(p)?.color ?? [255, 255, 255], (p, v) => { section(p).color = v; })));
    syncs.push(() => {
      const { overlay } = config().profile;
      const names = LAYOUTS[overlay.layout][1];
      row.style.display = names[i] && overlay.sections[i] ? "" : "none";
      name.textContent = names[i] ?? "";
      value.setAttribute("aria-label", `Value: ${names[i]}`);
      value.value = section(config().profile)?.sensor ?? "";
    });
    return row;
  });
  const tint = color("Background color", (p) => p.overlay.backing_color, (p, v) => { p.overlay.backing_color = v; });
  const seeThrough = slider("Background transparency", { min: 0, max: 100 }, (v) => `${v}%`, (p) => 100 - p.overlay.backing_opacity, (p, v) => { p.overlay.backing_opacity = 100 - v; });
  syncs.push(() => {
    const clear = config().profile.overlay.backing === "clear";
    for (const element of [tint, ...seeThrough]) element.style.display = clear ? "none" : "";
  });
  const source = h("p", { class: "hint" });
  syncs.push(() => {
    source.hidden = state.cpu_temperature;
    source.textContent = "To show the CPU temperature, install \"Omni LCD CPU temperature\" from the download page. It adds the signed PawnIO driver, which some games with anti-cheat programs do not accept.";
  });
  const look = h("div", {}, h("div", { class: "grid", style: "margin:16px 0;grid-template-columns:180px 1fr" },
    h("span", {}, "Look"), h("div", {}, segments([["number", "Number"], ["bar", "Number and bar"], ["ring", "Dial"]], (p) => p.overlay.style, (p, _, v) => { p.overlay.style = v; })),
    slider("Text size", { min: 30, max: 100 }, (v) => `${v}%`, (p) => p.overlay.size, (p, v) => { p.overlay.size = v; }),
    h("span", {}, "Text style"), h("div", {}, segments([["solid", "Solid"], ["acrylic", "Acrylic", "Frosted glass: the picture shows through the text, blurred"]], (p) => p.overlay.material, (p, _, v) => { p.overlay.material = v; })),
    slider("Text transparency", { min: 0, max: 90 }, (v) => `${v}%`, (p) => 100 - p.overlay.opacity, (p, v) => { p.overlay.opacity = 100 - v; }),
    h("span", {}, "Background"), h("div", { class: "row" },
      segments([["clear", "None"], ["color", "Color"]], (p) => p.overlay.backing, (p, _, v) => { p.overlay.backing = v; }), tint),
    seeThrough,
    h("span", {}, "Color for all"), h("div", { class: "row" }, swatches((p, v) => p.overlay.sections.forEach((s) => { s.color = v; })))), rows);
  syncs.push(() => { look.style.display = config().profile.overlay.layout === "off" ? "none" : ""; });

  // Media library.
  const library = h("div", { class: "media" });
  let libraryKey = "";
  const addFiles = async (files) => {
    for (const file of files) {
      try {
        const name = await invoke("add_media", await file.arrayBuffer(), { headers: { name: encodeURIComponent(file.name) } });
        edit((p) => { p.media = name; });
      } catch (e) {
        showError(`${file.name}: ${e}`);
      }
    }
  };
  const picker = h("input", { type: "file", multiple: true, accept: ".png,.jpg,.jpeg,.bmp,.gif,.webp", hidden: true, onchange: () => { addFiles([...picker.files]); picker.value = ""; } });
  dropTarget = addFiles;
  const removeButton = (name) => {
    const button = h("button", { class: "remove", title: "Delete from library", "aria-label": `Delete ${name}`, onclick: () => {
      if (button.textContent === "Delete?") return send("delete_media", { name });
      button.textContent = "Delete?";
      setTimeout(() => { button.textContent = "×"; }, 3000);
    } }, "×");
    return button;
  };
  syncs.push(() => {
    const selected = config().profile.media;
    const used = [...state.devices.map((d) => (drafts[d.id] ?? d.config).profile.media),
      ...state.scenes.filter((s) => s.id !== state.active_scene).flatMap((s) => s.media)];
    const key = JSON.stringify([state.media, selected, used]);
    if (key === libraryKey) return;
    libraryKey = key;
    const tile = (name, title, picture) => h("div", { class: "tile" }, h("button", { class: name === selected ? "on" : "", title, "aria-pressed": name === selected,
      onclick: () => edit((p) => { p.media = name; }) }, picture, h("span", {}, title)), name && !used.includes(name) && removeButton(name));
    library.replaceChildren(tile(null, "No picture", h("div", { class: "empty" })), ...state.media.map(({ name, bytes }) => {
      const image = h("img", { alt: "" });
      thumbnail(name, bytes).then((url) => { image.src = url; }, () => {});
      return tile(name, name, image);
    }));
  });

  // The page reads exported files itself; the media name must exist in the library.
  const importer = h("input", { type: "file", accept: ".json", hidden: true, onchange: async () => {
    try {
      const profile = JSON.parse(await importer.files[0].text());
      edit((p) => {
        for (const key of Object.keys(p)) if (key in profile) p[key] = profile[key];
        if (!state.media.some((m) => m.name === p.media)) p.media = device().config.profile.media;
      });
    } catch {
      showError("This is not a file with display settings of Omni LCD.");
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

  const cells = [-1, 0, 1].flatMap((y) => [-1, 0, 1].map((x) => {
    const name = `${["Top", "Middle", "Bottom"][y + 1]} ${["left", "center", "right"][x + 1]}`;
    return [x, y, h("button", { title: name, "aria-label": name, onclick: () => edit((p) => {
      Object.assign(p.transform, { align_x: x, align_y: y });
      const { scaling } = p.transform;
      if (scaling.manual) p.transform.scaling = { manual: { ...scaling.manual, x: 0, y: 0 } };
    }) })];
  }));
  syncs.push(() => cells.forEach(([x, y, cell]) => {
    const t = config().profile.transform;
    const moved = t.scaling.manual && (t.scaling.manual.x || t.scaling.manual.y);
    cell.className = !moved && t.align_x === x && t.align_y === y ? "on" : "";
  }));
  const position = h("div", { class: "position", role: "group", "aria-label": "Position" }, cells.map(([, , cell]) => cell));

  const turns = [["R0", "0°"], ["R90", "90°"], ["R180", "180°"], ["R270", "270°"]];
  const background = color("Background color", (p) => p.transform.background, (p, v) => { p.transform.background = v; });
  const custom = check("Set brightness", (p) => p.brightness != null, (p, on) => { p.brightness = on ? 100 : null; });
  const brightness = slider("Brightness", { min: 0, max: 100 }, (v) => `${v}%`, (p) => p.brightness ?? 100, (p, v) => { p.brightness = v; });
  syncs.push(() => { brightness[1].firstChild.disabled = config().profile.brightness == null; });

  const panels = [
    ["sensors", "Sensors", h("div", {}, layouts, look, source)],
    ["media", "Media", h("div", {},
      h("div", { class: "row" }, h("button", { class: "primary", onclick: () => picker.click() }, "Add files…"), picker,
        h("span", { class: "grow" }),
        h("button", { onclick: () => importer.click() }, "Import display settings…"), importer,
        h("button", { onclick: () => save("omni-lcd-display.json", JSON.stringify(config().profile, null, 2)) }, "Export")),
      library, h("p", { class: "hint" }, "PNG, JPEG, BMP, GIF or WebP. You can also drop files on this page."))],
    ["layout", "Crop and position", h("div", {},
      segments(scalings, scalingName, (p, _, v) => { p.transform.scaling = v === "manual" ? { manual: manual(p) } : v; }), zoom,
      h("div", { class: "grid", style: "margin-top:14px" },
        h("span", {}, "Position"), h("div", { class: "row" }, position, h("span", { class: "hint", style: "margin:0;flex:1" }, "Or drag the preview and zoom with the mouse wheel.")),
        h("span", {}, "Turn picture"), h("div", {}, segments(turns, (p) => p.transform.rotation, (p, _, v) => { p.transform.rotation = v; })),
        h("span", {}, "Mirror"), h("div", { class: "row" },
          check("Horizontally", (p) => p.transform.flip_horizontal, (p, v) => { p.transform.flip_horizontal = v; }),
          check("Vertically", (p) => p.transform.flip_vertical, (p, v) => { p.transform.flip_vertical = v; })),
        h("span", {}, "Background"), h("div", {}, background),
        slider("JPEG quality", { min: 30, max: 100 }, String, (p) => p.quality, (p, v) => { p.quality = v; })))],
    ["playback", "Playback", h("div", {},
      h("div", { class: "grid" },
        slider("FPS limit", { min: 1, max: 60 }, String, (p) => p.max_fps, (p, v) => { p.max_fps = v; }),
        slider("Speed", { min: 0.1, max: 4, step: 0.05 }, (v) => `${v.toFixed(2)}x`, (p) => p.speed, (p, v) => { p.speed = v; }),
        device().brightness && [custom, brightness[1]]),
      check("Repeat", (p) => p.looping, (p, v) => { p.looping = v; }),
      h("p", { class: "hint" }, "Slower animations keep their own speed. The round display accepts about 34 frames per second at most."))],
  ];
  const tabs = panels.map(([name, title]) => h("button", { role: "tab", onclick: () => showTab(name) }, title));
  const tabBar = h("div", { class: "tabs", role: "tablist" }, tabs);
  const showTab = (name) => {
    tab = name;
    panels.forEach(([key, , panel], i) => {
      panel.style.display = key === name ? "" : "none";
      tabs[i].className = key === name ? "on" : "";
      tabs[i].setAttribute("aria-selected", key === name);
    });
  };
  showTab(tab);

  refresh = () => {
    const d = device();
    if (!d) return;
    const [color, text] = linkState(d);
    link.replaceChildren(h("span", { class: `dot ${color}` }), text);
    const size = visible();
    canvas.style.width = `${308 * size[0] / Math.max(...size)}px`;
    canvas.style.height = `${308 * size[1] / Math.max(...size)}px`;
    status.textContent = !d.connected ? "Preview; the display shows it once it is connected"
      : d.guest ? `Shown by ${d.guest}. Press Play to take the display back.`
      : !d.playing ? "Stopped" : d.paused ? "Paused" : `On the display, ${rates[id].fps.toFixed(1)} FPS`;
    problems.textContent = [...d.errors, ...(state.preview_error ? [state.preview_error] : [])].join(" ");
    play.textContent = d.playing && !d.paused && !d.guest ? "Pause" : "Play";
    play.disabled = !d.connected || (!d.guest && !d.playing && !d.config.profile.media && !shown(d.config.profile).length);
    stop.disabled = !d.playing && !d.guest;
    undo.disabled = !past[id]?.length;
    const profile = config().profile;
    if ((!profile.media && !shown(profile).length) || (d.connected && !d.playing && !d.guest)) {
      canvas.getContext("2d").clearRect(-999, -999, 1999, 1999);
    }
    syncs.forEach((sync) => sync());
  };
  const [profiles, updateProfiles] = profileBar();
  syncs.push(updateProfiles);

  return h("div", {},
    h("div", { class: "row title" }, h("h1", {}, device().name), h("span", { class: "muted" }, `${device().width} × ${device().height}`), link),
    profiles,
    h("div", { class: "columns" },
      h("div", {},
        h("div", { class: "card" }, h("div", { class: "stage" }, canvas), status, problems,
          h("div", { class: "row", style: "justify-content:center" }, play, stop, undo),
          h("p", { class: "hint", style: "text-align:center" }, "Changes show on the display at once and are saved in the current profile.")),
        h("div", { class: "card" }, h("h2", {}, "How the display is mounted"),
          segments(turns, (_, c) => c.orientation, (_, c, v) => { c.orientation = v; }),
          h("p", { class: "hint" }, "If pictures look upside down or sideways on the hardware, turn them here. The preview always shows how it should look."))),
      h("div", { class: "card" }, tabBar, panels.map(([, , panel]) => panel))));
}

const thumbnails = new Map();
function thumbnail(name, bytes) {
  const key = `${name}:${bytes}`;
  if (!thumbnails.has(key)) {
    thumbnails.set(key, invoke("media", { name }).then((data) => URL.createObjectURL(new Blob([data]))));
  }
  return thumbnails.get(key);
}

function save(name, text) {
  const url = URL.createObjectURL(new Blob([text], { type: "text/plain" }));
  h("a", { href: url, download: name }).click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

let undoLast = null;
addEventListener("keydown", (e) => {
  if (!e.ctrlKey || e.code !== "KeyZ" || e.target.type === "text" || !undoLast) return;
  e.preventDefault();
  undoLast();
});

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

// ---- Profiles ----

/** Why the displays show this profile, if a program started it. */
function automatic() {
  const before = state.scenes.find((s) => s.id === state.return_to);
  return before && before.id !== state.active_scene ? `Started by a program. ${before.name} returns when it ends.` : "";
}

/** One button for every profile. */
function profileBar() {
  const list = h("div", { class: "row", role: "group", "aria-label": "Profile" });
  const note = h("span", { class: "muted" });
  let key = "";
  const update = () => {
    note.textContent = automatic();
    const next = JSON.stringify([state.active_scene, state.scenes.map((s) => [s.id, s.name])]);
    if (next === key) return;
    key = next;
    list.replaceChildren(...state.scenes.map(({ id, name }) => h("button", { class: id === state.active_scene ? "chip on" : "chip",
      "aria-pressed": id === state.active_scene, onclick: () => id !== state.active_scene && send("select_scene", { id }) }, name)));
  };
  return [h("div", { class: "row profiles" }, h("span", { class: "muted" }, "Profile"), list,
    h("button", { title: "Add and edit profiles", onclick: () => open("profiles") }, "Edit…"), note), update];
}

function profilesPage() {
  const list = h("div", {});
  const note = h("p", { class: "muted" });
  const running = h("datalist", { id: "running" });
  const search = async () => running.replaceChildren(...(await invoke("programs")).map((value) => h("option", { value })));
  search().catch(console.error);
  const card = (scene) => {
    const active = scene.id === state.active_scene;
    const change = (values) => send("change_scene", { id: scene.id, name: scene.name, programs: scene.programs, ...values });
    const name = h("input", { type: "text", class: "name", value: scene.name, maxLength: 40, "aria-label": "Name of the profile",
      onchange: () => { key = ""; change({ name: name.value }); } });
    const program = h("input", { type: "text", list: "running", maxLength: 200, placeholder: "game.exe", "aria-label": `Program for ${scene.name}`,
      onfocus: () => search().catch(console.error), onkeydown: (e) => e.key === "Enter" && add() });
    const add = () => {
      if (!program.value.trim()) return program.focus();
      change({ programs: [...scene.programs, program.value] });
    };
    const remove = h("button", { class: "danger", disabled: active || scene.id === state.return_to,
      title: active ? "Choose another profile first" : "", onclick: () => {
        if (remove.textContent === "Delete?") return send("delete_scene", { id: scene.id });
        remove.textContent = "Delete?";
        setTimeout(() => { remove.textContent = "Delete"; }, 3000);
      } }, "Delete");
    return h("div", { class: active ? "card profile on" : "card profile" },
      h("div", { class: "row" }, name, h("span", { class: "grow" }),
        h("button", { class: active ? "" : "primary", disabled: active, onclick: () => send("select_scene", { id: scene.id }) }, active ? "In use" : "Use"), remove),
      h("p", { class: "hint", style: "margin:14px 0 8px" }, "Use it by itself while one of these programs runs:"),
      h("div", { class: "row" }, scene.programs.map((p) => h("span", { class: "tag" }, p,
        h("button", { title: "Remove", "aria-label": `Remove ${p}`, onclick: () => change({ programs: scene.programs.filter((q) => q !== p) }) }, "×"))),
      program, h("button", { onclick: add }, "Add program")));
  };
  let key = "";
  refresh = () => {
    note.textContent = automatic();
    const next = JSON.stringify([state.scenes.map((s) => [s.id, s.name, s.programs]), state.active_scene, state.return_to]);
    // An unfinished entry is not thrown away, except by the user's own change.
    if (next === key) return;
    key = next;
    list.replaceChildren(...state.scenes.map(card));
  };
  const fresh = h("input", { type: "text", maxLength: 40, placeholder: "Name, such as Gaming", "aria-label": "Name of the new profile", onkeydown: (e) => e.key === "Enter" && create() });
  const create = () => {
    if (!fresh.value.trim()) return fresh.focus();
    send("add_scene", { name: fresh.value });
    fresh.value = "";
  };
  return h("div", { style: "max-width:760px" }, h("h1", {}, "Profiles"),
    h("p", { class: "muted" }, "A profile keeps what all displays show. Changes on the pages of the displays are saved in the profile in use."),
    h("div", { class: "card" }, h("h2", {}, "New profile"),
      h("div", { class: "row" }, fresh, h("button", { class: "primary", onclick: create }, "Create")),
      h("p", { class: "hint" }, "It starts as a copy of what the displays show now, and is used at once.")),
    note, list, running,
    h("p", { class: "hint" }, "To find the name of a game, start it and choose it in the list of running programs. Omni LCD only looks at the names of running programs, every 5 seconds. It does not touch the programs themselves."));
}

// ---- Dashboard ----

const HISTORY = 60; // seconds
const samples = {}; // the last values by sensor: [time, value]
let recorded = 0;

function record() {
  const now = performance.now();
  if (!state.sensors || now - recorded < 900) return;
  recorded = now;
  for (const [name, value] of state.sensors.values) {
    const values = (samples[name] ??= []);
    if (value != null) values.push([now, value]);
    while (values.length && now - values[0][0] > HISTORY * 1000) values.shift();
  }
}

/** A number with a meter and the last minute; `max` returns the end of the scale. */
function tile(name, max) {
  const sensor = SENSORS[name];
  const format = (v) => v.toFixed(sensor.digits ?? 0);
  const number = h("b", {}, "–");
  const unit = h("span", { class: "unit" });
  const total = h("span", { class: "muted" });
  const fill = h("i");
  const area = svg("path", { class: "area" });
  const line = svg("path", { class: "line" });
  const marker = svg("line", { class: "marker", y1: 0, y2: 40 });
  const chart = svg("svg", { viewBox: "0 0 240 40", preserveAspectRatio: "none", class: "spark", role: "img" }, area, line, marker);
  const tip = h("div", { class: "tip" });
  let points = [];
  chart.addEventListener("pointermove", (e) => {
    if (!points.length) return;
    const box = chart.getBoundingClientRect();
    const x = (e.clientX - box.left) / box.width * 240;
    const near = points.reduce((a, b) => (Math.abs(b[0] - x) < Math.abs(a[0] - x) ? b : a));
    marker.setAttribute("x1", near[0]);
    marker.setAttribute("x2", near[0]);
    tip.textContent = `${format(near[2])}${sensor.unit}, ${Math.round((performance.now() - near[3]) / 1000)} s ago`;
    tip.style.left = `${Math.min(75, Math.max(25, near[0] / 2.4))}%`;
    chart.parentElement.classList.add("hover");
  });
  chart.addEventListener("pointerleave", () => chart.parentElement.classList.remove("hover"));
  const element = h("div", { class: "card tile-stat" }, h("div", { class: "label" }, sensor.name),
    h("div", { class: "value" }, number, unit, total), h("div", { class: "meter" }, fill), h("div", { class: "plot" }, chart, tip));
  const update = () => {
    const value = state.sensors?.values.find(([key]) => key === name)?.[1];
    const end = max?.() ?? sensor.max ?? Math.max(100, ...(samples[name] ?? []).map(([, v]) => v));
    number.textContent = value == null ? "N/A" : format(value);
    unit.textContent = value == null ? "" : sensor.unit;
    total.textContent = max?.() && value != null ? ` of ${Math.round(max())} GB` : "";
    fill.style.width = `${Math.min(100, (value ?? 0) / end * 100)}%`;
    const now = performance.now();
    points = (samples[name] ?? []).map(([at, v]) => [240 - (now - at) / HISTORY / 1000 * 240, 38 - Math.min(1, v / end) * 36, v, at]);
    // Nothing is recorded while the page is hidden; such gaps stay empty.
    const runs = [];
    points.forEach((point, i) => {
      if (!i || point[3] - points[i - 1][3] > 3000) runs.push([]);
      runs.at(-1).push(point);
    });
    const path = (run) => "M" + run.map(([x, y]) => `${x.toFixed(1)} ${y.toFixed(1)}`).join("L");
    line.setAttribute("d", runs.map(path).join(""));
    area.setAttribute("d", runs.map((run) => `${path(run)}L${run.at(-1)[0].toFixed(1)} 40L${run[0][0].toFixed(1)} 40Z`).join(""));
    chart.setAttribute("aria-label", `${sensor.name} during the last minute`);
  };
  return [element, update];
}

function dashboardPage() {
  const updates = [];
  const add = ([element, update]) => { updates.push(update); return element; };
  const hardware = () => state.sensors?.hardware ?? {};
  const cards = state.devices.map(({ id }) => {
    const device = () => state.devices.find((d) => d.id === id);
    const d = device();
    const canvas = h("canvas", { class: d.round ? "round" : "" });
    canvases.set(id, canvas);
    const link = h("span", { class: "muted" });
    const media = h("div", { class: "file" });
    const facts = h("div", { class: "muted" });
    const play = h("button", { onclick: () => send(device().playing && !device().paused && !device().guest ? "pause" : "play", { device: id }) });
    updates.push(() => {
      const now = device();
      if (!now) return;
      const [color, text] = linkState(now);
      link.replaceChildren(h("span", { class: `dot ${color}` }), text);
      const { profile, orientation } = now.config;
      const size = ["R90", "R270"].includes(orientation) ? [now.height, now.width] : [now.width, now.height];
      canvas.style.width = `${200 * size[0] / Math.max(...size)}px`;
      canvas.style.height = `${200 * size[1] / Math.max(...size)}px`;
      media.textContent = profile.media ?? (shown(profile).length ? "Sensors only" : "Nothing loaded");
      if (now.guest) media.textContent = `Shown by ${now.guest}`;
      media.title = media.textContent;
      const count = shown(profile).length;
      const sensors = count ? `, ${count} sensor${count > 1 ? "s" : ""}` : "";
      facts.textContent = (!now.playing ? "Stopped" : now.paused ? "Paused" : `Playing, ${rates[id].fps.toFixed(1)} FPS`) + sensors;
      if (now.guest) facts.textContent = `${rates[id].fps.toFixed(1)} FPS. Press Play to take it back.`;
      play.textContent = now.playing && !now.paused && !now.guest ? "Pause" : "Play";
      play.disabled = !now.connected || (!now.guest && !now.playing && !profile.media && !shown(profile).length);
      if (!now.playing && !now.guest) canvas.getContext("2d").clearRect(-999, -999, 1999, 1999);
    });
    return h("div", { class: "card device" }, h("div", { class: "screen" }, canvas),
      h("div", { class: "info" }, h("small", {}, KINDS.find(([k]) => k === d.kind)[1]), h("h3", {}, d.name.replace("Thermaltake ", "")), link, media, facts,
        h("div", { class: "row", style: "margin-top:12px" }, h("button", { class: "primary", onclick: () => open(`device:${id}`) }, "Edit"), play)));
  });
  const cpu = h("span", { class: "muted" });
  const gpu = h("span", { class: "muted" });
  updates.push(() => {
    cpu.textContent = hardware().cpu_name ?? "";
    gpu.textContent = hardware().gpu_name ?? "";
  });
  refresh = () => updates.forEach((update) => update());
  return h("div", {}, h("h1", {}, "Dashboard"), add(profileBar()),
    h("section", {}, cards.length ? h("div", { class: "device-grid" }, cards) : emptyPage()),
    h("section", {}, h("div", { class: "row head" }, h("h2", {}, "Processor"), cpu),
      h("div", { class: "tiles" }, add(tile("cpu_load")), state.cpu_temperature && add(tile("cpu_temperature")), add(tile("coolant_temperature")), add(tile("memory_used", () => hardware().memory_total)))),
    h("section", {}, h("div", { class: "row head" }, h("h2", {}, "Graphics card"), gpu),
      h("div", { class: "tiles" }, add(tile("gpu_temperature")), add(tile("gpu_load")), add(tile("gpu_memory", () => hardware().gpu_memory_total)), add(tile("gpu_power")))));
}

// ---- Other pages ----

function emptyPage() {
  return h("div", { class: "card" }, h("h3", {}, "No supported display found"),
    h("p", { class: "muted" }, "Omni LCD supports the Thermaltake displays with the USB IDs 264A:233C and 264A:233D."),
    h("div", { class: "row" }, h("button", { onclick: () => send("rescan") }, "Search again"),
      h("button", { onclick: () => open("request") }, "My display is missing")));
}

/** Without unknown values, so that the report stays short. */
const known = (value) => {
  if (Array.isArray(value)) return value.map(known);
  if (value === null || typeof value !== "object") return value;
  const entries = Object.entries(value).map(([k, v]) => [k, known(v)]).filter(([, v]) => v !== null && v !== "" && !(typeof v === "object" && !Object.keys(v).length));
  return Object.fromEntries(entries);
};

/** Collects the data of a display without support. Only the user can send them. */
function requestPage() {
  const text = (label, placeholder = "") => h("input", { type: "text", maxLength: 120, placeholder, "aria-label": label, oninput: show });
  const number = (label) => h("input", { type: "number", min: 1, max: 9999, "aria-label": label, oninput: show });
  const select = (label, options) => h("select", { "aria-label": label, onchange: show }, options.map(([value, name]) => h("option", { value }, name)));
  const name = text("Product and model", "Name on the box or the shop page");
  const brand = text("Brand");
  const category = select("Where it sits", []);
  const [width, height] = [number("Width"), number("Height")];
  const shape = select("Shape", [["", "I do not know"], ["circle", "Round"], ["rectangle", "Rectangular"]]);
  const program = text("Official program", "Name and version");
  const testing = h("input", { type: "checkbox" });
  const list = h("div", {}, h("p", { class: "muted" }, "Looking for devices…"));
  const preview = h("pre", {});
  const result = h("p", { class: "hint", role: "status" });
  let device = null;

  const report = () => known({ ...device, id: `${brand.value.trim().toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "brand"}-${device.usb.product_id.toLowerCase()}`,
    name: name.value.trim(), brand: brand.value.trim(), category: category.value,
    screen: { width: Number(width.value) || null, height: Number(height.value) || null, shape: shape.value }, official_software: program.value.trim() });
  function show() {
    const ready = device && name.value.trim();
    preview.textContent = device ? JSON.stringify(report(), null, 2) : "Choose the device first.";
    openForm.disabled = !ready;
    copy.disabled = !device;
  }
  const openForm = h("button", { class: "primary", onclick: async () => {
    const size = width.value && height.value ? `${width.value}x${height.value}` : "";
    const form = shape.value && shape.selectedOptions[0].textContent.toLowerCase();
    const data = JSON.stringify(report());
    try {
      const complete = await invoke("request_display", { answers: {
        product: name.value.trim(), usb: `${device.usb.vendor_id}:${device.usb.product_id}`, report: data,
        screen: [size, form].filter(Boolean).join(", "), program: program.value.trim(), testing: testing.checked } });
      if (!complete) await navigator.clipboard.writeText(data);
      result.textContent = complete ? "The form is open in your browser. Check it and send it there."
        : "The form is open in your browser. The data were too long for it and are copied: paste them into “Data entry”.";
    } catch (e) {
      showError(String(e));
    }
  } }, "Open the request on GitHub");
  const copy = h("button", { onclick: async () => {
    await navigator.clipboard.writeText(preview.textContent);
    result.textContent = "Copied.";
  } }, "Copy the data");

  const search = async () => {
    try {
      const { devices, categories } = await invoke("unlisted");
      if (!category.options.length) category.append(...categories.map(([value, title]) => h("option", { value, selected: value === "other" }, title)));
      device = null;
      list.replaceChildren(...devices.map((d) => h("label", { class: "check" },
        h("input", { type: "radio", name: "candidate", onchange: () => { device = d; show(); } }),
        h("span", {}, d.name || "Device without a name", h("span", { class: "muted" }, ` ${d.usb.vendor_id}:${d.usb.product_id}${d.usb.manufacturer ? `, ${d.usb.manufacturer}` : ""}`)))));
      if (!devices.length) list.append(h("p", { class: "muted" }, "No device was found that could be a display."));
      show();
    } catch (e) {
      list.replaceChildren(h("p", { class: "problem" }, String(e)));
    }
  };
  show();
  search();
  const row = (label, ...fields) => [h("span", {}, label), h("div", { class: "row" }, fields)];
  return h("div", { style: "max-width:760px" }, h("h1", {}, "Add a display"),
    h("p", { class: "muted" }, "Every display speaks its own language, so a new one has to be added by hand. Describe yours here. Nothing is sent to the display."),
    h("div", { class: "card" }, h("h2", {}, "1. Which one is your display?"), list,
      h("div", { class: "row", style: "margin-top:12px" }, h("button", { onclick: search }, "Search again"),
        h("button", { onclick: () => send("open_link", { link: "guide" }) }, "It is not in the list")),
      h("p", { class: "hint" }, "The list also contains keyboards, headsets and lights. Not sure? With the computer off, disconnect the display's USB cable and see which entry is gone.")),
    h("div", { class: "card" }, h("h2", {}, "2. What do you know about it?"),
      h("div", { class: "grid", style: "grid-template-columns:190px 1fr" },
        row("Product and model", name), row("Brand", brand), row("Where it sits", category),
        row("Resolution", width, h("span", { class: "muted" }, "×"), height), row("Shape", shape), row("Official program", program)),
      h("label", { class: "check" }, testing, "I can test new versions on my display"),
      h("p", { class: "hint" }, "Leave a field empty if you are not sure.")),
    h("div", { class: "card" }, h("h2", {}, "3. Check and send"), preview,
      h("div", { class: "row", style: "margin-top:12px" }, openForm, copy), result,
      h("p", { class: "hint" }, "Nothing leaves this computer until you send the form in your browser. You need a free GitHub account, and requests can be read by others.")));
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
      check("Launch with Windows", () => state.autostart, (v) => send("autostart", { enabled: v })),
      check("Open this window when Omni LCD starts (otherwise it stays next to the clock)", () => state.settings.open_panel, (v) => change("open_panel", v)),
      check("Look for new versions once a day", () => state.settings.check_updates, (v) => change("check_updates", v)),
      h("p", { class: "hint" }, "Omni LCD asks GitHub for the list of versions. Nothing is installed until you press Update now.")),
    h("div", { class: "card" }, h("h2", {}, "Displays"),
      check("Reconnect displays automatically", () => state.settings.auto_reconnect, (v) => change("auto_reconnect", v)),
      h("div", { class: "grid", style: "grid-template-columns:220px 1fr" },
        number("FPS limit for new displays", "default_fps", 1, 60, "FPS"),
        number("Animation cache per display", "cache_mb", 0, 256, "MB"),
        h("span", {}, "Log level"), h("div", {}, level)),
      h("p", { class: "hint" }, "Animations that do not fit in the cache are decoded again on every pass, which uses more CPU.")),
    programsCard(syncs),
    h("button", { onclick: () => send("settings", { settings: {} }) }, "Restore default settings"),
    h("p", { class: "hint" }, "Profiles and programs are kept."));
}

/** Access for other programs on this computer. */
function programsCard(syncs) {
  const field = (label, props) => { const input = h("input", { "aria-label": label, ...props }); return [input, h("span", {}, label), h("div", {}, input)]; };
  const enabled = h("input", { type: "checkbox", onchange: () => send("api", { enabled: enabled.checked, port: state.api.port }) });
  const port = h("input", { type: "number", min: 1024, max: 65535, "aria-label": "Port", onchange: () => {
    send("api", { enabled: state.api.enabled, port: Math.round(Math.min(65535, Math.max(1024, Number(port.value) || 47632))) });
  } });
  const list = h("div", { class: "programs" });
  const details = h("div", {});
  let key = "";
  syncs.push(() => {
    enabled.checked = state.api.enabled;
    if (document.activeElement !== port) port.value = state.api.port;
    details.style.display = state.api.enabled || state.api.apps.length ? "" : "none";
    const next = JSON.stringify([state.api.apps, state.devices.map((d) => d.id)]);
    if (next === key) return;
    key = next;
    const names = (app) => app.devices.map((id) => state.devices.find((d) => d.id === id)?.name.replace("Thermaltake ", "") ?? "a missing display").join(", ");
    list.replaceChildren(...state.api.apps.map((app) => h("div", { class: "row program" },
      h("div", { class: "grow" }, h("b", {}, app.name), h("div", { class: "hint" }, `${names(app)}${app.origin ? `, page ${app.origin}` : ""}`)),
      h("button", { class: "danger", onclick: () => send("remove_app", { id: app.id }) }, "Remove access"))));
  });

  const [name, ...nameRow] = field("Name", { type: "text", maxLength: 60, placeholder: "My program" });
  const [origin, ...originRow] = field("Web page (optional)", { type: "text", placeholder: "http://localhost:5173" });
  const boxes = state.devices.map((d) => [d.id, h("input", { type: "checkbox", checked: true }), d.name.replace("Thermaltake ", "")]);
  const result = h("div", { role: "status" });
  const add = async () => {
    try {
      const devices = boxes.filter(([, box]) => box.checked).map(([id]) => id);
      const token = await invoke("add_app", { app: { name: name.value, origin: origin.value || null, devices, max_priority: 50 } });
      const text = h("input", { type: "text", readOnly: true, value: token, "aria-label": "Token", onfocus: () => text.select() });
      const copy = h("button", { onclick: async () => { await navigator.clipboard.writeText(token); copy.textContent = "Copied"; } }, "Copy");
      result.replaceChildren(h("p", {}, "Give this token to the program now. It is not shown again."), h("div", { class: "row" }, text, copy));
      name.value = origin.value = "";
      load();
    } catch (e) {
      result.replaceChildren(h("p", { class: "problem" }, String(e)));
    }
  };
  details.append(h("div", { class: "grid", style: "grid-template-columns:220px 1fr" }, h("span", {}, "Port"), h("div", {}, port)), list,
    h("h3", { style: "margin-top:16px" }, "Allow a program"),
    h("div", { class: "grid", style: "grid-template-columns:220px 1fr" }, nameRow, originRow,
      h("span", {}, "Displays"), h("div", { class: "row" }, boxes.map(([, box, text]) => h("label", { class: "check" }, box, text)))),
    h("button", { style: "margin-top:12px", onclick: add }, "Create token"), result);
  return h("div", { class: "card" }, h("h2", {}, "Other programs"),
    h("label", { class: "check" }, enabled, "Let programs on this computer show pictures on the displays"),
    h("p", { class: "hint" }, "Every program needs its own token. It only gets the displays for a limited time; your profile returns by itself."), details);
}

function diagnosticsPage() {
  const usage = h("p", { class: "muted" });
  const text = h("pre", {}, "Loading…");
  const load = async () => {
    text.textContent = await invoke("diagnostics");
  };
  load();
  refresh = () => { usage.textContent = `Memory ${(state.memory / 1e6).toFixed(1)} MB, CPU ${state.cpu.toFixed(1)}% of one core (without this window)`; };
  return h("div", {}, h("h1", {}, "Diagnostics"), usage,
    h("div", { class: "row" }, h("button", { onclick: load }, "Refresh"),
      h("button", { onclick: () => send("rescan") }, "Search for displays"),
      h("button", { onclick: () => save("omni-lcd-diagnostics.txt", text.textContent) }, "Save report")),
    h("p", { class: "hint" }, "The report stays on this computer. It contains no media names or serial numbers."), text);
}

function aboutPage() {
  const news = h("span", { class: "muted" });
  const button = h("button", {});
  refresh = () => {
    const { text, action } = updateState();
    news.textContent = text;
    button.hidden = !action;
    if (action) [button.textContent, button.onclick] = action;
  };
  return h("div", { style: "max-width:640px" }, h("h1", {}, "Omni LCD Controller"),
    h("p", { class: "muted" }, `Version ${state.version}`),
    h("div", { class: "row" }, button, news,
      h("button", { onclick: () => send("open_link", { link: "releases" }) }, "All versions")),
    h("p", {}, "A lightweight, open-source controller for the small LCD screens of PC coolers and cases."),
    h("div", { class: "card" }, h("h2", {}, "Support"),
      h("p", {}, "Omni LCD is completely free and open source. If it saved you from frustrating manufacturer software, consider buying me a coffee."),
      h("div", { class: "row" },
        h("button", { class: "primary", title: "https://ko-fi.com/skirov", onclick: () => send("open_link", { link: "donate" }) }, "Buy me a coffee"),
        h("button", { title: "https://github.com/spasimirkirov/omni-lcd-controller", onclick: () => send("open_link", { link: "source" }) }, "Source code"))),
    h("div", { class: "card" }, h("h2", {}, "License"), "MIT License. See LICENSE and THIRD_PARTY_NOTICES.md for details."),
    h("div", { class: "card" }, h("h2", {}, "Disclaimer"),
      "Omni LCD Controller is an independent, unofficial open-source project. It is not affiliated with, endorsed by, or sponsored by Thermaltake. Thermaltake and related product names belong to their respective owners."));
}

const PAGES = { dashboard: dashboardPage, profiles: profilesPage, request: requestPage, settings: settingsPage, diagnostics: diagnosticsPage, about: aboutPage };
window.openPage = open; // called by the tray menu
addEventListener("contextmenu", (e) => { if (!e.target.closest("input, pre")) e.preventDefault(); });
repeat(load, 500);
repeat(loadPictures, 50);
