"use strict";
const compiled = new WebAssembly.Module(
  Uint8Array.from(atob("WASM_BASE64"), (c) => c.charCodeAt(0)),
);
wasm_bindgen.initSync({ module: compiled });
const $ = (id) => document.getElementById(id);
const names = ["Kick", "Snare", "Closed hat", "Open hat", "Clap", "Low tom"];
const colors = [
  "#c4fa77",
  "#ff9478",
  "#76d9fe",
  "#bb9bff",
  "#ffcd66",
  "#f598cd",
];
const list = Array.from({ length: 16 }, (_, i) => i);
const fresh = () => ({
  version: 1,
  bpm: 120,
  swing: 0,
  tracks: names.map(() => ({
    steps: Array(16).fill(0),
    level: 80,
    tune: 0,
    decay: 50,
    mute: false,
    solo: false,
  })),
});
let song = fresh(),
  selected = 0,
  saved = JSON.stringify(song);
const undo = [],
  redo = [];
function remember(before) {
  if (before !== JSON.stringify(song)) {
    undo.push(before);
    if (undo.length > 100) undo.shift();
    redo.length = 0;
  }
  $("undo").disabled = !undo.length;
  $("redo").disabled = !redo.length;
}
function edit(change) {
  const before = JSON.stringify(song);
  change();
  remember(before);
  refresh();
}
function historyMove(from, to) {
  if (!from.length) return;
  to.push(JSON.stringify(song));
  song = JSON.parse(from.pop());
  remember(JSON.stringify(song));
  refresh();
}
function valid(data) {
  const int = (n, min, max) => Number.isInteger(n) && n >= min && n <= max;
  return (
    data?.version === 1 &&
    int(data.bpm, 40, 240) &&
    int(data.swing, 0, 75) &&
    Array.isArray(data.tracks) &&
    data.tracks.length === 6 &&
    data.tracks.every(
      (t) =>
        int(t?.level, 0, 100) &&
        int(t.tune, -12, 12) &&
        int(t.decay, 1, 100) &&
        typeof t.mute === "boolean" &&
        typeof t.solo === "boolean" &&
        Array.isArray(t.steps) &&
        t.steps.length === 16 &&
        t.steps.every((v) => int(v, 0, 100)),
    )
  );
}

const audible = (t) =>
  !t.mute && (t.solo || !song.tracks.some((row) => row.solo));
function trackData() {
  const rows = song.tracks.flatMap((t) => [
    audible(t) ? t.level : 0,
    t.tune,
    t.decay,
    ...t.steps,
  ]);
  return new Uint8Array(rows);
}
let audio,
  source,
  offset = 0,
  origin = 0,
  frame,
  last = -1;
function activate() {
  audio ??= new AudioContext();
  audio
    .resume()
    .catch(() => message("Audio unavailable. Check browser permissions."));
}
function sound(samples) {
  activate();
  const node = audio.createBufferSource();
  node.buffer = audio.createBuffer(1, samples.length, 48000);
  node.buffer.copyToChannel(samples, 0);
  node.connect(audio.destination);
  return node;
}
function position() {
  if (!source) return offset;
  return ((audio.currentTime - origin) / source.buffer.duration) % 1;
}
// Coalesce slider changes while a render is in flight.
const url = URL.createObjectURL(
  new Blob([$("bindings").textContent, "\n", $("render").textContent], {
    type: "text/javascript",
  }),
);
const worker = new Worker(url);
URL.revokeObjectURL(url);
worker.postMessage({ module: compiled });
let playing = false,
  busy = false,
  dirty = false,
  currentSwing = 0;
