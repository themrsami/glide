import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { pick as open } from "./picker";
import { Field } from "./field";
import { $, base, button, call, Card, DONE, el, failureList, files, fold, isLive, items, num, size, span, syncCards, toast, toFolder, useLook, type Failure, type Job, type Settings, type Update } from "./jobs";

const cards = new Map<number, Card>();
const expanded = new Set<number>();
let pastKey = "";
let closeTimer = 0;
let inside = false;
let settings: Settings = { isDefault: true, openFolders: false, policy: "ask", autoClose: true, theme: "system", accent: "petrol", viewer: true };
let staged: string[] = [];
/** Serial number of the clipboard when the staged files came from a cut. */
let cutSeq: number | null = null;
let last: Update = { jobs: [], autoShown: false };

function render(u: Update) {
  last = u;
  syncCards(cards, $("active"), u.jobs);
  const past = u.jobs.filter((j) => !isLive(j)).reverse();
  const key = JSON.stringify(past);
  if (key !== pastKey) {
    pastKey = key;
    $("rows").replaceChildren(...past.map(row));
    $("past").hidden = !past.length;
  }
  layout();

  clearTimeout(closeTimer);
  const clean = u.jobs.length > 0 && u.jobs.every((j) => j.state === "done" && !j.failed);
  if (u.autoShown && settings.autoClose && clean && !inside && !staged.length) {
    closeTimer = setTimeout(() => invoke("hide"), 2200);
  }
}

function layout() {
  const live = cards.size > 0;
  $("stage").hidden = !staged.length;
  $("drop").hidden = !!staged.length;
  $("drop").classList.toggle("small", live);
  $("nudge").hidden = settings.isDefault || live || !!staged.length;
}

function row(j: Job) {
  const off = j.state === "cancelled";
  const r = el("div", `done${j.failed || j.fatal ? " bad" : off ? " off" : ""}`);
  const top = el("div", "done-top");
  const main = el("div", "done-main");
  main.append(el("div", "cut", toFolder(j) ? `${j.title} to ${base(j.dest)}` : j.title));
  const info = el("div", "dim cut");
  const verb = DONE[j.op];
  const count = toFolder(j) || j.op === "delete" ? files : items;
  if (j.fatal) info.append(el("span", "why", j.fatal));
  else if (off) info.append(`Cancelled, ${count(j.doneFiles)} ${verb}`);
  else {
    info.append(`${count(j.doneFiles)}${j.doneBytes ? `, ${size(j.doneBytes)}` : ""} ${toFolder(j) ? "" : `${verb} `}in ${span(j.seconds)}`);
    if (j.skipped) info.append(`, ${num.format(j.skipped)} skipped`);
    if (j.failed) info.append(", ", el("span", "why", `${num.format(j.failed)} not ${verb}`));
  }
  main.append(info);
  top.append(el("span", "dot"), main);
  const link = (t: string, f: () => void) => {
    const b = el("button", "link", t);
    b.onclick = f;
    top.append(b);
  };
  if (j.failed) {
    link(expanded.has(j.id) ? "Hide" : "Details", () => {
      expanded.has(j.id) ? expanded.delete(j.id) : expanded.add(j.id);
      pastKey = "";
      render(last);
    });
    if (j.retryable) link("Retry", () => call("act", { id: j.id, action: "retry" }));
  }
  link("Open", () => call("reveal", { id: j.id }));
  r.append(top);
  if (j.failed && expanded.has(j.id)) {
    call<Failure[]>("failures", { id: j.id }).then((f) => {
      r.append(failureList(f, j.failed));
      const stuck = f.filter((x) => x[1].startsWith("Can't go")).map((x) => x[0]);
      if (j.op === "recycle" && stuck.length) {
        const b = el("button", "link", "Delete permanently");
        b.onclick = () => askDelete(stuck);
        r.append(b);
      }
    });
  }
  return r;
}

/* Permanent delete, asked for by Shift+Delete in Explorer */

