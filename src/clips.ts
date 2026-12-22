/** The clipboard window: everything that was copied, by kind, ready to paste again. */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { fileIcon, folderIcon } from "./icons";
import { $, base, button, el, num, toast, useLook, type Settings } from "./jobs";

interface Clip {
  id: number; kind: "text" | "link" | "code" | "color" | "image" | "files"; text: string; long: number; rich: boolean;
  files: [path: string, dir: boolean, there: boolean][]; count: number; size: [number, number]; bytes: number; app: string; time: number; pinned: boolean;
}
const win = getCurrentWindow();
const find = $<HTMLInputElement>("find");
const list = $("list");
const TABS: [key: string, name: string][] = [["all", "All"], ["pinned", "Pinned"], ["text", "Text"], ["link", "Links"], ["image", "Pictures"], ["files", "Files"], ["code", "Code"], ["color", "Colours"]];
let tab = "all";
let all: Clip[] = [];
let shown: Clip[] = [];
let here = 0;
let on = new Set<number>();
let stay = false;
let paused = false;
let editing = 0;
/** What pasting goes into: a name, whether it is a folder in Glide, and its window. */
let target: [name: string, folder: boolean, window: number] = ["", false, 0];
const aim = async () => ((target = await invoke<typeof target>("clip_target")), (target[0] = target[1] ? target[0] : from(target[0])));
let settings: (Settings & { clipboard: boolean; winV: boolean }) | null = null;

const svg = (d: string) => `<svg viewBox="0 0 16 16">${d}</svg>`;
const PIN = '<path d="M6 2.500h4l-.5 4 2.500 2.500H4l2.500-2.500zM8 9v4.500"/>';
const pictures = new Map<number, string>();
const seen = new IntersectionObserver((l) => l.forEach(async (x) => {
  if (!x.isIntersecting) return;
  seen.unobserve(x.target);
  const img = x.target as HTMLImageElement;
  const id = Number(img.dataset.id);
  let url = pictures.get(id);
  if (!url) {
    const b = await invoke<ArrayBuffer>("clip_picture", { id, small: true }).catch(() => null);
    if (!b) return;
    pictures.set(id, (url = URL.createObjectURL(new Blob([b], { type: "image/png" }))));
  }
  img.src = url;
}), { root: list, rootMargin: "400px" });

function ago(t: number) {
  const s = Date.now() / 1000 - t;
  if (s < 60) return "Just now";
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  return new Date(t * 1000).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
}
function day(t: number) {
  const d = new Date(t * 1000);
  const start = new Date().setHours(0, 0, 0, 0);
  if (+d >= start) return "Today";
  if (+d >= start - 864e5) return "Yesterday";
  return d.toLocaleDateString(undefined, { weekday: "long", day: "numeric", month: "long" });
}
const APPS: Record<string, string> = { msedge: "Edge", chrome: "Chrome", firefox: "Firefox", code: "VS Code", winword: "Word", excel: "Excel", powerpnt: "PowerPoint", explorer: "File Explorer", notepad: "Notepad", snippingtool: "Snipping Tool", screenclippinghost: "Snipping Tool", glide: "Glide", windowsterminal: "Terminal" };
const from = (a: string) => APPS[a.toLowerCase()] ?? (a && a[0].toUpperCase() + a.slice(1));

function content(c: Clip): HTMLElement[] {
  if (c.kind === "image") {
    const s = el("div", "shot");
    const img = new Image();
    img.dataset.id = String(c.id);
    img.alt = c.text.slice(0, 120) || "Copied picture";
    seen.observe(img);
    s.append(img);
    return [s];
  }
  if (c.kind === "files") {
    const rows = c.files.slice(0, c.count > 4 ? 3 : 4).map(([p, dir, there]) => {
      const r = el("div", `file${there ? "" : " gone"}`);
      r.innerHTML = dir ? folderIcon(base(p), "") : fileIcon(base(p), 20, false);
      r.append(el("span", "cut", base(p)));
      r.title = there ? p : `${p}\nNo longer there`;
      return r;
    });
    if (c.count > 4) rows.push(el("div", "dim", `and ${num.format(c.count - 3)} more`));
    return rows;
  }
  if (c.kind === "color") {
    const s = el("div", "swatch");
    const i = el("i");
    i.style.background = c.text.trim();
    s.append(i, c.text.trim());
    return [s];
  }
  if (c.kind === "link")
    try {
      const u = new URL(c.text.trim());
      const rest = decodeURI(u.pathname + u.search).replace(/^\/$/, "");
      return [el("div", "host cut", u.host.replace(/^www\./, "")), ...(rest ? [el("div", "rest cut", rest)] : [])];
    } catch { /* shown as text */ }
  return [el("div", "body", c.text.replace(/^\s*\n/, ""))];
}
const facts = (c: Clip) =>
  c.kind === "image" ? `${num.format(c.size[0])} × ${num.format(c.size[1])}` : c.kind === "files" ? `${num.format(c.count)} ${c.count === 1 ? "item" : "items"}` : c.long > 400 ? `${num.format(c.long)} letters` : "";