function requestBar() {
  if (busy) {
    dirty = true;
    return;
  }
  busy = true;
  dirty = false;
  worker.postMessage({ bpm: song.bpm, swing: song.swing, rows: trackData() });
}
function start() {
  activate();
  playing = true;
  $("play").setAttribute("aria-label", "Pause");
  requestBar();
}
worker.onerror = () => {
  stop();
  message("Cannot start audio rendering. Check browser worker permissions.");
};
worker.onmessage = ({ data }) => {
  busy = false;
  if (!playing) return;
  if (dirty) requestBar();
  currentSwing = data.swing;
  const next = sound(data.samples);
  const phase = position();
  source?.stop();
  source = next;
  source.loop = true;
  origin = audio.currentTime - phase * source.buffer.duration;
  source.start(0, phase * source.buffer.duration);

  cancelAnimationFrame(frame);
  tick();
};
function tick() {
  const step = position() * 16;
  const pair = Math.floor(step / 2) * 2;
  const index = pair + Number(step - pair >= 1 + currentSwing / 100);
  if (last !== index) {
    document
      .querySelectorAll(".current")
      .forEach((el) => el.classList.remove("current"));
    document
      .querySelectorAll('[data-step="' + index + '"]')
      .forEach((el) => el.classList.add("current"));
    $("clock").innerHTML =
      "0" +
      (Math.floor(index / 4) + 1) +
      "<span> . </span>0" +
      ((index % 4) + 1);
    last = index;
  }
  if (source) frame = requestAnimationFrame(tick);
}
function stop(pause = false) {
  offset = pause ? position() : 0;
  source?.stop();
  source = null;
  cancelAnimationFrame(frame);
  playing = false;
  $("play").setAttribute("aria-label", "Play");
  tick();
  if (!pause) {
    document
      .querySelectorAll(".current")
      .forEach((el) => el.classList.remove("current"));
    last = -1;
  }
}
function preview() {
  const t = song.tracks[selected];
  return wasm_bindgen.preview(selected, t.tune, t.decay);
}
function drawWave() {
  const ctx = document.querySelector("canvas").getContext("2d");
  const wave = preview();
  ctx.clearRect(0, 0, 420, 76);
  ctx.fillStyle = colors[selected];
  for (let i = 0; i < 420; i++) {
    const chunk = wave.subarray(
      (i * wave.length) / 420,
      ((i + 1) * wave.length) / 420,
    );
    const top = Math.max(...chunk),
      bottom = Math.min(...chunk);
    ctx.fillRect(i, 38 - 36 * top, 1, 1 + 36 * (top - bottom));
  }
}
function grid(parent) {
  const g = document.createElement("div");
  g.className = "grid";
  parent.append(g);
  return g;
}
const ruler = grid($("ruler"));
list.forEach((i) => {
  const n = document.createElement("b");
  n.dataset.step = i;
  n.textContent = String(i + 1).padStart(2, "0");
  ruler.append(n);
});
function slider(input, apply) {
  let before;
  input.oninput = () => {
    before ??= JSON.stringify(song);
    apply(+input.value);
    refresh();
  };
  input.onchange = () => {
    if (before) remember(before);
    before = null;
  };
}
const rows = names.map((name, i) => {
  const row = document.createElement("div");
  row.className = "line";
  row.style.setProperty("--accent", colors[i]);
  row.innerHTML =
    '<div class="lane"><button class="name">' +
    name +
    '</button><input type="range" aria-label="' +
    name +
    ' volume"><button class="switch">M</button><button class="switch">S</button></div>';
  $("lanes").append(row);
  const [button, level, mute, solo] = row.firstChild.children;
  button.title = "Select and audition " + name;
  button.onclick = () => {
    selected = i;
    paint();
    sound(preview()).start();
  };
  slider(level, (v) => (song.tracks[i].level = v));
  for (const [el, key] of [
    [mute, "mute"],
    [solo, "solo"],
  ]) {
    el.title = key + " " + name;
    el.setAttribute("aria-label", el.title);
    el.onclick = () => edit(() => (song.tracks[i][key] = !song.tracks[i][key]));
  }
  const g = grid(row);
  const pads = list.map((j) => {
    const pad = document.createElement("button");
    pad.className = "pad";
    pad.dataset.step = j;
    pad.setAttribute("aria-label", name + " step " + (j + 1));
    pad.onclick = () =>
      edit(() => {
        selected = i;
        const steps = song.tracks[i].steps;
        steps[j] = steps[j] ? 0 : 85;
      });
    g.append(pad);
    return pad;
  });
  return { row, button, level, mute, solo, pads };
});
const bars = list.map((i) => {
  const bar = document.createElement("button");
  bar.className = "velocity";
  bar.innerHTML = "<i></i>";
  bar.setAttribute("role", "slider");
  bar.setAttribute("aria-label", "Step " + (i + 1) + " velocity");
  $("bars").append(bar);
  let before;
  function move(e) {
    const rect = bar.getBoundingClientRect();
    song.tracks[selected].steps[i] = Math.max(
      0,
      Math.min(
        100,
        Math.round(((rect.bottom - e.clientY) * 100) / rect.height),
      ),
    );
    refresh();
  }
  bar.onpointerdown = (e) => {
    bar.setPointerCapture(e.pointerId);
    before = JSON.stringify(song);
    move(e);
  };
  bar.onpointermove = (e) => {
    if (bar.hasPointerCapture(e.pointerId)) move(e);
  };
  bar.onlostpointercapture = () => remember(before);
  bar.onkeydown = (e) => {
    const delta = { ArrowUp: 5, ArrowDown: -5, Home: -100, End: 100 }[e.key];
    if (!delta) return;
    e.preventDefault();
    const steps = song.tracks[selected].steps;
    edit(() => (steps[i] = Math.max(0, Math.min(100, steps[i] + delta))));
  };
  return bar;
});
function pressed(el, value) {
  el.setAttribute("aria-pressed", Boolean(value));
}
function paint() {
  $("bpm").value = song.bpm;
  $("swing").value = song.swing;
  $("amount").value = song.swing + "%";
  rows.forEach(({ row, button, level, mute, solo, pads }, i) => {
    const t = song.tracks[i];
    pressed(button, i === selected);
    level.value = t.level;
    level.title = "Volume " + t.level + "%";
    pressed(mute, t.mute);
    pressed(solo, t.solo);
    row.classList.toggle("quiet", !audible(t));
    pads.forEach((p, j) => pressed(p, t.steps[j]));
  });
  const t = song.tracks[selected];
  document
    .querySelector(".detail")
    .style.setProperty("--accent", colors[selected]);
  $("selected").textContent = names[selected];
  $("tune").value = t.tune;
  $("pitch").value = t.tune + " st";
  $("decay").value = t.decay;
  $("tail").value = t.decay + "%";
  bars.forEach((b, i) => {
    b.firstChild.style.height = t.steps[i] + "%";
    b.title = "Velocity " + t.steps[i];
    b.setAttribute("aria-valuenow", t.steps[i]);
  });
  drawWave();
}
function refresh() {
  paint();
  if (playing) requestBar();
  $("export").disabled = !song.tracks.some(
    (t) => audible(t) && t.level && t.steps.some(Boolean),
  );
  message(
    "Click a step to toggle it. Select an instrument to hear it. Space plays or pauses.",
  );
}
function message(text) {
  $("status").textContent = text;
}
$("play").onclick = () => (playing ? stop(true) : start());
$("stop").onclick = () => stop();
$("undo").onclick = () => historyMove(undo, redo);
$("redo").onclick = () => historyMove(redo, undo);
$("clear").onclick = () =>
  edit(() => song.tracks.forEach((t) => t.steps.fill(0)));
