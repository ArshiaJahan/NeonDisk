const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const win = window.__TAURI__.window.getCurrentWindow();
const $ = (id) => document.getElementById(id);

// Category colours — keep in sync with scan.rs Cat order
const CATS = [
  { name: "System", color: "#8a9bff" },
  { name: "Apps", color: "#00f0ff" },
  { name: "Games", color: "#ff2bd6" },
  { name: "Video", color: "#ff7a3d" },
  { name: "Images", color: "#ffd23f" },
  { name: "Audio", color: "#b66bff" },
  { name: "Documents", color: "#7cff6b" },
  { name: "Archives", color: "#d9a066" },
  { name: "Code & dev", color: "#00ffa3" },
  { name: "Temp & cache", color: "#ff3d5a" },
  { name: "Other", color: "#7d8b99" },
];
const DIM = "#2a3540";
const FM = /Mac/i.test(navigator.platform || navigator.userAgent) ? "Finder" : "Explorer";

let drives = [];
let cur = null;        // mount of selected drive
let view = null;       // current subtree response
let summary = null;

// ───────────── helpers ─────────────
function fmt(b) {
  if (b >= 1e12) return (b / 1e12).toFixed(2) + " TB";
  if (b >= 1e9) return (b / 1e9).toFixed(b >= 1e11 ? 0 : 1) + " GB";
  if (b >= 1e6) return (b / 1e6).toFixed(b >= 1e8 ? 0 : 1) + " MB";
  if (b >= 1e3) return (b / 1e3).toFixed(0) + " KB";
  return b + " B";
}
const num = (n) => n.toLocaleString();
const pct = (a, b) => (b > 0 ? (100 * a) / b : 0);
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
function ago(ts) {
  if (!ts) return "";
  const s = Date.now() / 1000 - ts;
  if (s < 90) return "just now";
  if (s < 3600) return Math.round(s / 60) + " min ago";
  if (s < 86400) return Math.round(s / 3600) + " h ago";
  return Math.round(s / 86400) + " d ago";
}
const level = (p) => (p >= 90 ? "lvl-crit" : p >= 70 ? "lvl-warn" : "lvl-ok");

// ───────────── drives ─────────────
async function loadDrives() {
  drives = await invoke("drives");
  renderDrives();
}

function renderDrives() {
  $("drives").innerHTML = drives
    .map((d) => {
      const p = pct(d.used, d.total);
      const label = d.mount.replace(/\\$/, "");
      return `<div class="drive ${level(p)} ${d.mount === cur ? "on" : ""}" data-mount="${esc(d.mount)}" title="${esc(d.mount)}">
        <div class="top"><span class="mount">${esc(label || "/")}</span><span class="kind">${esc(d.kind)}${d.system ? " · SYSTEM" : ""}</span></div>
        <div class="nm">${esc(d.name || d.fs)} · ${esc(d.fs)}</div>
        <div class="dbar"><i style="width:${p.toFixed(1)}%"></i><b class="ticks"></b></div>
        <div class="nums"><span><b class="pct">${p.toFixed(0)}%</b> used · ${fmt(d.used)}</span><span>${fmt(d.free)} free / ${fmt(d.total)}</span></div>
        <div class="state">${d.scanned_at ? "SCANNED " + ago(d.scanned_at).toUpperCase() : "NOT SCANNED YET · CLICK TO SCAN"}</div>
      </div>`;
    })
    .join("");
  for (const el of document.querySelectorAll(".drive")) {
    el.onclick = () => selectDrive(el.dataset.mount);
  }
}

async function selectDrive(mount, forceScan = false) {
  cur = mount;
  renderDrives();
  const d = drives.find((x) => x.mount === mount);
  if (forceScan || !d || !d.scanned_at) {
    startScan(mount);
  } else {
    await loadResults(mount);
  }
}