let doomed: string[] = [];
function askDelete(paths: string[]) {
  doomed = paths;
  $("doom-title").textContent = `Delete ${paths.length === 1 ? base(paths[0]) : items(paths.length)} permanently?`;
  flip(false);
  $("doom").hidden = false;
  $("doom-yes").focus();
}
$("doom-no").onclick = () => ($("doom").hidden = true);
$("doom-yes").onclick = () => {
  $("doom").hidden = true;
  call("delete", { paths: doomed, permanent: true });
};
listen<string[]>("confirm", (e) => askDelete(e.payload));

/* Choosing what to copy and where */

let dest = "";
let moving = false;
const recents = (): string[] => JSON.parse(localStorage.getItem("recents") ?? "[]");

function stage(paths: string[]) {
  if (!paths.length) return;
  staged = [...new Set([...staged, ...paths])];
  dest ||= recents()[0] ?? "";
  $("prefs").hidden = true;
  $("home").hidden = false;
  drawStage();
}

function drawStage() {
  $("stage-title").textContent = staged.length === 1 ? base(staged[0]) : `${staged.length} items`;
  $("stage-sub").textContent = staged.length === 1 ? staged[0] : staged.map(base).join(", ");
  const list = [...new Set([dest, ...recents()].filter(Boolean))].slice(0, 4);
  const more = el("button", "dest more", "Choose a folder");
  more.onclick = async () => {
    const d = await open({ directory: true, title: "Choose the destination" });
    if (d) (dest = d), drawStage();
  };
  $("dests").replaceChildren(
    ...list.map((p) => {
      const b = el("button", "dest");
      b.setAttribute("role", "radio");
      b.setAttribute("aria-checked", String(p === dest));
      b.append(el("span", "cut", base(p)), el("span", "dim cut", p));
      b.onclick = () => ((dest = p), drawStage());
      return b;
    }),
    more,
  );
  $("op-copy").setAttribute("aria-checked", String(!moving));
  $("op-move").setAttribute("aria-checked", String(moving));
  $("go").textContent = moving ? "Move" : "Copy";
  $<HTMLButtonElement>("go").disabled = !dest;
  layout();
}

$("op-copy").onclick = () => ((moving = false), drawStage());
$("op-move").onclick = () => ((moving = true), drawStage());
let pressed: string[] | null = null;
const discard = () => ((staged = []), (cutSeq = null), (moving = false), layout());
$("stage-x").onclick = discard;
$("go").onclick = async () => {
  const sources = staged;
  try {
    await invoke("start", { sources, dest, moving, seq: cutSeq, sure: pressed === sources });
  } catch (e) {
    const [, need, free] = /^no-room\|(\d+)\|(\d+)$/.exec(String(e))?.map(Number) ?? [];
    if (!need) throw toast(e === "needs-admin" ? "Windows protects this folder. Paste there from Glide's file window, which can ask for permission" : String(e)), e;
    // Pressed once more, it goes ahead.
    pressed = sources;
    return toast(`Not enough room: this takes ${size(need)} and only ${size(free)} is free. Press ${moving ? "Move" : "Copy"} again to try anyway`);
  }
  localStorage.setItem("recents", JSON.stringify([...new Set([dest, ...recents()])].slice(0, 4)));
  discard();
};
const pick = async (directory: boolean) => {
  const p = await open({ multiple: true, directory });
  if (p) stage(p as string[]);
};
$("pick-files").onclick = () => pick(false);
$("pick-folder").onclick = () => pick(true);

/* Settings */

const POLICIES = [["ask", "Ask me"], ["replace", "Replace it"], ["skip", "Skip it"], ["both", "Keep both"], ["newer", "Replace if newer"]];
$("policies").append(
  ...POLICIES.map(([v, t]) => {
    const l = el("label");
    const i = el("input") as HTMLInputElement;
    Object.assign(i, { type: "radio", name: "policy", value: v });
    i.onchange = () => save({ policy: v });
    l.append(i, t);
    return l;
  }),
);
const pickers = (id: string, key: "theme" | "accent", all: string[][]) =>
  $(id).append(
    ...all.map(([v, t]) => {
      const b = el("button", "", key === "theme" ? t : "");
      b.setAttribute("role", "radio");
      b.setAttribute("aria-label", t);
      b.title = key === "accent" ? t : "";
      b.dataset[key] = b.dataset.v = v;
      b.onclick = () => save({ [key]: v });
      return b;
    }),
  );
