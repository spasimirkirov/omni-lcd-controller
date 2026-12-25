// The page in the TTPal window. No frameworks and no external resources.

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
let drafts = {}; // unsaved configurations by device ID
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
  if (devices.length && drafts[device?.id]) send("draft", { device: device.id, config: drafts[device.id] });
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
  dropTarget = null;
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

let bannerKey = "";
function banners() {
  const list = [];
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
  gpu_temperature: { name: "GPU temperature", label: "GPU", unit: "°C", max: 100 },
  gpu_load: { name: "GPU load", label: "GPU", unit: "%", max: 100 },
  gpu_memory: { name: "GPU memory", label: "VRAM", unit: " GB", digits: 1 },
  gpu_power: { name: "GPU power", label: "GPU", unit: " W" },
  memory_used: { name: "Memory", label: "RAM", unit: " GB", digits: 1 },
};
const NEW_TEXT = { text: "", sensor: null, show_unit: true, decimals: 0, x: 0.5, y: 0.5, align: "center", size: 40,
  color: [255, 255, 255], bold: true, outline: true, shadow: false, background: [0, 0, 0], background_opacity: 0 };
let tab = "media";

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
      send("draft", { device: id });
    } else {
      drafts[id] = next;
      // Dragging produces many changes; the preview gets the latest one.
      timer ??= setTimeout(() => {
        timer = null;
        if (drafts[id]) send("draft", { device: id, config: drafts[id] });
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
  const canvas = h("canvas", { class: device().round ? "round" : "", title: "Drag to move the picture, use the mouse wheel to zoom" });
  const manual = (p) => p.transform.scaling.manual ?? { scale: 1, x: 0, y: 0 };
  const crop = (change) => edit((p) => { p.transform.scaling = { manual: change(manual(p)) }; });
  const zoomTo = (m, scale) => {
    const next = Math.min(20, Math.max(0.05, scale));
    return { scale: next, x: m.x * next / m.scale, y: m.y * next / m.scale };
  };
  let grabbed = -1; // the text being dragged, or -1 for the picture
  canvas.onpointerdown = (e) => {
    canvas.setPointerCapture(e.pointerId);
    grabbed = textAt(e.offsetX / canvas.clientWidth, e.offsetY / canvas.clientHeight);
    if (grabbed >= 0) selectText(grabbed);
  };
  canvas.onpointermove = (e) => {
    if (!canvas.hasPointerCapture(e.pointerId)) return;
    if (grabbed >= 0) {
      const clamp = (v) => Math.round(Math.min(1, Math.max(0, v)) * 1000) / 1000;
      edit((p) => {
        const o = p.overlays[grabbed];
        if (!o) return;
        o.x = clamp(o.x + e.movementX / canvas.clientWidth);
        o.y = clamp(o.y + e.movementY / canvas.clientHeight);
      });
      return;
    }
    if (!config().profile.media) return;
    const factor = canvas.width / canvas.clientWidth;
    crop((m) => ({ ...m, x: m.x + e.movementX * factor, y: m.y + e.movementY * factor }));
  };
  canvas.addEventListener("wheel", (e) => {
    e.preventDefault();
    if (config().profile.media) crop((m) => zoomTo(m, m.scale * Math.exp(-e.deltaY / 800)));
  }, { passive: false });

  const link = h("span");
  canvases.set(id, canvas);
  const status = h("div", { class: "status" });
  const problems = h("div", { class: "error" });
  const play = h("button", { onclick: () => send(device().playing && !device().paused && !device().guest ? "pause" : "play", { device: id }) });
  const stop = h("button", { title: "The display returns to its own screen", onclick: () => send("stop", { device: id }) }, "Stop");
  const apply = h("button", { class: "primary", onclick: () => send("apply", { device: id, config: config() }) }, "Apply and save");
  const discard = h("button", { onclick: () => { delete drafts[id]; send("draft", { device: id }); refresh(); } }, "Discard changes");

  // Texts and sensor values.
  let active = 0;
  const visible = () => {
    const d = device();
    return ["R90", "R270"].includes(config().orientation) ? [d.height, d.width] : [d.width, d.height];
  };
  const pen = document.createElement("canvas").getContext("2d");
  /** Finds the topmost text at a point given as fractions of the display. */
  const textAt = (x, y) => config().profile.overlays.findLastIndex((o) => {
    const [width, height] = visible();
    pen.font = `${o.bold ? 700 : 400} ${o.size}px "Segoe UI"`;
    // The value is not known here, so a typical one stands in for it.
    const sample = o.sensor ? `00${o.decimals ? ".0" : ""}${o.show_unit ? SENSORS[o.sensor].unit : ""}` : "";
    const span = Math.max(24, pen.measureText(`${o.text} ${sample}`).width) / width;
    const left = o.x - { left: 0, center: span / 2, right: span }[o.align];
    return x >= left && x <= left + span && Math.abs(y - o.y) <= Math.max(12, o.size * 0.7) / height;
  });
  const current = (p) => p.overlays[active] ?? NEW_TEXT;
  const change = (set) => (p, ...rest) => { if (p.overlays[active]) set(p.overlays[active], ...rest); };
  const chips = h("div", { class: "row chips" });
  const selectText = (index) => { active = index; showTab("text"); refresh(); };
  const addText = (sensor) => edit((p) => {
    const count = p.overlays.length;
    p.overlays.push({ ...structuredClone(NEW_TEXT), sensor, text: sensor ? SENSORS[sensor].label : "Text",
      size: Math.round(Math.min(...visible()) / (visible()[1] < 200 ? 4 : 9)), y: [0.5, 0.2, 0.8, 0.35, 0.65][count % 5] });
    active = count;
  });
  const adders = h("select", { "aria-label": "Add text or sensor", onchange: () => { addText(adders.value === "text" ? null : adders.value); adders.value = ""; } },
    h("option", { value: "" }, "Add…"), h("option", { value: "text" }, "Own text"),
    Object.entries(SENSORS).map(([key, { name }]) => h("option", { value: key }, name)));
  const field = h("input", { type: "text", maxLength: 80, "aria-label": "Text", oninput: () => edit(change((o) => { o.text = field.value; })) });
  syncs.push(() => { if (document.activeElement !== field) field.value = current(config().profile).text; });
  const sensor = h("select", { "aria-label": "Value", onchange: () => edit(change((o) => { o.sensor = sensor.value || null; })) },
    h("option", { value: "" }, "No value"), Object.entries(SENSORS).map(([key, { name }]) => h("option", { value: key }, name)));
  syncs.push(() => { sensor.value = current(config().profile).sensor ?? ""; });
  const color = (label, get, set) => {
    const input = h("input", { type: "color", "aria-label": label, oninput: () => edit((p) => set(p, [1, 3, 5].map((i) => parseInt(input.value.slice(i, i + 2), 16)))) });
    syncs.push(() => { input.value = "#" + get(config().profile).map((v) => v.toString(16).padStart(2, "0")).join(""); });
    return input;
  };
  const percent = (v) => `${Math.round(v * 100)}%`;
  const editor = h("div", {},
    h("div", { class: "grid" },
      h("span", {}, "Text"), field, h("span", {}, "Value"), sensor,
      slider("Size", { min: 8, max: 200 }, (v) => `${v} px`, (p) => current(p).size, change((o, v) => { o.size = v; })),
      slider("Left to right", { min: 0, max: 1, step: 0.005 }, percent, (p) => current(p).x, change((o, v) => { o.x = v; })),
      slider("Top to bottom", { min: 0, max: 1, step: 0.005 }, percent, (p) => current(p).y, change((o, v) => { o.y = v; })),
      h("span", {}, "Aligned"), h("div", {}, segments([["left", "Left"], ["center", "Center"], ["right", "Right"]], (p) => current(p).align, (p, _, v) => change((o) => { o.align = v; })(p))),
      h("span", {}, "Color"), h("div", { class: "row" }, color("Text color", (p) => current(p).color, change((o, v) => { o.color = v; })),
        check("Bold", (p) => current(p).bold, change((o, v) => { o.bold = v; })),
        check("Outline", (p) => current(p).outline, change((o, v) => { o.outline = v; })),
        check("Shadow", (p) => current(p).shadow, change((o, v) => { o.shadow = v; }))),
      h("span", {}, "Number"), h("div", { class: "row" },
        segments([[0, "50"], [1, "50.0"]], (p) => current(p).decimals, (p, _, v) => change((o) => { o.decimals = v; })(p)),
        check("Show unit", (p) => current(p).show_unit, change((o, v) => { o.show_unit = v; }))),
      h("span", {}, "Box color"), h("div", {}, color("Box color", (p) => current(p).background, change((o, v) => { o.background = v; }))),
      slider("Box opacity", { min: 0, max: 100 }, (v) => `${v}%`, (p) => current(p).background_opacity, change((o, v) => { o.background_opacity = v; }))),
    h("div", { class: "row", style: "margin-top:12px" },
      h("button", { onclick: () => edit((p) => { p.overlays.push(structuredClone(current(p))); active = p.overlays.length - 1; p.overlays[active].y = Math.min(1, p.overlays[active].y + 0.12); }) }, "Duplicate"),
      h("button", { class: "danger", onclick: () => edit((p) => { p.overlays.splice(active, 1); active = Math.max(0, active - 1); }) }, "Remove")));
  syncs.push(() => {
    const { overlays } = config().profile;
    active = Math.min(active, Math.max(0, overlays.length - 1));
    editor.style.display = overlays.length ? "" : "none";
    chips.replaceChildren(...overlays.map((o, i) => h("button", { class: i === active ? "chip on" : "chip", onclick: () => selectText(i) },
      [o.text, o.sensor && `(${SENSORS[o.sensor].name})`].filter(Boolean).join(" ") || "Empty")));
  });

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

  // The page reads profile files itself; the media name must exist in the library.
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
    ["media", "Media", h("div", {},
      h("div", { class: "row" }, h("button", { class: "primary", onclick: () => picker.click() }, "Add files…"), remove, picker,
        h("span", { class: "grow" }),
        h("button", { onclick: () => importer.click() }, "Import profile…"), importer,
        h("button", { onclick: () => save("ttpal-profile.json", JSON.stringify(config().profile, null, 2)) }, "Export")),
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
    ["text", "Text and sensors", h("div", {}, h("div", { class: "row" }, adders, chips), editor,
      h("p", { class: "hint" }, "Drag a text in the preview to move it. CPU temperature is not offered, because Windows only provides it through a kernel driver, which TTPal does not install."))],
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
    const draft = drafts[id];
    const [color, text] = linkState(d);
    link.replaceChildren(h("span", { class: `dot ${color}` }), text);
    canvas.classList.toggle("draft", !!draft);
    const size = visible();
    canvas.style.width = `${308 * size[0] / Math.max(...size)}px`;
    canvas.style.height = `${308 * size[1] / Math.max(...size)}px`;
    status.className = `status ${draft ? "draft" : "muted"}`;
    status.textContent = draft ? "Preview only, not on the display yet"
      : d.guest ? `Shown by ${d.guest}. Press Play to take the display back.`
      : !d.playing ? "Stopped" : d.paused ? "Paused" : `On the display, ${rates[id].fps.toFixed(1)} FPS`;
    problems.textContent = [...d.errors, ...(draft && state.preview_error ? [state.preview_error] : [])].join(" ");
    play.textContent = d.playing && !d.paused && !d.guest ? "Pause" : "Play";
    play.disabled = !d.connected || (!d.guest && !d.playing && !d.config.profile.media && !d.config.profile.overlays.length);
    stop.disabled = !d.playing && !d.guest;
    apply.disabled = discard.disabled = !draft;
    const profile = config().profile;
    if ((!profile.media && !profile.overlays.length) || (!draft && !d.playing)) {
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
      media.textContent = profile.media ?? (profile.overlays.length ? "Text and sensors only" : "Nothing loaded");
      if (now.guest) media.textContent = `Shown by ${now.guest}`;
      media.title = media.textContent;
      const sensors = profile.overlays.length ? `, ${profile.overlays.length} text${profile.overlays.length > 1 ? "s" : ""}` : "";
      facts.textContent = (!now.playing ? "Stopped" : now.paused ? "Paused" : `Playing, ${rates[id].fps.toFixed(1)} FPS`) + sensors;
      if (now.guest) facts.textContent = `${rates[id].fps.toFixed(1)} FPS. Press Play to take it back.`;
      play.textContent = now.playing && !now.paused && !now.guest ? "Pause" : "Play";
      play.disabled = !now.connected || (!now.guest && !now.playing && !profile.media && !profile.overlays.length);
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
  return h("div", {}, h("h1", {}, "Dashboard"),
    h("section", {}, cards.length ? h("div", { class: "device-grid" }, cards) : emptyPage()),
    h("section", {}, h("div", { class: "row head" }, h("h2", {}, "Processor"), cpu),
      h("div", { class: "tiles" }, add(tile("cpu_load")), add(tile("coolant_temperature")), add(tile("memory_used", () => hardware().memory_total)))),
    h("section", {}, h("div", { class: "row head" }, h("h2", {}, "Graphics card"), gpu),
      h("div", { class: "tiles" }, add(tile("gpu_temperature")), add(tile("gpu_load")), add(tile("gpu_memory", () => hardware().gpu_memory_total)), add(tile("gpu_power")))));
}

// ---- Other pages ----

function emptyPage() {
  return h("div", { class: "card" }, h("h3", {}, "No supported display found"),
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
      check("Open this window when TTPal is started by hand", () => state.settings.open_panel, (v) => change("open_panel", v))),
    h("div", { class: "card" }, h("h2", {}, "Displays"),
      check("Reconnect displays automatically", () => state.settings.auto_reconnect, (v) => change("auto_reconnect", v)),
      h("div", { class: "grid", style: "grid-template-columns:220px 1fr" },
        number("FPS limit for new displays", "default_fps", 1, 60, "FPS"),
        number("Animation cache per display", "cache_mb", 0, 256, "MB"),
        h("span", {}, "Log level"), h("div", {}, level)),
      h("p", { class: "hint" }, "Animations that do not fit in the cache are decoded again on every pass, which uses more CPU.")),
    programsCard(syncs),
    h("button", { onclick: () => send("settings", { settings: {} }) }, "Restore default settings"),
    h("p", { class: "hint" }, "Display profiles and programs are kept."));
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
      h("button", { onclick: () => save("ttpal-diagnostics.txt", text.textContent) }, "Save report")),
    h("p", { class: "hint" }, "The report stays on this computer. It contains no media names or serial numbers."), text);
}

function aboutPage() {
  return h("div", { style: "max-width:640px" }, h("h1", {}, "TTPal"),
    h("p", { class: "muted" }, `Version ${state.version}`),
    h("p", {}, "A lightweight, open-source LCD controller for Thermaltake devices."),
    h("div", { class: "card" }, h("h2", {}, "Support"),
      h("p", {}, "TTPal is completely free and open source. If it saved you from frustrating manufacturer software, consider buying me a coffee."),
      h("div", { class: "row" },
        h("button", { class: "primary", title: "https://ko-fi.com/skirov", onclick: () => send("open_link", { link: "donate" }) }, "Buy me a coffee"),
        h("button", { title: "https://github.com/spasimirkirov/ttpal", onclick: () => send("open_link", { link: "source" }) }, "Source code"))),
    h("div", { class: "card" }, h("h2", {}, "License"), "MIT License. See LICENSE and THIRD_PARTY_NOTICES.md for details."),
    h("div", { class: "card" }, h("h2", {}, "Disclaimer"),
      "TTPal is an independent, unofficial open-source project. It is not affiliated with, endorsed by, or sponsored by Thermaltake. Thermaltake and related product names belong to their respective owners."));
}

const PAGES = { dashboard: dashboardPage, settings: settingsPage, diagnostics: diagnosticsPage, about: aboutPage };
window.openPage = open; // called by the tray menu
addEventListener("contextmenu", (e) => { if (!e.target.closest("input, pre")) e.preventDefault(); });
repeat(load, 500);
repeat(loadPictures, 50);