function card(c: Clip, k: number) {
  const e = el("div", `clip ${c.kind}`);
  e.setAttribute("role", "option");
  e.dataset.k = String(k);
  const about = el("div", "about");
  if (c.pinned) about.insertAdjacentHTML("beforeend", svg(PIN));
  about.append(el("span", "cut", [from(c.app), ago(c.time), facts(c)].filter(Boolean).join(", ")));
  if (k < 9) about.append(el("span", "key", `Ctrl+${k + 1}`));
  const acts = el("div", "acts");
  const act = (label: string, d: string, run: () => unknown) => {
    const b = el("button", "icon");
    b.innerHTML = svg(d);
    b.title = label;
    b.setAttribute("aria-label", label);
    b.tabIndex = -1;
    b.onclick = (x) => (x.stopPropagation(), run());
    acts.append(b);
  };
  const p = el("button", "paste", "Paste");
  p.insertAdjacentHTML("afterbegin", svg('<path d="M5.500 3.500H4A1.500 1.500 0 0 0 2.500 5v7A1.500 1.500 0 0 0 4 13.500h8a1.500 1.500 0 0 0 1.500-1.500V5A1.500 1.500 0 0 0 12 3.500h-1.500M5.500 2.500h5v2.500h-5zM8 7v4M6.200 9.300 8 11l1.800-1.700"/>'));
  p.title = target[0] ? `Paste into ${target[0]} (Enter)` : "Paste (Enter)";
  p.tabIndex = -1;
  p.onclick = (x) => (x.stopPropagation(), use([c]));
  act(c.pinned ? "Unpin (Ctrl+P)" : "Pin (Ctrl+P)", PIN, () => pin(c));
  if (c.kind === "link") act("Open in the browser", '<path d="M9 3h4v4M13 3 7.500 8.500M11 9.500V13H3V5h3.500"/>', () => (invoke("open_path", { path: c.text.trim(), verb: "" }), win.hide()));
  if (c.kind === "image" && c.text) act("Paste the text in this picture (Shift+Enter)", '<path d="M3.500 5V3.500h9V5M8 3.500v9M6.300 12.500h3.400"/>', () => use([c], true));
  if (c.rich) act("Paste without formatting (Shift+Enter)", '<path d="M3.500 5V3.500h9V5M8 3.500v9M6.300 12.500h3.400"/>', () => use([c], true));
  if (c.kind !== "image" && c.kind !== "files") act("Edit (F2)", '<path d="M3 13h2.500l7-7L10 3.500l-7 7zM8.500 5 11 7.500"/>', () => edit(c, e));
  act("Remove (Del)", '<path d="m4 4 8 8M12 4l-8 8"/>', () => forget([c]));
  acts.append(p);
  e.append(...content(c), about, acts);
  e.onclick = (x) => {
    if (editing === c.id) return;
    if (x.ctrlKey) {
      on.has(c.id) ? on.delete(c.id) : on.add(c.id);
      here = k;
      return mark();
    }
    use([c], x.shiftKey);
  };
  return e;
}