pickers("themes", "theme", [["system", "Same as Windows"], ["light", "Light"], ["dark", "Dark"]]);
pickers("accents", "accent", [["petrol", "Petrol"], ["moss", "Moss"], ["slate", "Slate blue"], ["plum", "Plum"], ["clay", "Clay"], ["graphite", "Graphite"]]);
listen<Settings>("settings", (e) => ((settings = e.payload), drawSettings()));
async function save(p: Partial<Settings>) {
  const next = { ...settings, ...p };
  try {
    await call("save_settings", { settings: next });
    settings = next;
  } finally {
    drawSettings();
  }
}
function drawSettings() {
  $<HTMLInputElement>("set-default").checked = settings.isDefault;
  $<HTMLInputElement>("set-auto").checked = settings.autoClose;
  $<HTMLInputElement>("set-verify").checked = !!settings.verify;
  $<HTMLInputElement>("set-photos").checked = !!settings.photoWords;
  $<HTMLInputElement>("set-history").checked = !!settings.history;
  if (!$("prefs").hidden) drawDetails();
  $<HTMLInputElement>("set-open").checked = settings.openFolders;
  $<HTMLInputElement>("set-taskbar").checked = settings.taskbar ?? settings.openFolders;
  $<HTMLInputElement>("set-viewer").checked = settings.viewer;
  $<HTMLInputElement>("set-clip").checked = !!settings.clipboard;
  $<HTMLInputElement>("set-dock").checked = settings.dock !== false;
  $<HTMLInputElement>("set-space").checked = settings.space !== false;
  $<HTMLInputElement>("set-winv").checked = !!settings.clipboard && !!settings.winV;
  $<HTMLInputElement>("set-winv").disabled = !settings.clipboard;
  useLook(settings);
  for (const [id, v] of [["themes", settings.theme], ["accents", settings.accent]]) for (const b of $(id).children) b.setAttribute("aria-checked", String((b as HTMLElement).dataset.v === v));
  document.querySelectorAll<HTMLInputElement>("[name=policy]").forEach((i) => (i.checked = i.value === settings.policy));
  layout();
}
$("set-default").onchange = () => save({ isDefault: $<HTMLInputElement>("set-default").checked });
$("set-taskbar").onchange = () => save({ taskbar: $<HTMLInputElement>("set-taskbar").checked });
$("set-open").onchange = () => save({ openFolders: $<HTMLInputElement>("set-open").checked });
$("set-viewer").onchange = () => save({ viewer: $<HTMLInputElement>("set-viewer").checked });
$("set-dock").onchange = () => save({ dock: $<HTMLInputElement>("set-dock").checked });
$("set-space").onchange = () => save({ space: $<HTMLInputElement>("set-space").checked });
$("set-clip").onchange = () => save({ clipboard: $<HTMLInputElement>("set-clip").checked });
$("set-winv").onchange = () => save({ winV: $<HTMLInputElement>("set-winv").checked });
/** Folders whose files keep their earlier versions. */
async function historySettings(host: HTMLElement, s: Settings, save: (p: Partial<Settings>) => Promise<unknown>) {
  const [folders, files, bytes] = await invoke<[string[], number, number]>("history_state");
  host.hidden = !s.history && !files;
  const more = el("div", "held");
  heldFiles(more, s, files, bytes, save);
  host.replaceChildren(
    ...folders.map((f) => {
      const b = button("", "chip", () => save({ historyIn: folders.filter((x) => x !== f) }));
      b.append(el("span", "cut", base(f)), el("span", "x", "×"));
      b.title = `Stop keeping versions in ${f}`;
      return b;
    }),
    button("Add a folder", "chip add", async () => {
      const f = await open({ directory: true });
      if (typeof f === "string" && !folders.some((x) => `${f}\\`.toLowerCase().startsWith(`${x}\\`.toLowerCase()))) save({ historyIn: [...folders, f] });
    }),
    more,
  );
}
/** How much room the versions take, whose they are, and cleaning up. */
interface Held { path: string; count: number; size: number; time: number; gone: boolean }
let heldOpen = false;
async function heldFiles(host: HTMLElement, s: Settings, files: number, bytes: number, save: (p: Partial<Settings>) => Promise<unknown>) {
  const l = await invoke<Held[]>("history_files");
  const room = el("div", "seg");
  room.setAttribute("role", "radiogroup");
  room.setAttribute("aria-label", "The most room they may take");
  for (const [mb, t] of [[512, "500 MB"], [1024, "1 GB"], [2048, "2 GB"], [5120, "5 GB"], [10240, "10 GB"]] as [number, string][]) {
    const b = button(t, "", () => save({ historyRoom: mb }));
    b.setAttribute("role", "radio");
    b.setAttribute("aria-checked", String((s.historyRoom ?? 2048) === mb));
    room.append(b);
  }
  const top = el("div", "held-row");
  top.append(el("span", "dim", "Use at most"), room);
  const old = l.reduce((n, h) => n + h.size, 0);
  const sum = el("div", "held-row");
  sum.append(el("span", "dim", files ? `${size(bytes)} used for ${num.format(files)} ${files === 1 ? "file" : "files"}${old ? `, ${size(old)} of it earlier versions` : ""}` : "Nothing is kept yet"));
  if (s.history ? l.length : files) {
    const b = button(s.history ? "Delete earlier versions" : "Delete all that was kept", "btn", async () => {
      if (!b.dataset.sure) return void ((b.dataset.sure = "1"), (b.textContent = `Delete ${size(s.history ? old : bytes)} for good?`));
      await call("history_clear");
      toast("Cleaned up. Your files themselves were not touched");
      drawDetails();
    });
    sum.append(b);
  }
  const d = fold("held-list", "Files with earlier versions", heldOpen, (v) => ((heldOpen = v), layout()));
  for (const h of l.slice(0, 60)) {
    const r = el("div", "held-file");
    const n = el("div", "held-name");
    const where = el("div", "held-where dim");
    // The nearest two folders tell files with the same name apart.
    const way = h.path.split("\\").slice(0, -1);
    where.append(...(h.gone ? [el("span", "", "Gone from")] : []), el("span", "cut", way.slice(-2).join("\\")));
    n.append(el("div", "cut", base(h.path)), where);
    n.title = h.path;
    const much = el("div", "held-much dim num");
    much.append(el("div", "", `${num.format(h.count)} ${h.count === 1 ? "version" : "versions"}`), el("div", "", size(h.size)));
    const x = button("Delete", "link", async () => {
      if (!x.dataset.sure) return void ((x.dataset.sure = "1"), (x.textContent = "Sure?"));
      await call("version_drop", { path: h.path, ids: null });
      drawDetails();
    });
    r.append(n, much, x);
    d.append(r);
  }
  if (l.length > 60) d.append(el("p", "dim", `and ${num.format(l.length - 60)} smaller ones`));
  host.replaceChildren(...(s.history ? [top] : []), sum, ...(l.length ? [d] : []));
  layout();
}
async function drawDetails() {
  historySettings($("history"), settings, save).then(layout);
  const [read, left] = await invoke<[number, number]>("photo_state");
  $("photo-state").textContent = settings.photoWords && read ? `${num.format(read)} read${left ? `, ${num.format(left)} to go` : ""}` : "";
}
$("set-history").onchange = () => save({ history: $<HTMLInputElement>("set-history").checked });
$("set-photos").onchange = () => save({ photoWords: $<HTMLInputElement>("set-photos").checked });
$("set-verify").onchange = () => save({ verify: $<HTMLInputElement>("set-verify").checked });
$("set-auto").onchange = () => save({ autoClose: $<HTMLInputElement>("set-auto").checked });
$("nudge-on").onclick = () => save({ isDefault: true }).then(() => toast("Ctrl+V and Delete now use Glide"));
const flip = (prefs: boolean) => (($("prefs").hidden = !prefs), ($("home").hidden = prefs));
$("gear").onclick = () => (flip(!!$("prefs").hidden), $("prefs").hidden || drawDetails());
$("back").onclick = () => flip(false);
$("clear").onclick = () => call("clear");