$("bpm").onchange = (e) =>
  edit(
    () =>
      (song.bpm = Math.max(
        40,
        Math.min(240, Math.round(+e.target.value || song.bpm)),
      )),
  );
slider($("swing"), (v) => (song.swing = v));
slider($("decay"), (v) => (song.tracks[selected].decay = v));
slider($("tune"), (v) => (song.tracks[selected].tune = v));
document.onkeydown = (e) => {
  if (e.target.type === "number" || e.repeat) return;
  if (e.code === "Space") {
    e.preventDefault();
    $("play").click();
  }
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
    e.preventDefault();
    $(e.shiftKey ? "redo" : "undo").click();
  }
};
function download(data, type, extension) {
  const link = document.createElement("a");
  link.download = "OxyLoops-" + song.bpm + "bpm." + extension;
  link.href = URL.createObjectURL(new Blob([data], { type }));
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 30000);
}
$("save").onclick = () => {
  download(JSON.stringify(song, null, 2), "application/json", "json");
  saved = JSON.stringify(song);
};
$("export").onclick = () =>
  download(
    wasm_bindgen.encode(wasm_bindgen.bar(song.bpm, song.swing, trackData())),
    "audio/wav",
    "wav",
  );
$("open").onclick = () => $("file").click();
$("file").onchange = async (e) => {
  const file = e.target.files[0];
  e.target.value = "";
  if (!file) return;
  try {
    if (file.size > 65536) throw Error();
    const next = JSON.parse(await file.text());
    if (!valid(next)) throw Error();
    stop();
    edit(() => (song = next));
    saved = JSON.stringify(song);
  } catch {
    message(
      "Cannot open this file. Choose an OxyLoops version 1 JSON project.",
    );
  }
};
window.onbeforeunload = (e) => {
  if (saved !== JSON.stringify(song)) {
    e.preventDefault();
    e.returnValue = true;
  }
};
remember(saved);
refresh();