function draw(top = false) {
  const was = shown[here]?.id;
  const inTab = (c: Clip, t: string) => t === "all" || (t === "pinned" ? c.pinned : c.kind === t);
  const strip = $("tabs");
  strip.replaceChildren(...TABS.filter(([k]) => k === "all" || k === "pinned" || k === tab || all.some((c) => inTab(c, k))).map(([k, name]) => {
    const b = button(name, "", () => ((tab = k), draw(true), find.focus()));
    b.setAttribute("role", "tab");
    b.setAttribute("aria-selected", String(k === tab));
    b.tabIndex = -1;
    b.title = `${num.format(all.filter((c) => inTab(c, k)).length)} things`;
    return b;
  }));
  strip.querySelector("[aria-selected=true]")?.scrollIntoView({ block: "nearest", inline: "nearest" });
  const mine = all.filter((c) => inTab(c, tab));
  // Pinned things lead the list, as they are there to be used often.
  shown = tab === "all" && !find.value ? [...mine.filter((c) => c.pinned), ...mine.filter((c) => !c.pinned)] : mine;
  on = new Set([...on].filter((id) => shown.some((c) => c.id === id)));
  here = top ? 0 : Math.max(0, shown.findIndex((c) => c.id === was));
  list.classList.toggle("grid", tab === "image");
  seen.disconnect();
  const out: HTMLElement[] = [];
  let group = "";
  shown.forEach((c, k) => {
    const g = tab === "all" && c.pinned && !find.value ? "Pinned" : day(c.time);
    if (g !== group) out.push(el("div", "when", (group = g)));
    out.push(card(c, k));
  });
  if (!shown.length) {
    const n = el("div", "none");
    n.append(el("strong", "", find.value ? "Nothing found" : tab === "pinned" ? "Nothing pinned yet" : "Nothing copied yet"), find.value ? "Text inside copied pictures is searched too." : tab === "pinned" ? "Pin things you paste often. They stay until you unpin them." : "Copy text, pictures or files anywhere, and they wait here.");
    out.push(n);
  }
  list.replaceChildren(...out);
  if (top) list.scrollTop = 0;
  mark();
}
function mark() {
  for (const e of list.querySelectorAll<HTMLElement>(".clip")) {
    const c = shown[Number(e.dataset.k)];
    e.classList.toggle("here", Number(e.dataset.k) === here);
    e.classList.toggle("on", on.has(c.id));
    e.setAttribute("aria-selected", String(on.has(c.id) || Number(e.dataset.k) === here));
  }
  const foot = $("foot");
  if (paused) foot.replaceChildren("Paused. New copies are not kept.", button("Resume", "link", () => pause(false)));
  else if (on.size > 1) foot.replaceChildren(`${num.format(on.size)} selected. Enter pastes them one below the other.`);
  else if (settings && !settings.winV) foot.replaceChildren(into(), button("Use Win+V instead", "link", () => keys(true)));
  else foot.replaceChildren(into());
}
const into = () => el("span", "cut", target[0] ? `Pastes into ${target[0]}` : "Enter pastes, Ctrl+C only copies");
const chosen = () => (on.size ? shown.filter((c) => on.has(c.id)) : shown[here] ? [shown[here]] : []);

async function load(top = false) {
  if (editing) return;
  const r = await invoke<{ items: Clip[]; paused: boolean }>("clips", { find: find.value.trim() });
  if (editing) return;
  all = r.items;
  paused = r.paused;
  const ids = new Set(all.map((c) => c.id));
  if (!find.value) for (const [id, url] of pictures) if (!ids.has(id)) URL.revokeObjectURL(url), pictures.delete(id);
  draw(top);
}
async function use(c: Clip[], plain = false, paste = true) {
  if (!c.length) return;
  try {
    // While this window stays open, the one to paste into may have changed.
    if (stay) await aim();
    await invoke("clip_use", { ids: c.map((x) => x.id), plain, paste, stay, to: target[2] });
    if (stay) toast(paste ? (target[0] ? `Pasted into ${target[0]}` : "Pasted") : "Copied");
  } catch (e) {
    toast(String(e));
  }
}
async function pin(c: Clip) {
  await invoke("clip_pin", { id: c.id, on: !c.pinned });
  load();
}
async function forget(c: Clip[]) {
  if (!c.length) return;
  await invoke("clip_forget", { ids: c.map((x) => x.id) });
  on.clear();
  const k = here;
  await load();
  here = Math.min(k, Math.max(0, shown.length - 1));
  mark();
}
async function edit(c: Clip, e: HTMLElement) {
  const text = await invoke<string>("clip_text", { id: c.id });
  editing = c.id;
  e.classList.add("editing");
  const t = document.createElement("textarea");
  t.value = text;
  t.setAttribute("aria-label", "Edit");
  const row = el("div", "row");
  const shut = () => ((editing = 0), load(), find.focus());
  const keep = async () => (t.value.trim() && (await invoke("clip_edit", { id: c.id, text: t.value })), shut());
  row.append(button("Save", "btn primary", keep), button("Cancel", "btn", shut));
  t.onkeydown = (x) => {
    x.stopPropagation();
    if (x.key === "Escape") shut();
    if (x.key === "Enter" && x.ctrlKey) keep();
  };
  e.replaceChildren(t, row);
  t.focus();
  e.scrollIntoView({ block: "nearest" });
}
async function pause(v: boolean) {
  await invoke("clip_pause", { on: v });
  paused = v;
  mark();
}
async function keys(v: boolean) {
  if (!settings) return;
  try {
    await invoke("save_settings", { settings: { ...settings, winV: v } });
    toast(v ? "Win+V opens this clipboard now" : "Win+V opens the one of Windows again");
  } catch (e) {
    toast(String(e));
  }
}

