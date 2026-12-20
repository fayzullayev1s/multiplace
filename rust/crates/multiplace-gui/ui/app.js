"use strict";
const invoke = window.__TAURI__.core.invoke;
const $ = id => document.getElementById(id);
// The product name in one place: the window, not the words around it, decides what it is called.
const BRAND = "MultiPlace";
// The menu bar panel runs this same page in a narrow column (see tray.rs and .tray in app.css).
const TRAY = !!window.__TRAY;

let rows = [], installed = [], busy = false, bkRow = null;
let menuFor = null;                 // key of the tile/row whose menu is open
let view = "grid", filter = "all", query = "", opened = null;   // opened = key of the app on the detail page
let shownSig = null, detailMaker = null, newMaker = null;
let shownRows = null;          // what the open app's page last drew: { key, ids, asked }
let page = "home", trail = [], editing = null;   // editing = { id, kind: "rename" | "delete", value }

/* ---------------------------------------------------------------- language and theme */
let lang = "en";
const t = k => (T[lang] && T[lang][k]) || T.en[k] || k;
const esc = s => String(s).replace(/[&<>"']/g, c => ({ "&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;" }[c]));
// Arabic runs right to left: the page mirrors (app.css), and what moves sideways moves the other way.
const RTL = () => lang === "ar";
// Numbers with a unit, dates and versions keep their own order inside Arabic text.
const ltr = s => RTL() ? `\u2066${s}\u2069` : s;
const isMac = /Mac/.test(navigator.platform);
function pref(k, v) {
  try { if (v === undefined) return localStorage.getItem(k); localStorage.setItem(k, v); } catch (_) {}
  return null;
}
function applyLang() {
  document.documentElement.lang = lang === "zh" ? "zh-Hans" : lang;
  document.documentElement.dir = RTL() ? "rtl" : "ltr";
  document.querySelectorAll("[data-i18n]").forEach(e => { e.textContent = t(e.dataset.i18n); });
  document.querySelectorAll("[data-tip]").forEach(e => e.setAttribute("aria-label", t(e.dataset.tip)));
  $("qKey").textContent = isMac ? "⌘K" : "Ctrl K";
  $("q").placeholder = t(LISTS.includes(page) ? "findApp" : "search");
  $("app").placeholder = t("otherApp");
  labelPicks();
  if (typeof relabelUpdate === "function") relabelUpdate();
  render();
  if (page === "tools") filterApps();
  if (page === "trash") loadTrash();
  if (page === "transfer") { sessHead(); renderSess(); }
  if (page === "new-page") openNew();
}
function applyTheme(v) {
  const dark = window.matchMedia("(prefers-color-scheme: dark)").matches;
  document.documentElement.dataset.theme = v === "system" ? (dark ? "dark" : "light") : v;
}
function mark(segId, v) {
  $(segId).querySelectorAll("button").forEach(b => b.setAttribute("aria-pressed", String(b.dataset.v === v)));
}
function loadPrefs() {
  lang = T[pref("lang")] ? pref("lang") : "en";
  view = TRAY || pref("view") === "list" ? "list" : "grid";   // the panel is for launching: rows with buttons
  const th = pref("theme") || "dark";
  applyTheme(th);
  mark("viewSeg", view);
  $("brand").textContent = document.title = BRAND;
  document.body.dataset.page = page;
  document.documentElement.classList.toggle("tray", TRAY);
  // only the packaged Mac window draws its buttons inside the page (titleBarStyle: Overlay)
  document.documentElement.classList.toggle("mac", !TRAY && isMac && !!window.__TAURI_INTERNALS__);
}
// The window and the panel share their settings: a change in one shows in the other at once.
window.addEventListener("storage", e => { if (["lang", "theme"].includes(e.key)) { loadPrefs(); applyLang(); } });
// On a Mac the panel is an app of its own with its own storage: the shared file carries the settings.
async function syncPrefs() {
  const p = await invoke("shared_prefs").catch(() => null);
  if (!p || (p.lang === lang && p.theme === (pref("theme") || "dark"))) return;
  if (T[p.lang]) pref("lang", p.lang);
  if (["dark", "light", "system"].includes(p.theme)) pref("theme", p.theme);
  loadPrefs(); applyLang();
}
const savePrefs = () => invoke("set_shared_prefs", { lang, theme: pref("theme") || "dark" }).catch(() => {});
window.matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => {
  if ((pref("theme") || "dark") === "system") applyTheme("system");
});

/* ---------------------------------------------------------------- helpers */
// Entrance stagger. Set through the CSSOM: a style attribute in markup is dropped by the CSP.
function stagger(root, sel, stepMs, cap) {
  root.querySelectorAll(sel).forEach((el, i) => { el.style.animationDelay = `${Math.min(i, cap) * stepMs}ms`; });
}
function say(msg, kind = "") { const s = $("status"); s.textContent = msg; s.className = kind; }
function stamp() {
  const d = new Date(), p = n => String(n).padStart(2, "0");
  return `${d.getFullYear()}${p(d.getMonth()+1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}`;
}
const initials = s => (s.match(/\p{L}\p{M}*/gu) || ["?"])[0].toUpperCase();
const I = {
  play:'<path d="M8 5.5v13l10.5-6.500z"/>', stop:'<rect x="6.5" y="6.5" width="11" height="11" rx="2"/>',
  folder:'<path d="M3.5 7.500A1.5 1.5 0 0 1 5 6h4l2 2.200h8a1.5 1.5 0 0 1 1.5 1.500V17a1.5 1.5 0 0 1-1.5 1.500H5A1.5 1.5 0 0 1 3.5 17z"/>',
  pen:'<path d="M5 19l.8-3.600L16 5.200a1.7 1.7 0 0 1 2.4 0l.4.4a1.7 1.7 0 0 1 0 2.400L8.6 18.200z"/>',
  copy:'<rect x="8.5" y="8.5" width="11" height="11" rx="2.5"/><path d="M15.5 5.500A1.5 1.5 0 0 0 14 4.500H7A2.5 2.5 0 0 0 4.5 7v7a1.5 1.5 0 0 0 1 1.5"/>',
  out:'<path d="M12 15V4.500M8.5 8 12 4.5 15.5 8M5 13.500V18a1.5 1.5 0 0 0 1.5 1.500h11A1.5 1.5 0 0 0 19 18v-4.5"/>',
  bin:'<path d="M4.5 7h15M9.5 7V4.800h5V7M6.5 7l.8 12.200h9.400L17.5 7"/>',
  check:'<path d="m5.5 12.5 4 4 9-9.5"/>', x:'<path d="m7 7 10 10M17 7 7 17"/>',
  none:'<rect x="5" y="5" width="14" height="14" rx="3.5" stroke-dasharray="3.2 3.4"/>',
  box:'<path d="M4 8.5 5.6 5h12.8L20 8.5V18a1.5 1.5 0 0 1-1.5 1.500h-13A1.5 1.5 0 0 1 4 18zM4 8.500h16M12 11.500v5M9.8 14.400l2.2 2.200 2.2-2.200"/>', back:'<path d="m14.5 6-6 6 6 6"/>', chat:'<path d="M5 6h14a1.5 1.5 0 0 1 1.5 1.500v8A1.5 1.5 0 0 1 19 17h-7l-4.5 3.500V17H5a1.5 1.5 0 0 1-1.5-1.500v-8A1.5 1.5 0 0 1 5 6z"/>', undo:'<path d="M5 12a7 7 0 1 0 2-4.900M5 4v4h4"/>', file:'<path d="M7 4h7l4 4v12H7zM14 4v4h4"/>',
  more:'<path d="M6 12h.01M12 12h.01M18 12h.01" stroke-width="2.6"/>', plus:'<path d="M12 5.500v13M5.5 12h13"/>',
  grid:'<rect x="4.5" y="4.5" width="6" height="6" rx="1.5"/><rect x="13.5" y="4.5" width="6" height="6" rx="1.5"/><rect x="4.5" y="13.5" width="6" height="6" rx="1.5"/><rect x="13.5" y="13.5" width="6" height="6" rx="1.5"/>',
};
const svg = k => `<svg viewBox="0 0 24 24" aria-hidden="true">${I[k]}</svg>`;
// "5 clones". Russian: 1 клон / 2 клона / 5 клонов, 21 клон. Arabic: one and two are words of their
// own, 3–10 take the plural, 11 and more the singular. French says 0 in the singular.
function count(n, one, two, five, many) {
  const a = n % 10, b = n % 100;
  if (lang === "ar") return n === 1 ? t(one) : n === 2 ? t(two) : `${n} ${t(b >= 3 && b <= 10 ? five : many)}`;
  if (lang === "ru") return `${n} ${t(a === 1 && b !== 11 ? one : a >= 2 && a <= 4 && (b < 12 || b > 14) ? two : five)}`;
  return `${n} ${t(n === 1 || (n === 0 && lang === "fr") ? one : five)}`;
}
const cloneCount = n => count(n, "clone1", "clone2", "clone5", "cloneMany");

/* ---------------------------------------------------------------- tooltips */
// One instant tooltip for icon-only buttons; the native title waits a second and cannot be styled.
function hideTip() { $("tip").classList.remove("on"); }
document.addEventListener("pointerover", e => {
  const b = e.target.closest?.("[data-tip]"), tip = $("tip");
  if (!b) return hideTip();
  tip.textContent = t(b.dataset.tip);
  const r = b.getBoundingClientRect(), w = tip.offsetWidth, h = tip.offsetHeight;
  // Beside the rail when it stands at the side; in the panel the rail lies on top, so below it.
  const rail = b.classList.contains("rb") && !TRAY, up = !rail && r.bottom + h + 12 > innerHeight;
  const x = rail ? (RTL() ? r.left - w - 8 : r.right + 8) : Math.max(8, Math.min(innerWidth - w - 8, r.left + r.width / 2 - w / 2));
  const y = rail ? r.top + r.height / 2 - h / 2 : up ? r.top - h - 6 : r.bottom + 6;
  tip.dataset.from = rail ? "left" : up ? "below" : "above";
  tip.style.left = `${x}px`; tip.style.top = `${y}px`;
  tip.classList.add("on");
});
document.addEventListener("pointerdown", hideTip);

/* ---------------------------------------------------------------- motion
   Things move the way you went: a filter to the right comes in from the right, Back goes back.
   What leaves fades quickly, what arrives settles in. Nothing here runs when the system asks for
   less motion. */
const calm = window.matchMedia("(prefers-reduced-motion: reduce)");
const side = () => RTL() ? -1 : 1;   // which way "forward" is
const EASE = "cubic-bezier(.2,.8,.2,1)";
// A window covered by others is not painted and its animations stand still, at their first, invisible
// frame. So none is started there, and one caught half-way is brought to its end by a timer.
function move(el, frames, ms, opt = {}) {
  if (calm.matches || document.hidden) return null;
  const a = el.animate(frames, { duration: ms, easing: EASE, ...opt });
  setTimeout(() => { if (a.playState === "running" || a.pending) a.finish(); }, ms + (opt.delay || 0) + 60);
  return a;
}
// The rows in sight arrive one after another.
function enter(box, dx = 0, dy = 8) {
  const top = box.getBoundingClientRect(), list = [...box.querySelectorAll(".sec,.tile,.group,.arow,.pickTile,.empty")];
  list.filter(el => el.getBoundingClientRect().top < Math.max(top.bottom, innerHeight)).slice(0, 18).forEach((el, i) =>
    move(el, [{ opacity: 0, transform: `translate(${dx * side() * 26}px,${dy}px)` }, { opacity: 1, transform: "none" }], 320, { delay: i * 20, fill: "backwards" }));
}
// Redraws `box` while a picture of what it showed slides away.
function swap(box, draw, dx = 0) {
  if (calm.matches) return draw();
  box.parentNode.querySelectorAll(".leaving").forEach(g => g.remove());
  const g = box.cloneNode(true);
  g.removeAttribute("id"); g.classList.add("leaving"); g.inert = true;
  Object.assign(g.style, { left: `${box.offsetLeft}px`, top: `${box.offsetTop}px`, width: `${box.offsetWidth}px`, height: `${box.offsetHeight}px` });
  box.parentNode.append(g); g.scrollTop = box.scrollTop;
  draw();
  move(g, [{ opacity: 1, transform: "none" }, { opacity: 0, transform: dx ? `translateX(${-dx * side() * 26}px)` : "scale(.98)" }], 150, { easing: "ease-in", fill: "forwards" });
  setTimeout(() => g.remove(), 150);
  enter(box, dx, dx ? 0 : 8);
}
// One highlight per group that glides to the chosen button.
function glide(box, el) {
  let g = box.querySelector(":scope > .glider");
  if (!g) { g = document.createElement("span"); g.className = "glider"; box.prepend(g); }
  if (!el || !el.offsetWidth) { g.style.opacity = 0; return; }
  const fresh = g.style.opacity !== "1";
  if (fresh) g.style.transition = "none";
  Object.assign(g.style, { opacity: 1, width: `${el.offsetWidth}px`, height: `${el.offsetHeight}px`, transform: `translate(${el.offsetLeft}px,${el.offsetTop}px)` });
  if (fresh) { void g.offsetWidth; g.style.transition = ""; }
}
function glideAll() {
  glide(document.querySelector(".rail"), document.querySelector(".rb.on"));
  glide($("viewSeg"), $("viewSeg").querySelector('[aria-pressed="true"]'));
  if (!TRAY) glide($("chips"), $("chips").querySelector('[aria-pressed="true"]'));
}
window.addEventListener("resize", glideAll);

/* ---------------------------------------------------------------- menus */
function closeMenus() {
  for (const id of ["rowMenu", "bkMenu"]) $(id).classList.remove("open");
  document.querySelectorAll(".held").forEach(b => b.classList.remove("held"));
  menuFor = null; bkRow = null;
}
document.addEventListener("click", closeMenus);
window.addEventListener("resize", closeMenus);
document.addEventListener("scroll", e => { if (!e.target.closest?.(".menu")) closeMenus(); }, true);

// Under the button that opened it (or at the pointer), flipped above when there is no room below.
function placeMenu(m, btn, at = null) {
  m.classList.add("open");
  const b = at ? { left: at.x, right: at.x, top: at.y, bottom: at.y - 4 } : btn.getBoundingClientRect();
  const w = m.offsetWidth, h = m.offsetHeight;
  const fromLeft = !!at !== RTL();   // at the pointer it opens forward, under a button it lines up with the button's far edge
  const left = Math.max(8, Math.min(fromLeft ? b.left : b.right - w, innerWidth - w - 8));
  const below = b.bottom + 6, up = below + h > innerHeight - 8;
  m.style.left = `${left}px`;
  m.style.top = `${up ? Math.max(8, b.top - h - 6) : below}px`;
  m.style.transformOrigin = `${up ? "bottom" : "top"} ${fromLeft ? "left" : "right"}`;
}
// items: { label, icon, dot, danger, run } or "-" for a line
function openMenu(items, btn, key, at = null) {
  const again = menuFor === key && !at;
  closeMenus();
  if (again) return;
  const m = $("rowMenu");
  m.innerHTML = items.map((it, i) => it === "-" ? "<hr>"
    : `<button data-i="${i}"${it.danger ? ' class="danger"' : ""}>${it.on !== undefined ? `<span class="tickBox">${it.on ? svg("check") : ""}</span>` : it.dot !== undefined ? `<span class="dot ${it.dot}"></span>` : svg(it.icon)}${esc(it.label)}</button>`).join("");
  m.onclick = e => {
    e.stopPropagation();
    const b = e.target.closest("button"); if (!b) return;
    closeMenus(); items[+b.dataset.i].run();
  };
  if (btn) btn.classList.add("held");
  menuFor = key;
  placeMenu(m, btn, at);
}
const dotOf = p => p.running ? "run" : p.certain ? "" : "unknown";
const stateOf = p => p.running ? t("running") : p.certain ? t("stopped") : t("unknown");

function profileMenu(p) {
  return [
    p.running ? { label: t("stop"), icon: "stop", run: () => act("stop", p) }
              : { label: t("launch"), icon: "play", run: () => act("launch", p) },
    "-",
    { label: t("openFolder"), icon: "folder", run: () => act("reveal", p) },
    { label: t("rename"), icon: "pen", run: () => act("rename", p) },
    { label: t("clone"), icon: "copy", run: () => act("clone", p) },
    { label: t("exportProfile"), icon: "out", run: () => act("export", p) },
    ...canMove(keyOf(p.app)) ? [{ label: t("convBtn"), icon: "chat", run: () => openChats(appBy(keyOf(p.app))?.name || p.app, p.name) }] : [],
    "-",
    { label: t("delete"), icon: "bin", danger: true, run: () => act("delete", p) },
  ];
}
// A tile stands for an app. With one clone its menu is that clone's; with several it launches any of them.
function appMenu(a) {
  if (a.clones.length === 1) return profileMenu(a.clones[0]);
  if (!a.clones.length) return [{ label: t("clone"), icon: "copy", run: () => openApp(a.key) }];
  return [
    ...a.clones.slice(0, 10).map(p => ({ label: `${p.running ? t("stop") : t("launch")} ${p.name}`, dot: dotOf(p), run: () => act(p.running ? "stop" : "launch", p) })),
    "-",
    { label: t("details"), icon: "grid", run: () => openApp(a.key) },
    { label: t("addClones"), icon: "plus", run: () => openApp(a.key, true) },
  ];
}

/* ---------------------------------------------------------------- the catalogue */
// Profiles and installed apps become one list of apps. The command line names folders "google-chrome"
// where this window uses "Google Chrome"; both are the same app and must share one tile.
const keyOf = name => name.toLowerCase().replace(/\s+/g, "-");
// "/" cannot appear in either name. (A NUL would not survive innerHTML.)
const idOf = p => `${p.app}/${p.name}`;
function catalogue() {
  const m = new Map();
  for (const a of installed) m.set(keyOf(a.name), { key: keyOf(a.name), name: a.name, clones: [] });
  for (const p of rows) {
    const k = keyOf(p.app);
    if (!m.has(k)) m.set(k, { key: k, name: p.app, clones: [] });
    m.get(k).clones.push(p);
  }
  return [...m.values()].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
}
const matches = a => {
  const q = query.trim().toLowerCase();
  return !q || a.name.toLowerCase().includes(q) || a.clones.some(p => p.name.toLowerCase().includes(q));
};
const FILTERS = {
  all: () => true, cloned: a => a.clones.length > 0,
  running: a => a.clones.some(p => p.running), ready: a => !a.clones.length,
};

/* ---------------------------------------------------------------- icons */
const icons = new Map();       // key -> data URI, or null when the app has none we can read
let iconQueue = Promise.resolve();
function iconHtml(a, size = 0) {
  const src = icons.get(a.key), n = Math.min(size || a.clones.length, 3);
  const face = src ? c => `<img class="${c}" src="${esc(src)}" alt="" draggable="false">`
                   : c => `<span class="ltr ${c}">${c ? "" : esc(initials(a.name))}</span>`;
  return `<span class="ico" data-ico="${esc(a.key)}" data-n="${n}" aria-hidden="true">${n > 2 ? face("g2") : ""}${n > 1 ? face("g1") : ""}${face("")}</span>`;
}
function loadIcons(list) {
  for (const a of list) {
    if (icons.has(a.key)) continue;
    icons.set(a.key, null);    // asked once; a miss stays a letter
    iconQueue = iconQueue.then(async () => {
      const src = await invoke("app_icon", { app: a.name }).catch(() => null);
      if (!src) return;
      icons.set(a.key, src);
      document.querySelectorAll("[data-ico]").forEach(el => {
        if (el.dataset.ico === a.key) el.outerHTML = iconHtml(a, +el.dataset.n || 1);
      });
    });
  }
}

/* ---------------------------------------------------------------- home: grid and list */
function appSub(a) {
  if (!a.clones.length) return esc(t("notCloned"));
  const live = a.clones.filter(p => p.running).length;
  return (live ? `<span class="dot run"></span>` : "") + esc(cloneCount(a.clones.length));
}
const tile = a => `<div class="tile" data-app="${esc(a.key)}">
  <button class="open" data-open="${esc(a.key)}">${iconHtml(a)}<span class="cap"><b title="${esc(a.name)}">${esc(a.name)}</b><span>${appSub(a)}</span></span></button>
  <button class="icon" data-more="${esc(a.key)}" data-tip="moreActions" aria-label="${esc(`${t("moreActions")}: ${a.name}`)}">${svg("more")}</button></div>`;

// The panel is narrow: there a button is its icon, and its name is the tooltip.
const btnOr = (cls, data, icon, key, label = t(key)) => TRAY
  ? `<button class="icon ${cls}" ${data} data-tip="${key}" aria-label="${esc(t(key))}">${svg(icon)}</button>`
  : `<button class="btn ${cls}" ${data}>${esc(label)}</button>`;
const launchBtn = p => TRAY
  ? btnOr(p.running ? "run live" : "run", `data-act="${p.running ? "stop" : "launch"}" data-id="${esc(idOf(p))}"`, p.running ? "stop" : "play", p.running ? "stop" : "launch")
  : p.running
  ? `<button class="btn" data-act="stop" data-id="${esc(idOf(p))}">${esc(t("stop"))}</button>`
  : `<button class="btn go" data-act="launch" data-id="${esc(idOf(p))}">${esc(t("launch"))}</button>`;
const subLine = p => `<span class="sub"><span class="dot ${dotOf(p)}"></span><span>${esc(stateOf(p))} · <span data-psz="${esc(idOf(p))}">${esc(sizeLabel(p))}</span></span></span>`;

const listRow = a => `<div class="group" data-app="${esc(a.key)}">
  <div class="lrow app"><button class="who" data-open="${esc(a.key)}">${iconHtml(a, 1)}<span class="txt"><b>${esc(a.name)}</b><span class="sub">${appSub(a)}</span></span></button>
    ${TRAY ? `<button class="icon" data-add="${esc(a.key)}" data-tip="${a.clones.length ? "addClones" : "clone"}" aria-label="${esc(`${t("clone")}: ${a.name}`)}">${svg("plus")}</button>`
           : `<button class="btn go" data-add="${esc(a.key)}">${esc(a.clones.length ? t("addClones") : t("clone"))}</button>`}</div>
  ${a.clones.map(p => `<div class="lrow kid" data-prof="${esc(idOf(p))}"><span class="txt"><b>${esc(p.name)}</b>${subLine(p)}</span>${launchBtn(p)}
    <button class="icon" data-pmore="${esc(idOf(p))}" data-tip="moreActions" aria-label="${esc(`${t("moreActions")}: ${p.name}`)}">${svg("more")}</button></div>`).join("")}</div>`;

const CHIPS = [["all", "fAll", "grid"], ["cloned", "fCloned", "copy"], ["running", "fRunning", "play"], ["ready", "fReady", "none"]];
function setFilter(k) {
  if (k === filter) return;
  const at = f => CHIPS.findIndex(c => c[0] === f), dx = Math.sign(at(k) - at(filter));
  filter = k; hideTip();
  swap($("list"), () => { $("list").scrollTop = 0; render(); }, dx);
}
function render() {
  const all = catalogue(), found = all.filter(matches);
  // The buttons stay and only their state changes, so the highlight can move between them.
  if (!$("chips").querySelector(".chip")) $("chips").innerHTML = CHIPS.map(([k, , ic]) =>
    `<button class="chip" data-f="${k}">${TRAY ? svg(ic) : ""}<span class="lb"><span></span></span><i></i></button>`).join("");
  for (const [k, l] of CHIPS) {
    const c = $("chips").querySelector(`[data-f="${k}"]`), on = filter === k;
    c.querySelector(".lb span").textContent = t(l);
    c.querySelector("i").textContent = found.filter(FILTERS[k]).length;
    c.setAttribute("aria-pressed", String(on)); c.setAttribute("aria-label", t(l));
    if (TRAY && !on) c.dataset.tip = l; else delete c.dataset.tip;   // its name is not written on it
  }
  glideAll();

  const shown = found.filter(FILTERS[filter]), box = $("list"), keep = box.scrollTop;
  const part = (title, items) => !items.length ? "" :
    `<h2 class="sec">${esc(t(title))}</h2>` + (view === "grid" ? `<div class="grid">${items.map(tile).join("")}</div>` : items.map(listRow).join(""));
  if (!shown.length) {
    const [a, b] = !ready ? ["scanning", ""] : query.trim() ? ["noMatch", "noMatchBody"]
      : filter === "running" ? ["nothingRunning", "nothingRunningB"]
      : filter === "ready" ? ["allCloned", "allClonedB"] : ["noneTitle", "noneBody"];
    box.innerHTML = `<div class="empty"><b>${esc(t(a))}</b>${b ? esc(t(b)) : ""}</div>`;
  } else {
    box.innerHTML = part("secCloned", shown.filter(FILTERS.cloned)) + part("secReady", shown.filter(FILTERS.ready));
  }
  box.scrollTop = keep;
  loadIcons(shown);
  renderDetail();
  if (page === "sessions") renderSessApps();
  measureProfiles();
}

// One listener for every tile and row, so redrawing never has to rebind anything.
const appBy = k => catalogue().find(a => a.key === k);
const profBy = id => rows.find(p => idOf(p) === id);
$("stage").onclick = e => {
  const b = e.target.closest("button"); if (!b) return;
  const d = b.dataset;
  if (d.f) return setFilter(d.f);
  if (d.open) return openApp(d.open);
  if (d.add) return openApp(d.add, true);
  if (d.more) { e.stopPropagation(); return openMenu(appMenu(appBy(d.more)), b, `a:${d.more}`); }
  if (d.pmore) { e.stopPropagation(); return openMenu(profileMenu(profBy(d.pmore)), b, `p:${d.pmore}`); }
  if (d.act) return act(d.act, profBy(d.id));
  if (d.chat) return openChats(appBy(d.chat).name);
  if (d.ed === "no") return stopEdit();
  if (d.ed === "ok") return finishEdit();
};
$("stage").oncontextmenu = e => {
  const at = { x: e.clientX, y: e.clientY };
  const p = e.target.closest("[data-prof]"), a = e.target.closest("[data-app]");
  if (!p && !a) return;
  e.preventDefault();
  if (p) openMenu(profileMenu(profBy(p.dataset.prof)), null, "ctx", at);
  else openMenu(appMenu(appBy(a.dataset.app)), null, "ctx", at);
};
$("viewSeg").onclick = e => {
  const b = e.target.closest("button"); if (!b) return;
  if (view === b.dataset.v) return;
  view = b.dataset.v; pref("view", view); mark("viewSeg", view);
  if (page !== "home" && page !== "sessions") place("home");
  swap($(page === "sessions" ? "sApps" : "list"), render);
};
// One search box: it filters the list of the page it stands on, and the apps everywhere else.
$("q").oninput = e => {
  if (page === "tools") return filterApps();
  if (page === "sessions") return renderSessApps();
  query = e.target.value;
  if (page !== "home") { place("home"); $("q").focus(); }
  render();
};
$("q").onkeydown = e => {
  if (e.key === "Escape") { e.stopPropagation(); e.target.value = ""; if (page === "tools") filterApps(); else { if (page !== "sessions") query = ""; render(); } e.target.blur(); }
  if (e.key === "Enter" && page === "home") { const a = catalogue().filter(matches).filter(FILTERS[filter]); if (a.length) openApp(a[0].key); }
  if (e.key === "Enter" && page === "sessions") $("sApps").querySelector("[data-chat]")?.click();
};
document.addEventListener("keydown", e => {
  if ((isMac ? e.metaKey : e.ctrlKey) && e.key.toLowerCase() === "k") { e.preventDefault(); $("q").focus(); $("q").select(); }
  if (e.key !== "Escape") return;
  if (menuFor || bkRow !== null) closeMenus();
  else if ($("bdAsk").classList.contains("open")) answer(false);
  else if ($("bdSettings").classList.contains("open")) closeSettings();
  else if (editing) stopEdit();
  else if (page !== "home") back();
});

/* ---------------------------------------------------------------- pages
   Everything but Settings and the erase question is a page of this window. `trail` remembers the way here, so Back always
   returns to the page you came from; the rail starts a new trail. */
const PAGES = ["home", "detail", "new-page", "tools", "trash", "sessions", "transfer"];
const PLACE = { sessions: "chatsBtn", transfer: "chatsBtn", tools: "advBtn", trash: "trashBtn" };
const LISTS = ["tools", "sessions"];   // pages whose list the search box filters
const RAIL = ["homeBtn", "chatsBtn", "advBtn", "trashBtn"];   // in the order they stand
// how: "in" = deeper, "out" = back, { x, y } = grown from (or shrunk to) that point of the page,
// a number = along the rail, which stands in the window and lies in the panel.
const still = {};   // page -> timer that hides it once it has left
function travel(from, to, how) {
  for (const el of [from, to]) { clearTimeout(still[el.id]); el.getAnimations().forEach(a => a.cancel()); }
  to.hidden = false; to.inert = false;
  if (calm.matches) { from.hidden = true; return; }
  from.inert = true;
  still[from.id] = setTimeout(() => { if (page !== from.id) from.hidden = true; from.inert = false; from.getAnimations().forEach(a => a.cancel()); }, 170);
  const back = how === "out", grow = typeof how === "object" || (back && from.dataset.at);
  if (grow) {
    const at = back ? from.dataset.at : `${how.x}px ${how.y}px`;
    (back ? from : to).style.transformOrigin = at;
    if (!back) to.dataset.at = at;
    move(from, [{ opacity: 1, transform: "none" }, { opacity: 0, transform: back ? "scale(.9)" : "none" }], 160, { easing: "ease-in", fill: "forwards" });
    move(to, [{ opacity: 0, transform: back ? "scale(1.015)" : "scale(.9)" }, { opacity: 1, transform: "none" }], 320);
    return;
  }
  const d = typeof how === "number" ? how : back ? -1 : 1;
  const by = n => typeof how === "number" && !TRAY ? `translateY(${n}px)` : `translateX(${n * side()}px)`;
  move(from, [{ opacity: 1, transform: "none" }, { opacity: 0, transform: by(-d * 22) }], 150, { easing: "ease-in", fill: "forwards" });
  move(to, [{ opacity: 0, transform: by(d * 30) }, { opacity: 1, transform: "none" }], 320);
}
function show(p, key = null, how = "in") {
  closeMenus(); hideTip();
  const old = page;
  page = p; opened = key; editing = null; detailMaker = null;
  document.body.dataset.page = p;
  for (const id of PAGES) if (id !== p && id !== old) $(id).hidden = true;
  if (old === p) { $(p).hidden = false; $(p).inert = false; } else travel($(old), $(p), how);
  for (const id of RAIL) {
    const on = id === (PLACE[p] || "homeBtn");
    $(id).classList.toggle("on", on);
    on ? $(id).setAttribute("aria-current", "page") : $(id).removeAttribute("aria-current");
  }
  $("q").value = LISTS.includes(p) ? "" : query;
  $("q").placeholder = t(LISTS.includes(p) ? "findApp" : "search");
  glideAll();
}
function go(p, key = null, how = "in") { trail.push([page, opened]); show(p, key, how); }
function back() {
  const [p, k] = trail.pop() || ["home", null], was = opened;
  if (p === "detail" && !appBy(k)) return back();
  const left = page;
  show(p, k, "out");
  if (p === "detail") openDetail();
  else if (p === "sessions") { render(); if (left === "transfer") $("sApps").querySelector(`.open[data-chat="${CSS.escape(keyOf(chatApp))}"],.who[data-chat="${CSS.escape(keyOf(chatApp))}"]`)?.focus({ preventScroll: true }); }
  else { render(); if (was) document.querySelector(`#list [data-open="${CSS.escape(was)}"]`)?.focus({ preventScroll: true }); }
}
function place(p) {
  const at = x => RAIL.indexOf(PLACE[x] || "homeBtn");
  trail = p === "home" ? [] : [["home", null]];
  show(p, null, Math.sign(at(p) - at(page)) || "out");
}
document.addEventListener("click", e => { if (e.target.closest("[data-back]")) back(); });

/* ---------------------------------------------------------------- one app */
function openApp(key, toMaker = false) {
  const a = appBy(key); if (!a) return;
  // the page grows out of the tile that was pressed
  const from = [...document.querySelectorAll("#list [data-app]")].find(x => x.dataset.app === key)?.getBoundingClientRect();
  const st = $("stage").getBoundingClientRect();
  $("detail").dataset.at = "";
  if (page !== "detail" || opened !== key) go("detail", key, from?.width ? { x: from.left + from.width / 2 - st.left, y: from.top + from.height / 2 - st.top } : "in");
  openDetail();
  if (toMaker || !a.clones.length) detailMaker?.focus();
}
function openDetail() {
  const d = $("detail");
  d.innerHTML = ""; d.dataset.sig = ""; detailMaker = null; shownRows = null;
  renderDetail(); measureProfiles();
}
$("homeBtn").onclick = () => { if (page === "home") { filter = "all"; query = ""; } place("home"); render(); };

function renderDetail() {
  if (!opened) return;
  const a = appBy(opened), d = $("detail");
  if (!a) return back();           // its last clone went and the app itself is not installed
  if (!d.firstChild) {
    d.innerHTML = `<div class="phead"><button class="icon back" data-back data-tip="back" aria-label="${esc(t("back"))}">${svg("back")}</button><div class="hero" id="dHero"></div></div>
      <div class="scroll"><div id="dCards"></div><div class="maker" id="dMaker"></div></div>`;
  }
  // The head and the clones are redrawn when they change; the form below keeps what was typed.
  const sig = JSON.stringify([lang, hasCli, a.name, a.clones.map(p => [p.name, p.running, p.certain]), !!icons.get(a.key), editing && [editing.id, editing.kind]]);
  if (d.dataset.sig === sig) return;
  d.dataset.sig = sig;
  const live = a.clones.filter(p => p.running).length;
  $("dHero").innerHTML = `${iconHtml(a)}<div><h2>${esc(a.name)}</h2><p>${a.clones.length
    ? esc(cloneCount(a.clones.length)) + (live ? ` · ${live} ${esc(t("running"))}` : "") : esc(t("readyBody"))}</p></div>${a.clones.length && canMove(a.key) ? `<button class="btn" id="dChats"${TRAY ? ' data-tip="convBtn"' : ""}>${svg("chat")}${esc(t("convBtn"))}</button>` : ""}`;
  if ($("dChats")) $("dChats").onclick = () => openChats(a.name);
  const tool = (p, k, ic, tip, c = "") => `<button class="icon tool ${c}" data-act="${k}" data-id="${esc(idOf(p))}" data-tip="${tip}" aria-label="${esc(`${t(tip)}: ${p.name}`)}">${svg(ic)}</button>`;
  // Renaming and deleting happen in the row itself: the row turns into the question.
  const row = p => {
    const e = editing && editing.id === idOf(p) ? editing.kind : "";
    const ask = (body, ok, cls) => body + btnOr("ghost", 'data-ed="no"', "x", "cancel") + btnOr(cls, 'data-ed="ok"', ok === "save" ? "check" : "bin", ok);
    if (e === "rename") return ask(`<span class="txt"><input id="pname" aria-label="${esc(t("profileName"))}" autocomplete="off" spellcheck="false" maxlength="60" value="${esc(editing.value)}"></span>`, "save", "primary");
    if (e === "delete") return ask(`<span class="txt"><b>${esc(t("askDelete").replace("__N__", p.name))}</b></span>`, "moveTrash", "danger");
    return `<span class="txt"><b>${esc(p.name)}</b>${subLine(p)}</span>
      ${tool(p, "reveal", "folder", "openFolder")}${tool(p, "rename", "pen", "rename")}${tool(p, "clone", "copy", "clone")}${tool(p, "export", "out", "exportProfile")}${tool(p, "delete", "bin", "delete", "del")}
      ${launchBtn(p)}<button class="icon trayOnly" data-pmore="${esc(idOf(p))}" data-tip="moreActions" aria-label="${esc(`${t("moreActions")}: ${p.name}`)}">${svg("more")}</button>`;
  };
  $("dCards").innerHTML = !a.clones.length ? "" : `<div class="cards">${a.clones.map(p => `<div class="pcard" data-prof="${esc(idOf(p))}">${row(p)}</div>`).join("")}</div>`;
  // A new clone rises into place; a row that turned into a question (or back) fades over.
  const ids = a.clones.map(idOf), asked = editing?.id || "";
  if (shownRows?.key === a.key) $("dCards").querySelectorAll(".pcard").forEach(el => {
    const id = el.dataset.prof;
    if (!shownRows.ids.includes(id)) move(el, [{ opacity: 0, transform: "translateY(-10px)" }, { opacity: 1, transform: "none" }], 320);
    else if (asked !== shownRows.asked && (id === asked || id === shownRows.asked)) [...el.children].forEach(c => move(c, [{ opacity: 0, transform: `translateX(${10 * side()}px)` }, { opacity: 1, transform: "none" }], 220));
  });
  shownRows = { key: a.key, ids, asked };
  if (editing) bindEdit();
  if (!detailMaker || detailMaker.lang !== lang) detailMaker = makeMaker($("dMaker"), () => [appBy(opened)].filter(Boolean));
  else detailMaker.sync();
}

/* ---------------------------------------------------------------- the clone form
   One form, used on an app's page and in the New clone sheet: how many, what to call them, and
   whether they start empty or as a copy of a clone that is already signed in. */
const MAX_BATCH = 20;
function makeMaker(host, getApps, onDone = () => {}) {
  const uid = host.id;
  let n = 1, typed = false, working = false;
  host.innerHTML = `<h3></h3><div class="mk">
      <div><label for="${uid}n">${esc(t("baseName"))}</label><input id="${uid}n" autocomplete="off" spellcheck="false" maxlength="60"></div>
      <div class="src"><label for="${uid}s">${esc(t("startFrom"))}</label><select id="${uid}s"></select></div>
      <div><label id="${uid}c">${esc(t("howMany"))}</label><div class="step" role="group" aria-labelledby="${uid}c"><button type="button" data-d="-1" aria-label="−1">−</button><output>1</output><button type="button" data-d="1" aria-label="+1">+</button></div></div>
    </div><div class="mkFoot"><div class="names"></div><button class="btn primary" type="button"></button></div><div class="hint" role="status"></div>`;
  const q = s => host.querySelector(s);
  const name = q("input"), src = q("select"), out = q("output"), hint = q(".hint"), go = q(".mkFoot .btn");
  const taken = a => new Set((a ? [a] : getApps()).flatMap(x => x.clones).map(p => p.name.toLowerCase()));
  // "Work" → Work, Work 2, Work 3; "Clone 2" → Clone 2, Clone 3, Clone 4. A name already used is skipped.
  function names(a) {
    const base = name.value.trim(), used = taken(a), list = [];
    if (!base) return list;
    if (n === 1) return [base];
    const m = base.match(/^(.*\S)\s+(\d{1,4})$/), stem = m ? m[1] : base, first = m ? +m[2] : 1;
    for (let i = first; list.length < n && i < first + 500; i++) {
      const s = !m && i === 1 ? base : `${stem} ${i}`;
      if (!used.has(s.toLowerCase())) list.push(s);
    }
    return list;
  }
  function suggest() {
    const used = taken();
    for (let i = 1; i < 500; i++) { const s = `Clone ${i}`; if (!used.has(s.toLowerCase())) return s; }
    return "Clone";
  }
  function paint() {
    const list = names(), apps = getApps(), clash = n === 1 && list.length && taken().has(list[0].toLowerCase());
    out.textContent = n;
    q(".names").innerHTML = list.length && apps.length ? `${esc(t("willCreate"))} ${list.map(s => `<span>${esc(s)}</span>`).join("")}${apps.length > 1 ? esc(t("perApp")) : ""}` : "";
    const total = n * apps.length;
    go.textContent = working ? t("creating") : total > 1 ? `${t("createN")} (${total})` : t("createN");
    go.disabled = working || !list.length || !!clash || !apps.length;
    if (clash) { hint.textContent = t("nameTaken"); hint.className = "hint bad"; }
    else if (hint.textContent === t("nameTaken")) hint.textContent = "";
  }
  function sync() {
    const apps = getApps(), one = apps.length === 1 ? apps[0] : null, keep = src.value;
    q("h3").textContent = t(one && one.clones.length ? "addClones" : "readyTitle");
    src.innerHTML = `<option value="">${esc(t("fromEmpty"))}</option>` + (one?.clones || []).map(p => `<option value="${esc(idOf(p))}">${esc(t("fromCopy").replace("__N__", p.name))}</option>`).join("");
    if ([...src.options].some(o => o.value === keep)) src.value = keep;
    q(".src").hidden = !one?.clones.length;      // nothing to choose: no field
    if (!typed) name.value = suggest();
    paint();
  }
  async function submit() {
    if (go.disabled) return;
    const apps = getApps(), from = src.value ? profBy(src.value) : null;
    const plan = apps.map(a => [a, names(apps.length > 1 ? undefined : a)]);   // same names in every picked app
    working = true; hint.textContent = ""; paint();
    const good = [], bad = [];
    for (const [a, list] of plan) {
      try {
        // An app's clones stay in the folder they already use ("google-chrome" or "Google Chrome").
        const res = from ? await invoke("clone_profiles", { app: from.app, from: from.name, names: list })
                         : await invoke("create_profiles", { app: a.clones[0]?.app || a.name, names: list });
        for (const r of res) (r.ok ? good : bad).push(apps.length > 1 ? { ...r, name: `${a.name} · ${r.name}` } : r);
      } catch (e) { bad.push({ name: a.name, error: String(e) }); }
    }
    working = false;
    if (good.length) { say(`${t(from ? "cloned" : "created")}: ${good.map(r => r.name).join(", ")}`, "ok"); typed = false; n = 1; src.value = ""; }
    await refresh(true); sync();
    if (bad.length) { hint.textContent = `${t("partial")} ${bad.map(r => `${r.name} (${r.error})`).join("; ")}`; hint.className = "hint bad"; }
    else onDone(apps);
  }
  q(".step").onclick = e => { const b = e.target.closest("button"); if (b) { n = Math.max(1, Math.min(MAX_BATCH, n + +b.dataset.d)); paint(); } };
  name.oninput = () => { typed = true; paint(); };
  name.onkeydown = e => { if (e.key === "Enter" && !e.isComposing) { e.preventDefault(); e.stopPropagation(); submit(); } };
  go.onclick = submit;
  sync();
  return {
    lang, sync, submit,
    copyOf(p) { src.value = idOf(p); typed = true; name.value = `${p.name} 2`; for (let i = 3; taken().has(name.value.toLowerCase()); i++) name.value = `${p.name} ${i}`; paint(); this.focus(); },
    focus() { host.scrollIntoView({ block: "nearest" }); name.focus({ preventScroll: true }); name.select(); },
  };
}

/* ---------------------------------------------------------------- sizes
   Measured after the page is drawn, one profile at a time: a profile is a browser's data folder and
   Claude's runs to gigabytes. Cached, so a redraw costs nothing; ↻ measures again. Only rows on
   screen are measured: the grid shows no sizes, so it never walks a disk. */
const sizeCache = new Map();
const sizeText = b => (b == null ? "—" : human(b));   // unreadable is not zero
const sizeLabel = p => sizeCache.has(idOf(p)) ? sizeText(sizeCache.get(idOf(p))) : t("measuring");
let sizing = false;
async function measureProfiles() {
  if (sizing) return;
  sizing = true;
  for (;;) {
    const el = [...document.querySelectorAll("[data-psz]")].find(x => x.offsetParent && !sizeCache.has(x.dataset.psz));
    if (!el) break;
    const id = el.dataset.psz, [app, name] = id.split("/");
    let bytes = null;
    try { bytes = await invoke("profile_size", { app, name }); } catch { /* the row stays, with a dash */ }
    sizeCache.set(id, bytes);
    document.querySelectorAll("[data-psz]").forEach(x => { if (x.dataset.psz === id) x.textContent = sizeText(bytes); });
  }
  sizing = false;
}

/* ---------------------------------------------------------------- data and actions */
let ready = false;
async function refresh(force = false) {
  try {
    const next = await invoke("list_profiles");
    const sig = JSON.stringify(next.map(p => [p.app, p.name, p.running, p.certain]));
    if (!force && sig === shownSig) return;   // nothing changed — leave the page alone
    shownSig = sig; rows = next;
    render();
  } catch (e) { say(e, "err"); }
}
let greeted = false;
async function scanApps() {
  try { installed = await invoke("detect_apps"); } catch (e) { say(e, "err"); }
  ready = true;
  render();
  if (!greeted) { greeted = true; enter($("list")); }
  if (page === "new-page") renderPicker();
}
function lock(on) {
  busy = on;
  document.querySelectorAll("[data-act]").forEach(b => { b.disabled = on; });
}
async function act(kind, p) {
  if (!p) return;
  closeMenus(); hideTip();
  if (busy) return;
  // From the main window a clone goes straight to the Trash: it can be restored from there.
  if (kind === "delete" && page === "home") { if (await trashClone(p)) await refresh(true); return; }
  if (["rename", "delete", "clone"].includes(kind)) {
    const k = keyOf(p.app);
    if (opened !== k) openApp(k);
    if (kind === "clone") return detailMaker.copyOf(p);
    editing = { id: idOf(p), kind, value: p.name };
    return renderDetail();
  }
  if (kind === "export") return exportProfile(p);
  lock(true);
  try {
    if (kind === "launch") {
      say(`${t("launching")} ${p.app} · ${p.name}…`);
      await invoke("launch_profile", { app: p.app, name: p.name });
      say(`${t("launching")} ${p.name}`, "ok");
    } else if (kind === "stop") {
      say(t("quitting"));
      const done = await invoke("stop_profile", { app: p.app, name: p.name });
      // a refusal is normal, not an error: nothing here ever force-kills
      say(done ? `${t("stoppedMsg")} ${p.name}` : `${p.name} ${t("notExit")}`, done ? "ok" : "err");
    } else if (kind === "reveal") {
      await invoke("reveal_profile", { app: p.app, name: p.name });
    }
  } catch (e) { say(e, "err"); }
  lock(false);
  setTimeout(() => refresh(), kind === "launch" ? 2500 : 600);
}

/* ---------------------------------------------------------------- rename and delete, in the row */
function bindEdit() {
  const i = $("pname");
  if (i) {
    i.oninput = () => { editing.value = i.value; };
    i.onkeydown = e => { if (e.key === "Enter" && !e.isComposing) finishEdit(); };
    i.focus(); i.select();
  } else document.querySelector('[data-ed="no"]')?.focus();
}
// Moves a clone to the Trash and folds its row away. false = it stayed, and the footer says why.
async function trashClone(p) {
  lock(true);
  try { await invoke("delete_profile", { app: p.app, name: p.name, stamp: stamp() }); }
  catch (e) { say(e, "err"); return false; }
  finally { lock(false); }
  say(`${t("movedTrash")}: ${p.name}`, "ok");
  updateTrashBadge();
  await fold([...document.querySelectorAll(page === "home" ? "#list .kid" : "#dCards .pcard")].find(x => x.dataset.prof === idOf(p)));
  return true;
}
const fold = el => el && move(el, [{ height: `${el.offsetHeight}px`, opacity: 1 }, { height: 0, minHeight: 0, paddingTop: 0, paddingBottom: 0, opacity: 0 }], 200, { fill: "forwards" })?.finished;
function stopEdit() { editing = null; renderDetail(); measureProfiles(); }
async function finishEdit() {
  const p = profBy(editing.id), name = editing.value.trim();
  if (!p) return stopEdit();
  try {
    if (editing.kind === "rename") {
      if (!name) return say(t("bothRequired"), "err");
      if (name === p.name) return stopEdit();
      await invoke("rename_profile", { app: p.app, old: p.name, new: name });
      say(`${t("renamed")} ${RTL() ? "←" : "→"} ${name}`, "ok");
    } else {
      if (!await trashClone(p)) return;
    }
  } catch (e) { return say(e, "err"); }
  editing = null;
  await refresh(true);
}

/* ---------------------------------------------------------------- new clone
   Pick any number of apps by their icons, say how many clones each gets. An app that is not on the
   page can be typed, by name or full path. */
const picked = new Map();     // key -> app
let extra = [], checkT;       // extra = typed apps the scan did not find
const pickable = () => { const c = catalogue(); return [...c, ...extra.filter(x => !c.some(a => a.key === x.key))]; };
function renderPicker() {
  const list = pickable();
  $("picker").innerHTML = list.map(a => `<button class="pickTile" data-pick="${esc(a.key)}" aria-pressed="${picked.has(a.key)}">${iconHtml(a, 1)}<b title="${esc(a.name)}">${esc(a.name)}</b><span class="tick">${svg("check")}</span></button>`).join("");
  loadIcons(list);
  pickedLine(list);
}
function pickedLine(list) {
  const sel = list.filter(a => picked.has(a.key));
  $("pickedHead").innerHTML = sel.length
    ? `<div class="pickedRow">${sel.slice(0, 6).map(a => iconHtml(a, 1)).join("")}</div><b>${esc(sel.length === 1 ? sel[0].name : `${t("selectedApps")}: ${sel.length}`)}</b>`
    : `<b>${esc(t("pickApps"))}</b><p>${esc(t("pickHint"))}</p>`;
}
function openNew() {
  newMaker = makeMaker($("newHost"), () => pickable().filter(a => picked.has(a.key)), done => {
    picked.clear();
    if (done.length === 1 && appBy(done[0].key)) { trail.pop(); openApp(done[0].key); } else { place("home"); filter = "cloned"; render(); }
  });
  renderPicker();
}
$("new").onclick = () => {
  picked.clear(); extra = []; $("app").value = ""; $("appHint").textContent = "";
  go("new-page"); openNew();
};
$("picker").onclick = e => {
  const b = e.target.closest("[data-pick]"); if (!b) return;
  const a = pickable().find(x => x.key === b.dataset.pick);
  picked.has(a.key) ? picked.delete(a.key) : picked.set(a.key, a);
  b.setAttribute("aria-pressed", String(picked.has(a.key)));
  pickedLine(pickable()); newMaker.sync();
};
$("app").oninput = () => {
  clearTimeout(checkT);
  const v = $("app").value.trim(), h = $("appHint");
  if (!v) { h.textContent = ""; return; }
  checkT = setTimeout(async () => {
    const st = await invoke("app_check", { app: v });   // "ok" | "missing" | "nologin"
    if (v !== $("app").value.trim()) return;
    h.textContent = t({ ok: "found", missing: "notFound", nologin: "noLogin" }[st]);
    h.className = "hint " + (st === "ok" ? "good" : "bad");
    if (st !== "ok") return;
    let a = pickable().find(x => x.key === keyOf(v));
    if (!a) { a = { key: keyOf(v), name: v, clones: [] }; extra.push(a); }
    picked.set(a.key, a);
    renderPicker(); newMaker.sync();
  }, 250);
};

/* ---------------------------------------------------------------- updates
   The app checks GitHub on its own (at start, then every six hours) and posts a system
   notification. Here the found version becomes a button: one click downloads, installs and
   restarts. */
let updVer = null;
function showUpdate(u) {
  if (!u) return;
  updVer = u.version;
  const b = $("updBtn");
  b.textContent = `↑ ${t("updTo")} ${ltr(u.version)}`; b.disabled = false; b.hidden = false;
  const c = $("chkUpd");
  c.textContent = `${t("updTo")} ${ltr(u.version)}`;
  $("updMsg").textContent = `${t("updFound")} ${ltr(u.version)}`; $("updMsg").className = "good";
}
async function runUpdate() {
  const b = $("updBtn"), c = $("chkUpd");
  b.disabled = c.disabled = true;
  b.textContent = c.textContent = t("updating");
  say(t("updating"));
  try { await invoke("install_update"); }        // the app restarts from inside this call
  catch (e) {
    say(`${t("updFailed")} ${e}`, "err");
    $("updMsg").textContent = `${t("updFailed")} ${e}`; $("updMsg").className = "bad";
    b.disabled = c.disabled = false;
    showUpdate({ version: updVer });
  }
}
$("updBtn").onclick = runUpdate;
$("chkUpd").onclick = async () => {
  if (updVer) return runUpdate();
  const c = $("chkUpd"), m = $("updMsg");
  c.disabled = true; m.textContent = t("checkingUpd"); m.className = "";
  try {
    const u = await invoke("check_update");
    if (u) showUpdate(u); else { m.textContent = t("upToDate"); m.className = "good"; }
  } catch (e) { m.textContent = `${t("updFailed")} ${e}`; m.className = "bad"; }
  c.disabled = false;
};
let appVer = "";
// called by applyLang: these labels carry a version number, so they are built here, not swept
function relabelUpdate() {
  if (appVer) $("verLine").textContent = `${t("versionWord")} ${ltr(appVer)}`;
  if (updVer) showUpdate({ version: updVer });
}
invoke("app_version").then(v => { appVer = v; relabelUpdate(); }).catch(() => {});
invoke("pending_update").then(showUpdate).catch(() => {});
window.__TAURI__.event?.listen("update-available", e => showUpdate(e.payload));

/* ---------------------------------------------------------------- settings */
const THEMES = ["dark", "light", "system"], LANGS = { uz: "O‘zbekcha", ru: "Русский", en: "English", fr: "Français", de: "Deutsch", zh: "中文", ar: "العربية", es: "Español" };   // in the order the menu shows
function labelPicks() {
  $("themePick").textContent = t(pref("theme") || "dark");
  $("langPick").textContent = LANGS[lang];
}
function closeSettings() { closeMenus(); $("bdSettings").classList.remove("open"); $("settings").focus({ preventScroll: true }); }
$("settings").onclick = async () => {
  closeMenus(); hideTip(); labelPicks();
  $("bdSettings").classList.add("open");
  try { $("rootPath").textContent = (await invoke("profiles_root")).replace(/^\/(Users|home)\/[^/]+/, "~"); } catch (_) {}
};
$("sClose").onclick = closeSettings;
$("bdSettings").onclick = e => { if (e.target === $("bdSettings")) closeSettings(); };
$("rootOpen").onclick = () => invoke("reveal_root").catch(e => say(e, "err"));
$("themePick").onclick = e => {
  e.stopPropagation();
  const cur = pref("theme") || "dark";
  openMenu(THEMES.map(v => ({ label: t(v), on: v === cur, run: () => { pref("theme", v); applyTheme(v); labelPicks(); savePrefs(); } })), $("themePick"), "theme");
};
$("langPick").onclick = e => {
  e.stopPropagation();
  openMenu(Object.keys(LANGS).map(v => ({ label: LANGS[v], on: v === lang, run: () => { lang = v; pref("lang", v); applyLang(); savePrefs(); } })), $("langPick"), "lang");
};

/* ---------------------------------------------------------------- AI (MCP, see mcp.rs) */
// How each AI app is told about MultiPlace. Product names and commands are the same in every language.
const AI_SETUP = {
  "Claude Code": c => `claude mcp add --scope user multiplace -- "${c}" mcp`,
  "Codex": c => `codex mcp add multiplace -- "${c}" mcp`,
  aiOther: c => JSON.stringify({ mcpServers: { multiplace: { command: c, args: ["mcp"] } } }, null, 2),
};
async function copyText(s) {
  try { await navigator.clipboard.writeText(s); }
  catch {   // a web view that keeps its clipboard closed still copies a selection
    const a = document.createElement("textarea");
    a.value = s; a.className = "sr"; document.body.append(a); a.select();
    const ok = document.execCommand("copy"); a.remove();
    if (!ok) throw new Error(t("aiNoCopy"));
  }
}
let aiTimer = 0;
$("aiPick").onclick = e => {
  e.stopPropagation();
  const b = $("aiPick");
  openMenu(Object.keys(AI_SETUP).map(k => ({ label: k === "aiOther" ? t(k) : k, icon: "copy", run: async () => {
    try { await copyText(AI_SETUP[k](await invoke("mcp_command"))); } catch (err) { return say(err, "err"); }
    clearTimeout(aiTimer);
    b.textContent = t("copiedBtn");
    say(t(k === "aiOther" ? "aiPasteJson" : "aiPasteTerm"), "ok");
    aiTimer = setTimeout(() => { b.textContent = t("aiConnect"); }, 2400);
  } })), b, "ai");
};

// An AI's work is shown as it happens: a line that says who does what, and the clone's own page,
// unless the person is in the middle of something here.
let aiRev = 0, touched = 0, aiHide = 0;
for (const k of ["pointerdown", "keydown"]) document.addEventListener(k, () => { touched = Date.now(); }, true);
const AI_SAY = {   // verb -> [while it works, when it is done]
  create: [() => t("creating"), () => t("created")], clone: [() => t("creating"), () => t("cloned")],
  launch: [() => t("launching"), () => t("aiLaunched")], stop: [() => t("quitting"), () => t("stoppedMsg")],
  rename: [() => t("rename"), () => t("renamed")], trash: [() => t("moveTrash"), () => t("movedTrash")],
  restore: [() => t("restoring"), () => t("aiRestored")], sessions: [() => t("copyingBtn"), e => t("chatsCopied").replace("__N__", e.note)],
  show: [() => "", () => ""],
};
function aiText(e) {
  const side = n => e.verb === "sessions" ? placeName(n) : n, names = e.names.map(side);
  const who = names.join(["rename", "sessions"].includes(e.verb) ? (RTL() ? " ← " : " → ") : ", ");
  if (e.state === "failed") return e.note;
  const said = AI_SAY[e.verb]?.[e.state === "done" ? 1 : 0](e) || "";
  return `${said.replace(/[:.…]+$/, "")}: ${e.app} · ${who}${e.state === "done" && ["create", "clone"].includes(e.verb) && e.note ? ` (${e.note})` : ""}`;
}
async function aiShow(e) {
  if (e.verb !== "show") {
    const box = $("aiToast");
    clearTimeout(aiHide);
    box.dataset.state = e.state;
    box.querySelector("span").innerHTML = `<b>${esc(e.client)}</b> ${esc(aiText(e))}`;
    box.hidden = false;
    requestAnimationFrame(() => box.classList.add("on"));
    // a long copy keeps its line; one whose AI app died mid-way does not stay for ever
    aiHide = setTimeout(() => { box.classList.remove("on"); setTimeout(() => { if (!box.classList.contains("on")) box.hidden = true; }, 260); }, e.state === "working" ? 600000 : 7000);
  }
  if (e.verb === "show" && !TRAY && e.state === "working") invoke("open_main").catch(() => {});
  if (busy) return;
  await refresh(true);
  if (e.verb === "trash" || e.verb === "restore") { updateTrashBadge(); if (page === "trash") loadTrash(true); }
  const free = !editing && !menuFor && !document.querySelector(".backdrop.open") && Date.now() - touched > 4000;
  const a = appBy(keyOf(e.app));
  if (a && free && ["home", "detail"].includes(page) && opened !== a.key && (a.clones.length || e.verb === "show")) openApp(a.key);
  const ids = e.names.map(n => `${e.app}/${n}`);
  document.querySelectorAll("[data-prof]").forEach(x => { if (ids.includes(x.dataset.prof)) { x.classList.add("byAi"); setTimeout(() => x.classList.remove("byAi"), 2500); } });
}
let aiBusy = false;
setInterval(async () => {
  if (aiBusy || document.hidden) return;
  aiBusy = true;
  try { for (const e of await invoke("ai_activity", { after: aiRev }) || []) { aiRev = Math.max(aiRev, e.rev); await aiShow(e); } } catch { /* the next round tries again */ }
  aiBusy = false;
}, 700);

/* ---------------------------------------------------------------- backup & restore */
// A file dialog takes the focus, and the panel hides when it loses it: hold it open meanwhile.
const held = f => async (...a) => {
  if (TRAY) await invoke("hold_panel", { on: true });
  try { return await f(...a); } finally { if (TRAY) setTimeout(() => invoke("hold_panel", { on: false }), 400); }
};
const dialog = () => { const d = window.__TAURI__.dialog; return { save: held(d.save), open: held(d.open), confirm: held(d.confirm) }; };
// The backend names evidence in English; the label a person reads follows the chosen language.
const EV = { "account file":"evAccountFile", "account store":"evAccountStore",
             "cookies (encrypted)":"evCookiesEnc", "cookies (plaintext)":"evCookiesPlain",
             "local web data":"evWebData" };
const evText = e => (EV[e] ? t(EV[e]) : e);
const human = b => { const u=["B","KB","MB","GB","TB"]; let v=b,i=0; while(v>=1024&&i<u.length-1){v/=1024;i++;} return ltr(i?`${v.toFixed(1)} ${u[i]}`:`${b} B`); };
// Whether the bash CLI is installed. Claude's conversation transfer runs through it, so that
// button is hidden rather than offered and then failing. Set once at start-up.
let hasCli = false;
let apps = [];

// Sizes arrive after the list is already on screen: the backend used to sum every byte before it
// answered, and Claude's tree alone is 15.9 GB.
// Kept between openings: Claude's folder alone takes six seconds to measure, and paying that every
// time the sheet opens is what made it feel slow. Rescan clears it.
const appSizeCache = new Map();
// Sizes are measured one row at a time, only for rows that are on screen, in the order they
// appeared. One worker drains the queue: twenty parallel disk walks make all twenty slower.
const sizeQueue = [];
let sizeWorker = null;
function queueSizes(els) {
  sizeQueue.push(...els);
  if (!sizeWorker) sizeWorker = drainSizes().finally(() => { sizeWorker = null; });
}
async function drainSizes() {
  while (sizeQueue.length) {
    const el = sizeQueue.shift();
    const a = apps[+el.dataset.sz];
    if (!a || !el.isConnected) continue;      // row gone (rescan, new search): skip its walk
    if (!appSizeCache.has(a.name)) {
      try { appSizeCache.set(a.name, await invoke("app_data_size", { app: a.name })); }
      catch { appSizeCache.set(a.name, null); }
    }
    const b = appSizeCache.get(a.name);
    el.textContent = b == null ? "—" : human(b);   // unreadable is not zero, never "0 B"
  }
}

// The list arrives in pages of 15. Building every row at once — and queueing a disk walk for every
// one of them — is what a Mac with a hundred apps paid for on each open. More rows load as the
// list is scrolled to its end; the search box finds an app without scrolling at all.
const PAGE = 15;
let toolsView = [], toolsShown = 0;

function appRow(a, i) {
  return `<div class="arow">${iconHtml({ key: keyOf(a.name), name: a.name, clones: [] }, 1)}
      <span class="n"><b>${esc(a.name)}</b><span><span class="ev">${esc(evText(a.evidence))} · </span><span class="sz" data-sz="${i}">${esc(t("measuring"))}</span></span></span>
      <span class="ra">
        ${btnOr("ghost", `data-bk="${i}"`, "box", "bkBtn", `${t("bkBtn")} ▾`)}
        ${btnOr("ghost", `data-rs="${i}"`, "undo", "rsBtn")}
      </span>
      <div class="hint rs" id="rs${i}"></div>
    </div>`;
}

function showMoreApps() {
  const box = $("appList");
  const next = toolsView.slice(toolsShown, toolsShown + PAGE);
  const before = box.children.length;
  box.insertAdjacentHTML("beforeend", next.map(i => appRow(apps[i], i)).join(""));
  const added = [...box.children].slice(before);
  if (!$("q").value) added.forEach((el, k) => move(el, [{ opacity: 0, transform: "translateY(8px)" }, { opacity: 1, transform: "none" }], 300, { delay: Math.min(k, 12) * 18, fill: "backwards" }));
  toolsShown += next.length;
  loadIcons(next.map(i => ({ key: keyOf(apps[i].name), name: apps[i].name })));
  queueSizes(added.map(el => el.querySelector("[data-sz]")));
  const more = $("appMore");
  more.textContent = !toolsView.length ? (apps.length ? t("noMatch") : "")
    : toolsShown < toolsView.length ? `${toolsShown} / ${toolsView.length} — ${t("scrollMore")}` : "";
  // A tall window can show the whole first page with nothing to scroll; keep filling it.
  if (toolsShown < toolsView.length && toolsSheet.scrollHeight <= toolsSheet.clientHeight + 140) showMoreApps();
}

function filterApps() {
  const q = (page === "tools" ? $("q").value : "").trim().toLowerCase();
  toolsView = apps.map((_, i) => i).filter(i => !q || apps[i].name.toLowerCase().includes(q));
  toolsShown = 0;
  sizeQueue.length = 0;
  $("appList").innerHTML = "";
  showMoreApps();
}

// Reaching the bottom of the sheet loads the next page. A plain scroll check, not an
// IntersectionObserver: the observer stays silent in a window that is not being painted.
const toolsSheet = $("toolsScroll");
function nearEnd() {
  return toolsSheet.scrollTop + toolsSheet.clientHeight >= toolsSheet.scrollHeight - 140;
}
toolsSheet.addEventListener("scroll", () => {
  if (toolsShown < toolsView.length && nearEnd()) showMoreApps();
}, { passive: true });

// `keep` = a rescan: the rows stay where they are under a spinner until the new list is in, so
// the sheet neither empties nor jumps.
async function loadApps(keep = false) {
  // `keep`: the rows stay where they are while ↻ turns, so the page neither empties nor jumps.
  const box = $("appList"), spin = $("bRescan").classList;
  spin.add("spin");
  if (!keep || !box.children.length) {
    box.innerHTML = `<div class="empty">${esc(t("scanning"))}</div>`;
    $("appMore").textContent = "";
    toolsView = []; toolsShown = 0;
  }
  try {
    apps = await invoke("list_app_data");
  } catch (e) { spin.remove("spin"); box.innerHTML = `<div class="hint bad">${esc(String(e))}</div>`; return; }
  spin.remove("spin");
  if (!apps.length) { box.innerHTML = `<div class="empty">${esc(t("noApps"))}</div>`; return; }
  const top = toolsSheet.scrollTop;
  filterApps();
  if (keep) toolsSheet.scrollTop = top;
}

// One handler for every row, however many pages have loaded. Each row reports in its own status
// line, so the result shows next to the app it is about, wherever the list is scrolled.
$("appList").onclick = e => {
  const btn = e.target.closest("button");
  if (!btn) return;
  const d = btn.dataset;
  if (d.bk !== undefined) {
    e.stopPropagation();
    const m = $("bkMenu"), wasOpen = m.classList.contains("open") && bkRow === +d.bk;
    closeMenus();
    if (!wasOpen) { bkRow = +d.bk; placeMenu(m, btn); }
  } else if (d.rs !== undefined) {
    restoreFromFile($(`rs${d.rs}`), apps[+d.rs].name);   // another app's file is refused
  }
};
$("bkMenu").onclick = e => {
  e.stopPropagation();
  const b = e.target.closest("button[data-scope]");
  if (!b || bkRow === null) return;
  const i = bkRow;
  closeMenus();
  doBackup(apps[i], b.dataset.scope, $(`rs${i}`));
};

// A whole profile into one file. Restoring that file (Tools → Restore or import a file) brings the
// profile back under the same name — the same path the app-data backups take.
async function exportProfile(p) {
  try {
    const path = await dialog().save({
      title: t("exportProfile"),
      defaultPath: `multiplace-profile-${`${p.app}-${p.name}`.replace(/[^A-Za-z0-9._-]/g, "-")}.zip`,
      filters: [{ name: "MultiPlace archive", extensions: ["zip"] }],
    });
    if (!path) return;
    lock(true);
    say(`${t("exporting")} ${p.app} · ${p.name}`);
    const msg = await invoke("export_profile", { app: p.app, name: p.name, out: path });
    say(`${t("done")} — ${msg}. ${t("credentialWarning")}`, "ok");
  } catch (e) { say(e, "err"); }
  lock(false);
}

// scope: "login" | "sessions" | "everything" — one Restore button reads all three back.
async function doBackup(a, scope, st = $("bStatus")) {
  try {
    const suffix = { login: "login", sessions: "sessions", everything: "all" }[scope];
    const path = await dialog().save({
      title: t("saveAs"),
      defaultPath: `multiplace-${a.name.replace(/[^A-Za-z0-9._-]/g, "-")}-${suffix}.zip`,
      filters: [{ name: "MultiPlace archive", extensions: ["zip"] }],
    });
    if (!path) return;
    st.textContent = `${t("backingUp")} ${a.name}…`; st.className = "hint";
    const msg = await invoke("backup_app", { app: a.name, out: path, scope });
    st.textContent = `${t("done")} — ${msg}`; st.className = "hint good";
    if (scope !== "sessions") say(t("credentialWarning"));   // a sessions file holds no login
  } catch (e) { st.textContent = String(e); st.className = "hint bad"; }
}

// One restore path for both sheets. `onlyFor` is set when the user came in through a specific
// app: an archive made for a different app is refused there rather than quietly restored into
// that other app while the sheet in front of them says something else.
// Archive kinds as written by the backend: "session" is the historical name of a login backup.
const kindText = k => t({ session: "kindLogin", data: "kindSessions", appdata: "kindAll" }[k] || "") || k;
async function restoreFromFile(st, onlyFor = null) {
  try {
    const path = await dialog().open({
      title: t("chooseArchive"), multiple: false,
      filters: [{ name: "MultiPlace archive", extensions: ["zip"] }],
    });
    if (!path) return;
    // show what is inside BEFORE writing anything
    const m = await invoke("archive_info", { path });
    if (onlyFor && String(m.app).toLowerCase() !== onlyFor.toLowerCase()) {
      st.textContent = `${t("wrongArchive")} ${m.app} ≠ ${onlyFor}`; st.className = "hint bad";
      return;
    }
    const ok = await dialog().confirm(
      `${t("archiveHolds")}: ${m.app} — ${kindText(m.kind)}, ${t("archiveParts").replace("__N__", m.paths.length)}, ${m.os}, ${ltr(m.created)}`,
      { title: t("restoreFrom"), kind: "warning" });
    if (!ok) return;
    st.textContent = t("restoring"); st.className = "hint";
    st.textContent = await invoke("restore_archive", { path });
    st.className = "hint good";
    refresh(true);   // a restored profile export belongs back in the main list
  } catch (e) { st.textContent = String(e); st.className = "hint bad"; }
}
$("bRestore").onclick = () => restoreFromFile($("bStatus"));


/* ---------------------------------------------------------------- chats between clones
   Two kinds of app share this page. Codex (ChatGPT) and Antigravity keep their chats in one folder
   per clone, and the engine copies them. Claude is the odd one, and the rest of this note is it:
   The index files live inside a profile; the transcripts live in the real ~/.claude, OUTSIDE it.
   So a session is not a file to copy — the CLI mints new ids and duplicates the transcript, and
   this screen is a picker in front of that. */
let sess = [];
let toAccts = [];
const checked = new Set();   // survives filtering, so narrowing the list does not lose ticks

let chatApp = "Claude";
const ownChats = key => ["chatgpt", "antigravity", "grok build", "cursor", "deepseek harness", "hermes", "opencode"].includes(key);
const cloneNames = key => rows.filter(p => keyOf(p.app) === key).map(p => p.name);
const canMove = key => key === "claude" ? hasCli : ownChats(key) && cloneNames(key).length > 0;
const isClaude = () => keyOf(chatApp) === "claude";
const chatText = (key, to = "") => t(key).replaceAll("__A__", chatApp).replaceAll("__T__", to === "main" ? chatApp : to);
const chatsTitle = () => isClaude() ? t("sessionsTitle") : chatText("chatsTitle");

const placeName = n => n === "main" ? t("mainApp") : n;
function profileTargets() {
  // "main" is the unprofiled install; the rest are this machine's clones of the app.
  return ["main", ...cloneNames(keyOf(chatApp))];
}

function fillTargets() {
  const targets = profileTargets();
  const opts = targets.map(n => `<option value="${esc(n)}">${esc(placeName(n))}</option>`).join("");
  const from = $("sFrom"), to = $("sTo");
  const keepFrom = from.value, keepTo = to.value;
  from.innerHTML = opts; to.innerHTML = opts;
  from.value = targets.includes(keepFrom) ? keepFrom : "main";
  // Copies go into the account each side is signed into, so one place onto itself copies nothing.
  to.value = targets.includes(keepTo) ? keepTo : from.value;
  if (to.value === from.value) to.value = targets.find(n => n !== from.value) || "main";
}

const sessCount = n => count(n, "sessWord1", "sessWord2", "sessWord", "sessMany");
const shortId = id => id.split("/").map(x => x.slice(0, 8)).join("/");
function acctLabel(a) {
  const parts = [a.sessions ? sessCount(a.sessions) : t("emptyFolder")];
  if (a.last && a.last !== "-") parts.push(`${t("lastWord")} ${ltr(a.last.slice(0, 10))}`);
  if (a.live) parts.push(t("usedToday"));
  const first = (a.titles || "").split(" | ")[0];
  return `${parts.join(" · ")}${first ? ` — ${first}` : ""}  (${shortId(a.id)})`;
}
const acctOption = a => `<option value="${esc(a.id)}" title="${esc(a.titles)}">${esc(acctLabel(a))}</option>`;

function sessStatus(msg, kind = "") { const s = $("sStatus"); s.textContent = msg; s.className = "hint pad " + kind; }
const sessPicks = () => [...document.querySelectorAll("#sList input:checked")].map(i => i.value);
const visibleSess = () => { const f = $("sFromAcct").value; return f ? sess.filter(s => s.account === f) : sess; };

function updateCount() {
  const n = sessPicks().length, v = visibleSess().length;
  $("sCount").textContent = v ? `${n} / ${v} ${t("selected")}` : "";
  $("sAll").textContent = n === v && v ? t("selectNone") : t("selectAll");
}

function markNeed() {
  const sel = $("sToAcct");
  sel.classList.toggle("need", !sel.hidden && !sel.value);
  // the explanation matters only when an account choice is actually on screen
  $("sAcctNote").hidden = isClaude() && sel.hidden && $("sFromAcct").hidden;
  $("sAcctNote").textContent = isClaude() ? t("accountNote") : chatText("localOnly");
}

// Every read below can be overtaken by a newer one (switching profiles quickly). Picks are
// POSITIONS in a list, so a stale answer painting over a newer one would transfer the wrong
// sessions. Only the newest read of each kind may paint.
let sessSeq = 0, fromSeq = 0, toSeq = 0;

function renderSess() {
  markNeed();
  const box = $("sList"), list = visibleSess();
  const many = new Set(sess.map(s => s.account)).size > 1 && !$("sFromAcct").value;
  if (!list.length) {
    box.innerHTML = `<div class="empty">${esc(t("noSessionsIn"))} '${esc(placeName($("sFrom").value))}'</div>`;
    updateCount();
    return;
  }
  box.innerHTML = list.map(s => `<label class="srow">
      <input type="checkbox" value="${s.index}"${checked.has(String(s.index)) ? " checked" : ""}>
      <span class="st"><b>${esc(s.title)}</b><span>${esc(s.date)}${many ? ` · ${esc(shortId(s.account))}` : ""} · ${esc(s.cwd)}</span></span>
    </label>`).join("");
  box.querySelectorAll("input").forEach(i => {
    i.onchange = () => { i.checked ? checked.add(i.value) : checked.delete(i.value); updateCount(); };
  });
  updateCount();
}

async function loadSessions() {
  const box = $("sList"), from = $("sFrom").value;
  const mine = ++sessSeq;
  sess = []; checked.clear();
  box.innerHTML = `<div class="note m6">${esc(t("loadingSessions"))}</div>`;
  updateCount();
  try {
    const got = isClaude() ? await invoke("claude_sessions", { profile: from })
      : (await invoke("app_chats", { app: chatApp, profile: from })).map(c => ({
          index: c.id, title: c.title || t("untitled"), account: "", cwd: c.folder,
          date: [c.updated ? ltr(new Date(c.updated * 1000 - new Date().getTimezoneOffset() * 6e4).toISOString().slice(0, 16).replace("T", " ")) : "", c.archived ? t("archived") : ""].filter(Boolean).join(" · "),
        }));
    if (mine !== sessSeq) return;
    sess = got;
  } catch (e) {
    if (mine !== sessSeq) return;
    // The CLI failing and the profile being empty are different facts, and this says which.
    box.innerHTML = `<div class="hint bad m6">${esc(String(e))}</div>`;
    return;
  }
  renderSess();
}

async function loadFromAccounts() {
  if (!isClaude()) { fromSeq++; $("sFromAcct").hidden = true; $("sFromAcct").value = ""; return markNeed(); }
  const mine = ++fromSeq, sel = $("sFromAcct"), keep = sel.value;
  let accts = [];
  try { accts = await invoke("claude_accounts", { profile: $("sFrom").value }); } catch (_) { accts = []; }
  if (mine !== fromSeq) return;
  // Claude shows only the signed-in account, so that is the only one offered. Folders of accounts
  // signed out of long ago stay on disk; listing them made people guess between hex ids.
  const cur = accts.find(a => a.current);
  if (cur) {
    sel.innerHTML = acctOption(cur); sel.value = cur.id; sel.hidden = true;
    markNeed(); return renderSess();
  }
  const holding = accts.filter(a => a.sessions);
  sel.innerHTML = `<option value="">${esc(t("allAccounts"))}</option>` + holding.map(acctOption).join("");
  sel.value = holding.some(a => a.id === keep) ? keep : "";
  sel.hidden = holding.length <= 1;   // one account holding sessions: nothing to filter by
  markNeed();
  renderSess();
}

async function loadToAccounts() {
  if (!isClaude()) { toSeq++; toAccts = []; $("sToAcct").hidden = true; $("sToAcct").value = ""; return markNeed(); }
  const mine = ++toSeq, sel = $("sToAcct"), keep = sel.value;
  let accts = [];
  try { accts = await invoke("claude_accounts", { profile: $("sTo").value }); } catch (_) { accts = []; }
  if (mine !== toSeq) return;
  const cur = accts.find(a => a.current);
  if (cur) accts = [cur];
  toAccts = accts;
  if (accts.length <= 1) {
    sel.innerHTML = accts.map(acctOption).join("");
    sel.value = accts.length ? accts[0].id : "";
    sel.hidden = true;
  } else {
    // Pre-picked only on evidence: the one folder the RUNNING Claude of that install has written
    // since it started. Never by recency or by where a session was created — that guess sent 56
    // copies into the other organisation's folder, where the app does not look.
    sel.innerHTML = `<option value="">${esc(t("chooseAccount"))}</option>` + accts.map(acctOption).join("");
    const live = accts.filter(a => a.live);
    sel.value = accts.some(a => a.id === keep) ? keep : (live.length === 1 ? live[0].id : "");
    sel.hidden = false;
  }
  markNeed();
}

// The apps whose sessions can be moved, as tiles or rows like the apps list. Nothing is done from
// here: a tile, a row and its button all open the app's own page.
const movable = () => catalogue().filter(a => canMove(a.key));
const sessTile = a => `<div class="tile"><button class="open" data-chat="${esc(a.key)}">${iconHtml(a)}<span class="cap"><b title="${esc(a.name)}">${esc(a.name)}</b><span>${appSub(a)}</span></span></button></div>`;
const sessRow = a => `<div class="group"><div class="lrow app"><button class="who" data-chat="${esc(a.key)}">${iconHtml(a, 1)}<span class="txt"><b>${esc(a.name)}</b><span class="sub">${appSub(a)}</span></span></button>
  ${btnOr("go", `data-chat="${esc(a.key)}"`, "chat", "convBtn")}</div></div>`;
function renderSessApps() {
  const all = movable(), q = $("q").value.trim().toLowerCase(), box = $("sApps"), keep = box.scrollTop;
  const list = all.filter(a => !q || a.name.toLowerCase().includes(q));
  if (list.length) box.innerHTML = view === "grid" ? `<div class="grid">${list.map(sessTile).join("")}</div>` : list.map(sessRow).join("");
  else if (all.length) box.innerHTML = `<div class="empty"><b>${esc(t("noMatch"))}</b></div>`;
  else box.innerHTML = `<div class="empty">${svg("chat")}<b>${esc(t(ready ? "noChatApps" : "scanning"))}</b>${ready ? esc(t("noChatAppsB")) : ""}</div>`;
  box.scrollTop = keep;
  loadIcons(list);
}
function sessHead() {
  const a = appBy(keyOf(chatApp)) || { key: keyOf(chatApp), name: chatApp, clones: [] };
  $("sHead").innerHTML = `${iconHtml(a, 1)}<div><h2>${esc(a.name)}</h2><p>${esc(t("sessionsNote"))}</p></div>`;
  loadIcons([a]);
}
function openChats(app, from) {
  // the page grows out of the tile or row that was pressed
  const at = page === "sessions" && $("sApps").querySelector(`[data-chat="${CSS.escape(keyOf(app))}"]`)?.closest(".tile,.group")?.getBoundingClientRect();
  const st = $("stage").getBoundingClientRect();
  $("transfer").dataset.at = "";
  go("transfer", null, at ? { x: at.left + at.width / 2 - st.left, y: at.top + at.height / 2 - st.top } : "in");
  sessStatus(""); hideToast(); xferButton("");
  chatApp = app;
  sessHead();
  for (const id of ["sImport", "sExport"]) $(id).hidden = !isClaude();
  fillTargets();
  if (from) {
    $("sFrom").value = from;
    if (!isClaude()) $("sTo").value = "main";
    else if ($("sTo").value === from) $("sTo").value = profileTargets().find(n => n !== from) || "main";
  }
  lastFrom = $("sFrom").value; lastTo = $("sTo").value;
  loadSessions(); loadFromAccounts(); loadToAccounts();
}
$("chatsBtn").onclick = () => { place("sessions"); render(); };

// Picking the same clone twice swaps the sides: there is nothing to copy onto itself.
let lastFrom = "main", lastTo = "main";
function keepApart(changed) {
  const from = $("sFrom"), to = $("sTo");
  if (from.value === to.value) (changed === from ? to : from).value = changed === from ? lastFrom : lastTo;
  lastFrom = from.value; lastTo = to.value;
}
$("sFrom").onchange = () => { sessStatus(""); keepApart($("sFrom")); loadSessions(); loadFromAccounts(); };
$("sTo").onchange = () => {
  const was = lastFrom;
  sessStatus(""); keepApart($("sTo"));
  if ($("sFrom").value !== was) { loadSessions(); loadFromAccounts(); }
  loadToAccounts();
};
$("sFromAcct").onchange = () => renderSess();
$("sToAcct").onchange = () => { sessStatus(""); markNeed(); };
$("sAll").onclick = () => {
  const on = sessPicks().length !== visibleSess().length;
  document.querySelectorAll("#sList input").forEach(i => { i.checked = on; on ? checked.add(i.value) : checked.delete(i.value); });
  updateCount();
};

// The Transfer button tells what happened itself: Copying… → Copied, then back. What to do next
// comes as a short card from below, not as a paragraph under the list.
let btnTimer = 0, toastTimer = 0;
function xferButton(state) {
  const b = $("sTransfer");
  clearTimeout(btnTimer);
  b.classList.remove("busy", "done");
  b.disabled = state === "busy";
  if (state === "busy") { b.classList.add("busy"); b.textContent = t("copyingBtn"); }
  else if (state === "done") {
    b.classList.add("done"); b.textContent = t("copiedBtn");
    btnTimer = setTimeout(() => xferButton(""), 2400);
  } else b.textContent = t("transfer");
}
function toast(msg, action) {
  const box = $("sToast");
  clearTimeout(toastTimer);
  box.querySelector("span").textContent = msg;
  const b = box.querySelector("button");
  b.hidden = !action;
  if (action) { b.textContent = action.label; b.onclick = () => { hideToast(); action.run(); }; }
  box.hidden = false;
  requestAnimationFrame(() => box.classList.add("on"));
  toastTimer = setTimeout(hideToast, 7000);
}
function hideToast() {
  const box = $("sToast");
  clearTimeout(toastTimer);
  box.classList.remove("on");
  setTimeout(() => { if (!box.classList.contains("on")) box.hidden = true; }, 260);
}
// "Restart" only where it means something: a clone of this app that is running now.
function restartAction(to) {
  const p = rows.find(r => keyOf(r.app) === keyOf(chatApp) && r.name === to);
  if (!p || !p.running) return null;
  return { label: t("restartBtn"), run: async () => {
    try {
      if (await invoke("stop_profile", { app: p.app, name: p.name })) await invoke("launch_profile", { app: p.app, name: p.name });
      else toast(`${p.name} ${t("notExit")}`);
    } catch (e) { sessStatus(String(e), "bad"); }
    setTimeout(() => refresh(), 2500);
  } };
}

// Nothing is replaced and the originals stay, so this asks nothing first.
async function moveChats(from, to, ids) {
  if (from === to) return sessStatus(chatText("needClone"), "bad");
  const app = chatApp;
  xferButton("busy");
  try {
    const r = await invoke("copy_chats", { app, from, to, ids });
    if (!r) { xferButton(""); return sessStatus(chatText("closeFirst", to), "bad"); }
    xferButton(r.copied ? "done" : "");
    toast([r.copied && t("chatsCopied").replace("__N__", r.copied), r.skipped && t("chatsSkipped").replace("__N__", r.skipped),
      r.copied && chatText("openDest", to)].filter(Boolean).join(" "));
  } catch (e) { xferButton(""); sessStatus(String(e), "bad"); }
}

$("sTransfer").onclick = async () => {
  const from = $("sFrom").value, to = $("sTo").value, picks = sessPicks();
  const toAcct = $("sToAcct").value;
  if (!picks.length) return sessStatus(t("pickSome"), "bad");
  if (!isClaude()) return moveChats(from, to, picks);
  if ((from === to || toAccts.length > 1) && !toAcct) { markNeed(); return sessStatus(t("pickAccount"), "bad"); }
  if (from === to && picks.every(ix => (sess.find(s => String(s.index) === ix) || {}).account === toAcct)) {
    return sessStatus(t("alreadyThere"), "bad");
  }
  // Only a hand-picked account folder (when the signed-in one could not be read) is confirmed first:
  // the signed-in account is where the person already expects the copies, and nothing is replaced.
  if (toAccts.length > 1) {
    const target = toAccts.find(a => a.id === toAcct);
    const ok = await dialog().confirm(t("confirmTransferAcct").replace("__N__", picks.length).replace("__T__", to).replace("__A__", acctLabel(target)),
      { title: chatsTitle(), kind: "warning" });
    if (!ok) return;
  }
  sessStatus("");
  xferButton("busy");
  try {
    await invoke("transfer_sessions", { from, to, picks: picks.join(","), toAccount: toAcct || null });
    xferButton("done");
    toast(t("copiedRestart").replace("__N__", picks.length).replace("__T__", placeName(to)), restartAction(to));
    checked.clear(); renderSess(); loadToAccounts();
  } catch (e) { xferButton(""); sessStatus(String(e), "bad"); }
};

$("sExport").onclick = async () => {
  const from = $("sFrom").value, picks = sessPicks();
  if (!picks.length) return sessStatus(t("pickSome"), "bad");
  try {
    const out = await dialog().save({
      title: t("saveSessions"),
      defaultPath: `multiplace-claude-${from.replace(/[^A-Za-z0-9._-]/g, "-")}-${stamp()}.tar.gz`,
      filters: [{ name: "MultiPlace sessions", extensions: ["gz", "tar.gz"] }],
    });
    if (!out) return;
    sessStatus(t("exporting"));
    const msg = await invoke("export_sessions", { profile: from, out, picks: picks.join(",") });
    sessStatus(msg.trim(), "good");
    say(t("sessionsPrivacy"));
  } catch (e) { sessStatus(String(e), "bad"); }
};

$("sImport").onclick = async () => {
  const to = $("sTo").value;
  try {
    const file = await dialog().open({
      title: t("chooseSessionFile"), multiple: false,
      filters: [{ name: "MultiPlace sessions", extensions: ["gz", "tar.gz"] }],
    });
    if (!file) return;
    const ok = await dialog().confirm(t("confirmImport").replace("__T__", to),
      { title: chatsTitle(), kind: "warning" });
    if (!ok) return;
    sessStatus(t("importing"));
    await invoke("import_sessions", { profile: to, file });
    sessStatus("");
    toast(t("importedRestart").replace("__T__", placeName(to)), restartAction(to));
  } catch (e) { sessStatus(String(e), "bad"); }
};

/* ---------------------------------------------------------------- trash */
async function updateTrashBadge() {
  try {
    const n = await invoke("trash_count");
    const b = $("trashBadge");
    b.textContent = n > 99 ? "99+" : String(n);
    b.hidden = n === 0;
  } catch (_) {}
}

let trashItems = [];
function trashStatus(msg, kind = "") { const s = $("trashStatus"); s.textContent = msg; s.className = "hint pad " + kind; }

function trashRow(it, i) {
  const when = it.deleted_at ? `${t("deletedWord")} ${ltr(it.deleted_at)}` : "";
  let icon = svg("file"), title = it.id, bits = [];
  if (it.kind === "profile") {
    icon = svg("copy"); title = `${it.app || t("unknownApp")} · ${it.name || it.id}`; bits = [t("kProfile")];
  } else if (it.kind === "sessions") {
    icon = svg("chat"); title = `${it.sessions} ${t("kSessions")}`;
    if (it.titles.length) bits = [it.titles.slice(0, 3).join(", ") + (it.sessions > 3 ? "…" : "")];
  } else if (it.kind === "replaced") {
    icon = svg("undo"); title = it.app ? `${t("kReplaced")} · ${it.app}` : t("kReplaced");
  } else {
    bits = [t("kOther")];
  }
  if (when) bits.push(when);
  bits.push(human(it.bytes));
  return `<div class="arow">
      <span class="kind ${esc(it.kind)}">${icon}</span>
      <span class="n"><b title="${esc(it.id)}">${esc(title)}</b><span>${esc(bits.join(" · "))}</span></span>
      ${it.restorable ? btnOr("ghost", `data-restore="${i}"`, "undo", "restore") : ""}
      ${btnOr("ghost del", `data-erase="${i}"`, "bin", "delete")}
    </div>`;
}

// `keep` = the rows stay until the new list is in, so the page does not blink.
async function loadTrash(keep = false) {
  const box = $("trashList");
  if (!keep) box.innerHTML = `<div class="empty">${esc(t("readingTrash"))}</div>`;
  try { trashItems = await invoke("trash_list"); }
  catch (e) { box.innerHTML = `<div class="hint bad">${esc(String(e))}</div>`; return; }
  $("trashEmpty").disabled = !trashItems.length;
  if (!trashItems.length) { box.innerHTML = `<div class="empty">${svg("bin")}${esc(t("trashEmptyNow"))}</div>`; updateTrashBadge(); return; }
  box.innerHTML = trashItems.map(trashRow).join("");
  if (!keep) stagger(box, ".arow", 18, 10);
  box.querySelectorAll("[data-restore]").forEach(b => { b.onclick = () => restoreTrash(trashItems[+b.dataset.restore]); });
  box.querySelectorAll("[data-erase]").forEach(b => { b.onclick = () => eraseTrash(trashItems[+b.dataset.erase], b); });
  updateTrashBadge();
}

async function restoreTrash(it) {
  try {
    const to = await invoke("trash_restore", { id: it.id });
    trashStatus(`${t("restoredTo")} ${to}`, "good");
    await loadTrash();
    refresh(true);   // the restored profile belongs back in the main list
  } catch (e) { trashStatus(String(e), "bad"); }
}

// Erasing cannot be undone, so it is the one thing here that asks first. Resolves to true or false.
let answer = () => {};
function ask(title, body, yes) {
  closeMenus(); hideTip();
  const bd = $("bdAsk"), was = document.activeElement;
  answer(false);
  $("askTitle").textContent = title; $("askBody").textContent = body; $("askYes").textContent = yes;
  bd.classList.add("open");
  $("askNo").focus({ preventScroll: true });
  return new Promise(done => {
    answer = ok => { answer = () => {}; bd.classList.remove("open"); was?.focus?.({ preventScroll: true }); done(ok); };
  });
}
$("askNo").onclick = () => answer(false);
$("askYes").onclick = () => answer(true);
$("bdAsk").onclick = e => { if (e.target === $("bdAsk")) answer(false); };

async function eraseTrash(it, btn) {
  const row = btn.closest(".arow"), name = row.querySelector(".n b").textContent;
  if (!await ask(t("eraseTitle"), t(it.kind === "profile" ? "eraseProfile" : "eraseItem").replace("__N__", name), t("eraseBtn"))) return;
  row.querySelectorAll("button").forEach(b => { b.disabled = true; });
  say("");
  try {
    await invoke("trash_delete", { id: it.id });
    trashStatus(`${t("erased")} ${name}`, "good");
    await fold(row);
  } catch (e) { trashStatus(String(e), "bad"); }
  await loadTrash(true);
}

$("trashBtn").onclick = () => { place("trash"); trashStatus(""); loadTrash(); };
$("trashEmpty").onclick = async () => {
  if (!trashItems.length) return;
  const total = trashItems.reduce((a, it) => a + it.bytes, 0);
  if (!await ask(t("emptyTrash"), t("emptyConfirm").replace("__N__", trashItems.length).replace("__S__", human(total)), t("eraseBtn"))) return;
  try {
    const msg = await invoke("trash_empty");
    trashStatus(`${t("emptied")} ${msg}`, "good");
    await loadTrash();
  } catch (e) { trashStatus(String(e), "bad"); await loadTrash(); }
};

$("bRescan").onclick = () => { appSizeCache.clear(); loadApps(true); };
$("advBtn").onclick = () => { place("tools"); $("bStatus").textContent = ""; loadApps(); };

/* ---------------------------------------------------------------- boot */
if (TRAY) {
  for (const [id, ic, key, cls] of [["new", "plus", "newClone", "solid"], ["bRestore", "file", "restoreFrom", ""], ["sImport", "file", "importFile", ""], ["trashEmpty", "bin", "emptyTrash", "del"]]) {
    const b = $(id);
    b.className = `icon ${cls}`; b.innerHTML = svg(ic); b.dataset.tip = key; b.removeAttribute("data-i18n");
  }
  // The beak points at the icon, wherever the panel had to stand to fit the screen.
  const beakAt = x => { if (x) document.documentElement.style.setProperty("--bx", `${x}px`); };
  document.documentElement.classList.toggle("beaked", isMac);
  invoke("panel_beak").then(beakAt).catch(() => {});
  // the panel itself is faded by the system; its rows settle in after it
  window.__TAURI__.event?.listen("panel-open", e => { beakAt(e.payload); syncPrefs(); if (page === "home") enter($("list"), 0, -8); });
}
(async () => {
  loadPrefs(); applyLang(); syncPrefs();
  // Profiles are quick to list and come first; finding installed apps takes longer and fills in after.
  await refresh(true);
  scanApps();
  try { hasCli = await invoke("advanced_available"); } catch (_) {}
  render();   // which apps have sessions to move depends on it
  updateTrashBadge();
  try {
    if (!(await invoke("in_start_menu")) && navigator.userAgent.includes("Windows")) $("pin").hidden = false;
  } catch (_) {}
})();
$("refresh").onclick = () => {
  const b = $("refresh");
  b.classList.add("spin"); hideTip();
  sizeCache.clear();          // the one place sizes are measured again
  Promise.all([refresh(true), scanApps()]).finally(() => setTimeout(() => b.classList.remove("spin"), 350));
};
$("openMain").onclick = () => invoke("open_main");
$("quitApp").onclick = () => invoke("quit_app");
$("pin").onclick = async () => {
  try { await invoke("add_to_start_menu"); $("pin").hidden = true; say(t("addedStart"), "ok"); }
  catch (e) { say(e, "err"); }
};
// Keeps the running state true when a clone is launched or quit outside this window. Skipped while
// a dialog or menu is open, an action is in flight, or nobody is looking.
setInterval(() => {
  if (busy || menuFor || document.querySelector(".backdrop.open")) return;
  if (document.hidden || !document.hasFocus()) return;
  refresh();
}, 5000);
window.addEventListener("focus", () => { syncPrefs(); if (!busy) refresh(); });