// ───────────── scanning ─────────────
function startScan(mount) {
  $("scan").classList.remove("hidden");
  $("scan-root").textContent = mount;
  $("s-files").textContent = "0";
  $("s-dirs").textContent = "0";
  $("s-bytes").textContent = "0 B";
  $("s-bar").style.width = "0%";
  invoke("start_scan", { root: mount });
}

listen("scan-progress", async (e) => {
  const p = e.payload;
  if (p.root !== cur) return;
  const d = drives.find((x) => x.mount === cur);
  $("s-files").textContent = num(p.files);
  $("s-dirs").textContent = num(p.dirs);
  $("s-bytes").textContent = fmt(p.bytes);
  if (d && d.used) $("s-bar").style.width = Math.min(99, pct(p.bytes, d.used)).toFixed(1) + "%";
  $("s-path").textContent = p.current || "";
  if (p.done) {
    $("s-bar").style.width = "100%";
    await loadDrives();
    await loadResults(cur);
    $("scan").classList.add("hidden");
  }
});

$("s-cancel").onclick = async () => {
  await invoke("cancel_scan");
  $("scan").classList.add("hidden");
};
$("rescan").onclick = () => cur && selectDrive(cur, true);

// ───────────── results ─────────────
async function loadResults(mount) {
  summary = await invoke("summary", { root: mount });
  if (!summary) return startScan(mount);
  $("scanned").textContent = `${num(summary.files)} files · scanned ${ago(summary.scanned_at)} in ${summary.seconds.toFixed(1)} s`;
  await drill(0);
  renderTypes();
  renderFiles();
  renderApps();
}

async function drill(id) {
  view = await invoke("subtree", { root: cur, id, depth: 4 });
  if (!view) return;
  renderSun();
  renderInside();
  renderCrumbs();
}

// ───────────── sunburst ─────────────
const R0 = 82, R1 = 292, RINGS = 4;
const RW = (R1 - R0) / RINGS;
const TAU = Math.PI * 2;

function arc(a0, a1, r0, r1) {
  const gap = Math.min(0.004, (a1 - a0) / 4);
  a0 += gap; a1 -= gap;
  if (a1 - a0 >= TAU - 0.01) a1 = a0 + TAU - 0.0001;
  const large = a1 - a0 > Math.PI ? 1 : 0;
  const p = (a, r) => `${(r * Math.sin(a)).toFixed(2)},${(-r * Math.cos(a)).toFixed(2)}`;
  return `M${p(a0, r1)}A${r1},${r1} 0 ${large} 1 ${p(a1, r1)}L${p(a1, r0)}A${r0},${r0} 0 ${large} 0 ${p(a0, r0)}Z`;
}

let slices = [];
function layout(node, a0, a1, depth) {
  if (depth >= RINGS || node.size <= 0) return;
  const span = a1 - a0;
  let a = a0;
  const parts = [...node.children.map((c) => ({ kind: "dir", n: c, size: c.size }))];
  if (node.own > 0) parts.push({ kind: "files", n: node, size: node.own });
  if (node.rest > 0) parts.push({ kind: "rest", n: node, size: node.rest });
  for (const part of parts) {
    const w = (span * part.size) / node.size;
    if (w > 0.0025) {
      slices.push({ ...part, a0: a, a1: a + w, depth });
      if (part.kind === "dir") layout(part.n, a, a + w, depth + 1);
    }
    a += w;
  }
}