/* Window */

const win = getCurrentWindow();
$("min").onclick = () => win.minimize();
$("close").onclick = () => win.close();
document.addEventListener("pointerenter", () => ((inside = true), clearTimeout(closeTimer)));
document.addEventListener("pointerleave", () => ((inside = false), render(last)));
document.addEventListener("contextmenu", (e) => e.preventDefault());

async function paste() {
  const c = await call<[string[], boolean, number] | null>("clip_read");
  if (!c) return toast("There are no files on the clipboard to paste");
  staged = [];
  moving = c[1];
  cutSeq = c[1] ? c[2] : null;
  stage(c[0]);
}
async function clip(cut: boolean) {
  if (!staged.length) return toast(`Choose some files first, then press Ctrl+${cut ? "X" : "C"}`);
  await call("clip_write", { files: staged, cut });
  const what = staged.length === 1 ? base(staged[0]) : `${staged.length} items`;
  toast(`${what} ${cut ? "cut" : "copied"}. Paste in any folder`);
}
const hold = () => {
  const j = last.jobs.filter(isLive)[0];
  if (j && j.state !== "waiting") call("act", { id: j.id, action: j.state === "paused" ? "resume" : "pause" });
};

const KEYS: Record<string, (() => unknown) | undefined> = {
  "ctrl+v": paste,
  "shift+insert": paste,
  "ctrl+c": () => clip(false),
  "ctrl+insert": () => clip(false),
  "ctrl+x": () => clip(true),
  "ctrl+o": () => pick(false),
  "ctrl+shift+o": () => pick(true),
  "ctrl+,": () => flip(!!$("prefs").hidden),
  "ctrl+w": () => win.close(),
  delete: () => staged.length && discard(),
  enter: () => staged.length && dest && $("go").click(),
  " ": hold,
  escape: () => (!$("doom").hidden ? ($("doom").hidden = true) : !$("prefs").hidden ? flip(false) : staged.length ? discard() : win.close()),
};
document.addEventListener("keydown", (e) => {
  if (e.altKey || e.metaKey) return; // leaves Alt+F4, Alt+Space and Win+arrows to Windows
  const k = (e.ctrlKey ? "ctrl+" : "") + (e.shiftKey ? "shift+" : "") + e.key.toLowerCase();
  const onControl = (e.target as HTMLElement).closest("button, input");
  if (onControl && (k === "enter" || k === " ")) return;
  const f = KEYS[k];
  // Reload, print, find and zoom belong to a browser, not here.
  if (f || e.ctrlKey || /^f\d+$/.test(k)) e.preventDefault();
  if (f && !e.repeat) f();
});

const hero = new Field($("drop").querySelector("canvas")!, true);
getCurrentWebview().onDragDropEvent(({ payload: p }) => {
  if (p.type === "leave") return hero.hover(null);
  if (p.type === "drop") {
    hero.hover(null);
    return stage(p.paths);
  }
  const r = $("drop").querySelector("canvas")!.getBoundingClientRect();
  hero.hover({ x: p.position.x / devicePixelRatio - r.left, y: p.position.y / devicePixelRatio - r.top });
});

listen<Update>("jobs", (e) => render(e.payload));
const takeSent = () => invoke<string[]>("take_sent").then(stage);
listen("sent", takeSent);
listen("open-settings", () => (flip(true), drawDetails()));
listen<string>("notice", (e) => toast(e.payload));
invoke<[Update, Settings]>("load").then(([u, s]) => {
  settings = s;
  drawSettings();
  render(u);
  takeSent();
});