const move = (d: number) => {
  if (!shown.length) return;
  here = Math.max(0, Math.min(shown.length - 1, here + d));
  mark();
  list.querySelector(".here")?.scrollIntoView({ block: "nearest" });
};
addEventListener("keydown", (e) => {
  if (editing) return;
  const k = e.key;
  const wide = tab === "image" ? 2 : 1;
  const stop = () => e.preventDefault();
  if (k === "Escape") return find.value ? ((find.value = ""), load(true)) : on.size ? (on.clear(), mark()) : void win.hide();
  if (k === "ArrowDown") return stop(), move(wide);
  if (k === "ArrowUp") return stop(), move(-wide);
  if (wide === 2 && !find.value && (k === "ArrowRight" || k === "ArrowLeft")) return stop(), move(k === "ArrowRight" ? 1 : -1);
  if (k === "PageDown" || k === "PageUp") return stop(), move(k === "PageDown" ? 6 : -6);
  if (k === "Enter") return stop(), void use(chosen(), e.shiftKey);
  if (k === "Tab") {
    stop();
    const t = [...$("tabs").children];
    const at = t.findIndex((x) => x.getAttribute("aria-selected") === "true");
    return (t[(at + (e.shiftKey ? t.length - 1 : 1)) % t.length] as HTMLElement).click();
  }
  if (k === "Delete" && (!find.value || find.selectionStart === find.value.length)) return stop(), void forget(chosen());
  if (k === "F2" && shown[here] && !/image|files/.test(shown[here].kind)) return stop(), void edit(shown[here], list.querySelector(".here")!);
  if (e.ctrlKey && /^[1-9]$/.test(k)) return stop(), void use(shown.slice(Number(k) - 1, Number(k)), e.shiftKey);
  if (e.ctrlKey && k.toLowerCase() === "p") return stop(), shown[here] && void pin(shown[here]);
  if (e.ctrlKey && k.toLowerCase() === "c" && !getSelection()?.toString() && find.selectionStart === find.selectionEnd) return stop(), void use(chosen(), false, false);
  if (e.ctrlKey && k === " " && shown[here]) return stop(), on.has(shown[here].id) ? on.delete(shown[here].id) : on.add(shown[here].id), mark();
  if (/^(f5|f7)$/i.test(k) || (e.ctrlKey && /^[rgjufs]$/i.test(k))) return stop();
  if (document.activeElement !== find && k.length === 1 && !e.ctrlKey && !e.altKey) find.focus();
});
let typing = 0;
find.oninput = () => (clearTimeout(typing), (typing = setTimeout(() => load(true), 60)));
addEventListener("contextmenu", (e) => e.preventDefault());
$("stay").onclick = () => ((stay = !stay), $("stay").classList.toggle("on", stay), find.focus());
$("menu").onclick = () => {
  const old = document.querySelector(".pop");
  if (old) return old.remove();
  const p = el("div", "pop");
  const add = (t: string, run: () => unknown) => p.append(button(t, "", () => (p.remove(), run(), find.focus())));
  add(paused ? "Resume remembering" : "Pause remembering", () => pause(!paused));
  if (settings) add(settings.winV ? "Give Win+V back to Windows" : "Open with Win+V", () => keys(!settings!.winV));
  add("Clear all but pinned", async () => {
    await invoke("clip_forget", { ids: [] });
    on.clear();
    load(true);
    toast("Cleared. Pinned things are still here");
  });
  document.body.append(p);
  setTimeout(() => addEventListener("pointerdown", (e) => p.contains(e.target as Node) || $("menu").contains(e.target as Node) || p.remove(), { once: true, capture: true }));
};

const shut = () => {
  if (stay || editing) return;
  document.querySelector(".pop")?.remove();
  win.hide();
};
win.onFocusChanged(({ payload: f }) => (f ? (find.focus(), aim().then(() => draw())) : shut()));
listen("open", () => {
  editing = 0;
  on.clear();
  find.value = "";
  tab = "all";
  aim().then(() => load(true)).then(() => find.focus());
});
listen("clips", () => load());
listen<NonNullable<typeof settings>>("settings", (e) => ((settings = e.payload), useLook(e.payload), mark()));
(async () => {
  settings = (await invoke<[unknown, NonNullable<typeof settings>]>("load"))[1];
  useLook(settings);
  await aim();
  await load(true);
  await win.show();
  await win.setFocus();
  find.focus();
})();