function renderSun() {
  const t = view.tree;
  slices = [];
  layout(t, 0, TAU, 0);
  const svg = $("sun");
  const parts = [];
  parts.push(`<circle class="center center-ring" r="${R0 - 6}" />`);
  for (const [i, s] of slices.entries()) {
    const r0 = R0 + s.depth * RW, r1 = r0 + RW - 1.5;
    let fill = DIM, op = 1;
    if (s.kind === "dir") {
      fill = CATS[s.n.cat]?.color || DIM;
      op = [1, 0.82, 0.66, 0.52][s.depth] ?? 0.5;
    } else if (s.kind === "files") {
      op = 0.9;
    }
    parts.push(`<path data-i="${i}" d="${arc(s.a0, s.a1, r0, r1)}" fill="${fill}" fill-opacity="${op}" />`);
  }
  // centre labels
  const name = t.name.length > 18 ? t.name.slice(0, 17) + "…" : t.name;
  parts.push(`<text y="-14" font-size="15" fill="#d8f6ff">${esc(name)}</text>`);
  parts.push(`<text y="12" font-size="22" font-weight="700" fill="#00f0ff">${fmt(t.size)}</text>`);
  parts.push(`<text y="32" font-size="10" fill="#7d97a3" letter-spacing="2">${view.crumbs.length > 1 ? "▲ CLICK TO GO UP" : num(t.files) + " FILES"}</text>`);
  svg.innerHTML = parts.join("");

  const tip = $("tip");
  const wrap = svg.parentElement;
  svg.querySelectorAll("path").forEach((el) => {
    const s = slices[+el.dataset.i];
    el.addEventListener("mouseenter", () => {
      svg.classList.add("hovering");
      el.classList.add("hot");
      const share = pct(s.size, t.size).toFixed(1);
      const title = s.kind === "dir" ? s.n.name : s.kind === "files" ? `Files directly in ${s.n.name}` : `Smaller items in ${s.n.name}`;
      const cat = s.kind === "dir" ? `<span style="color:${CATS[s.n.cat].color}">● ${CATS[s.n.cat].name}</span> · ` : "";
      tip.innerHTML = `<b>${esc(title)}</b>${cat}${fmt(s.size)} <span class="k">· ${share}% of ${esc(t.name)}</span><br><span class="k">${s.kind === "dir" ? `${num(s.n.files)} files · click to open · ` : ""}shift-click: show in ${FM}</span>`;
      tip.classList.add("show");
    });
    el.addEventListener("mousemove", (ev) => {
      const r = wrap.getBoundingClientRect();
      let x = ev.clientX - r.left + 14, y = ev.clientY - r.top + 14;
      if (x + 320 > r.width) x = ev.clientX - r.left - 330;
      tip.style.left = x + "px";
      tip.style.top = y + "px";
    });
    el.addEventListener("mouseleave", () => {
      svg.classList.remove("hovering");
      el.classList.remove("hot");
      tip.classList.remove("show");
    });
    el.addEventListener("click", (ev) => {
      if (ev.shiftKey) return showChunk(s);
      if (s.kind === "dir") drill(s.n.id);
    });
    el.addEventListener("contextmenu", (ev) => {
      ev.preventDefault();
      tip.classList.remove("show");
      chunkMenu(ev, s);
    });
  });
  svg.querySelector(".center").onclick = () => {
    if (view.crumbs.length > 1) drill(view.crumbs[view.crumbs.length - 2].id);
  };
}

// ───────────── show in Explorer / Finder ─────────────
async function pathOf(id) {
  return invoke("node_path", { root: cur, id });
}
// A folder chunk is highlighted inside its parent; "loose files" / "smaller items" open the folder they live in.
async function showChunk(s) {
  const path = await pathOf(s.n.id);
  if (path) invoke("reveal", { path, select: s.kind === "dir" });
}
function closeMenu() {
  document.querySelector(".ctx")?.remove();
}
function menuAt(ev, items) {
  closeMenu();
  const m = document.createElement("div");
  m.className = "ctx";
  for (const [label, fn] of items) {
    const b = document.createElement("button");
    b.textContent = label;
    b.onclick = (e) => { e.stopPropagation(); closeMenu(); fn(); };
    m.appendChild(b);
  }
  document.body.appendChild(m);
  const r = m.getBoundingClientRect();
  m.style.left = Math.min(ev.clientX, innerWidth - r.width - 6) + "px";
  m.style.top = Math.min(ev.clientY, innerHeight - r.height - 6) + "px";
}
function chunkMenu(ev, s) {
  const items = [[`Show in ${FM}`, () => showChunk(s)]];
  if (s.kind === "dir") items.push(["Open folder", async () => { const p = await pathOf(s.n.id); if (p) invoke("reveal", { path: p }); }], ["Look inside", () => drill(s.n.id)]);
  menuAt(ev, items);
}
addEventListener("mousedown", (e) => { if (!e.target.closest(".ctx")) closeMenu(); });
addEventListener("keydown", (e) => { if (e.key === "Escape") closeMenu(); });
addEventListener("blur", closeMenu);

function renderCrumbs() {
  $("crumbs").innerHTML = view.crumbs
    .map((c, i) => `<button class="${i === view.crumbs.length - 1 ? "last" : ""}" data-id="${c.id}">${esc(c.name.replace(/\\$/, ""))}</button>`)
    .join("<span>›</span>");
  for (const b of $("crumbs").querySelectorAll("button")) b.onclick = () => drill(+b.dataset.id);
}

function renderLegend() {
  $("legend").innerHTML =
    CATS.map((c) => `<span><i style="background:${c.color};color:${c.color}"></i>${c.name}</span>`).join("") +
    `<span><i style="background:${DIM};color:${DIM}"></i>Loose files / small items</span>`;
}

// ───────────── inside list ─────────────
function row({ color, name, sub, size, total, id, path, extraCls = "" }) {
  return `<div class="row ${id != null ? "click" : ""} ${extraCls}" ${id != null ? `data-id="${id}"` : ""} style="color:${color}">
    <span class="sw"></span>
    <span class="nm" style="color:var(--text)">${esc(name)}${sub ? `<small>${esc(sub)}</small>` : ""}</span>
    <span class="sz" style="color:var(--text)">${fmt(size)}</span>
    <span class="acts">${path != null || id != null ? `<button class="btn sm" data-open="${id ?? ""}" data-path="${esc(path ?? "")}">Open</button>` : ""}</span>
    <span class="bar"><i style="width:${Math.max(0.5, pct(size, total)).toFixed(1)}%"></i></span>
  </div>`;
}

function renderInside() {
  const t = view.tree;
  $("inside-title").textContent = t.name.replace(/\\$/, "");
  const rows = t.children.map((c) =>
    row({ color: CATS[c.cat].color, name: c.name, sub: `${pct(c.size, t.size).toFixed(1)}% · ${num(c.files)} files · ${CATS[c.cat].name}`, size: c.size, total: t.size, id: c.id })
  );
  if (t.own > 0) rows.push(row({ color: DIM, name: "Files in this folder", sub: "loose files and tiny folders", size: t.own, total: t.size }));
  if (t.rest > 0) rows.push(row({ color: DIM, name: "Smaller folders", sub: "each under 0.4% of this view", size: t.rest, total: t.size }));
  $("inside").innerHTML = rows.join("") || `<div class="empty">Empty folder</div>`;
  bindRows($("inside"));
}

function bindRows(root) {
  root.querySelectorAll(".row.click").forEach((r) => {
    r.onclick = (e) => {
      if (e.target.closest("button")) return;
      if (e.shiftKey) return showChunk({ kind: "dir", n: { id: +r.dataset.id } });
      drill(+r.dataset.id);
    };
    r.oncontextmenu = (e) => {
      e.preventDefault();
      chunkMenu(e, { kind: "dir", n: { id: +r.dataset.id } });
    };
    r.title = `Click to look inside · Shift-click: show in ${FM}`;
  });
  root.querySelectorAll("[data-open]").forEach((b) => {
    b.onclick = async (e) => {
      e.stopPropagation();
      let path = b.dataset.path;
      if (!path && b.dataset.open !== "") path = await invoke("node_path", { root: cur, id: +b.dataset.open });
      if (path) invoke("reveal", { path });
    };
  });
}

$("open-current").onclick = () => view && invoke("reveal", { path: view.path });
$("open-current").title = `Open this folder in ${FM}`;

// ───────────── tabs ─────────────
for (const b of $("tabs").querySelectorAll("button")) {
  b.onclick = () => {
    for (const x of $("tabs").querySelectorAll("button")) x.classList.toggle("on", x === b);
    for (const t of ["apps", "types", "files"]) $("tab-" + t).classList.toggle("on", t === b.dataset.tab);
  };
}

async function renderApps() {
  const apps = await invoke("installed_apps");
  const max = apps[0]?.size || 1;
  $("tab-apps").innerHTML = apps.length
    ? `<div class="rows">${apps
        .map(
          (a) => `<div class="row app-row" style="color:${CATS[a.cat].color}">
        <span class="sw"></span>
        <span class="nm" style="color:var(--text)">${esc(a.name)}<small>${esc([a.kind, a.publisher].filter(Boolean).join(" · "))}${a.location ? " · " + esc(a.location) : ""}</small></span>
        <span class="badge ${a.source === "estimate" ? "dim" : ""}" title="${a.source === "measured" ? "Measured from its folder on disk" : "Installer's own size estimate (folder not scanned)"}">${a.source}</span>
        <span class="sz" style="color:var(--text)">${fmt(a.size)}</span>
        <span class="acts">
          ${a.location ? `<button class="btn sm" data-open="" data-path="${esc(a.location)}">Open</button>` : ""}
          <button class="btn sm" data-uninstall title="Open Windows' Installed apps to uninstall">Uninstall…</button>
        </span>
        <span class="bar"><i style="width:${Math.max(0.5, pct(a.size, max)).toFixed(1)}%"></i></span>
      </div>`
        )
        .join("")}</div>`
    : `<div class="empty">No apps found yet: scan the drive your programs are on.</div>`;
  bindRows($("tab-apps"));
  $("tab-apps").querySelectorAll("[data-uninstall]").forEach((b) => (b.onclick = () => invoke("open_uninstall")));
}

function renderTypes() {
  const total = summary.total || 1;
  const cats = summary.cats.filter((c) => c.bytes > 0);
  $("tab-types").innerHTML =
    `<div class="stack">${cats
      .map((c) => `<i title="${esc(c.name)} · ${fmt(c.bytes)}" style="width:${pct(c.bytes, total)}%;background:${CATS[c.id].color}"></i>`)
      .join("")}</div>
     <div class="types">${cats
       .map((c) =>
         row({ color: CATS[c.id].color, name: c.name, sub: `${pct(c.bytes, total).toFixed(1)}% of scanned space`, size: c.bytes, total })
       )
       .join("")}</div>
     <div class="dim" style="font-size:11px;margin-top:10px">${num(summary.files)} files in ${num(summary.dirs)} folders${summary.denied ? ` · ${num(summary.denied)} folders could not be read (protected system folders)` : ""}</div>`;
}

function renderFiles() {
  const files = summary.big_files;
  const max = files[0]?.size || 1;
  $("tab-files").innerHTML = files.length
    ? `<div class="rows">${files
        .map((f) => row({ color: CATS[f.cat].color, name: f.path, sub: CATS[f.cat].name, size: f.size, total: max, path: f.path, extraCls: "file-row" }))
        .join("")}</div>`
    : `<div class="empty">No files</div>`;
  bindRows($("tab-files"));
}

// ───────────── window chrome ─────────────
$("w-min").onclick = () => win.minimize();
$("w-max").onclick = () => window.__TAURI__.core.invoke("toggle_max");
$("w-close").onclick = () => win.close();

// ───────────── boot ─────────────
renderLegend();
await loadDrives();
const first = drives.find((d) => d.system) || drives[0];
if (first) selectDrive(first.mount);
