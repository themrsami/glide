/** Glide's own window for choosing files or a folder, in place of the one of Windows. */
import { invoke } from "@tauri-apps/api/core";
import { base, button, el, size, toast } from "./jobs";
import { fileIcon, folderIcon } from "./icons";
import "./icons.css";
import "./picker.css";

export interface PickOptions {
  directory?: boolean;
  multiple?: boolean;
  title?: string;
  defaultPath?: string;
  filters?: { name: string; extensions: string[] }[];
}
interface Listing { path: string; names: string[]; sizes: number[]; times: number[]; flags: number[] }
interface Place { name: string; path: string; icon: string }
interface Drive { name: string; path: string; total: number; free: number }
interface Row { name: string; path: string; dir: boolean; size: number; time: number }

const DIR = 1, HIDDEN = 2, SYSTEM = 8;
const KEY = "picker";
const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
const join = (d: string, n: string) => (d.endsWith("\\") ? d + n : `${d}\\${n}`);
const up = (p: string) => {
  const t = p.replace(/\\+$/, "");
  const i = t.lastIndexOf("\\");
  return i < 0 ? null : i === 2 ? t.slice(0, 3) : t.slice(0, i);
};
const day = (t: number) => (t ? new Date(t).toLocaleDateString([], { day: "numeric", month: "short", year: "numeric" }) : "");

export function pick(o: PickOptions & { multiple: true }): Promise<string[] | null>;
export function pick(o?: PickOptions): Promise<string | null>;
export function pick(o: PickOptions = {}): Promise<string | string[] | null> {
  return new Promise((done) => {
    const exts = o.filters?.flatMap((f) => f.extensions.map((e) => e.toLowerCase())).filter((e) => e !== "*") ?? [];
    const veil = el("div", "pick-veil");
    const box = el("div", "picker");
    box.setAttribute("role", "dialog");
    box.setAttribute("aria-modal", "true");
    const side = el("nav", "pick-side");
    const path = el("input", "pick-path") as HTMLInputElement;
    path.spellcheck = false;
    path.setAttribute("aria-label", "Folder");
    const find = el("input", "pick-find") as HTMLInputElement;
    find.placeholder = "Filter";
    find.spellcheck = false;
    const back = button("", "icon", () => history.length > 1 && (history.pop(), go(history.pop()!)));
    back.innerHTML = '<svg viewBox="0 0 16 16"><path d="M13 8H3.500M7.500 4 3.500 8l4 4"/></svg>';
    back.title = "Back";
    const upB = button("", "icon", () => at && up(at) && go(up(at)!));
    upB.innerHTML = '<svg viewBox="0 0 16 16"><path d="M8 13V3.500M4 7.500l4-4 4 4"/></svg>';
    upB.title = "Up one folder (Backspace)";
    const make = button("New folder", "btn flat", newFolder);
    const list = el("div", "pick-list");
    list.tabIndex = 0;
    const note = el("span", "dim cut pick-note");
    const ok = button(o.directory ? "Choose this folder" : "Open", "btn primary", finish);
    const cancel = button("Cancel", "btn", () => close(null));
    const head = el("div", "pick-head");
    head.append(back, upB, path, find);
    const foot = el("div", "pick-foot");
    foot.append(note, cancel, ok);
    const main = el("div", "pick-main");
    main.append(el("h2", "cut", o.title ?? (o.directory ? "Choose a folder" : o.multiple ? "Choose files" : "Choose a file")), head, list, foot);
    if (o.directory) head.append(make);
    box.append(side, main);
    veil.append(box);

    let at = "";
    let rows: Row[] = [];
    let shown: Row[] = [];
    let sel = new Set<string>();
    let cur = -1;
    let anchor = -1;
    const history: string[] = [];
    let seq = 0;

    function close(v: string | string[] | null) {
      veil.remove();
      removeEventListener("keydown", keys, true);
      if (at) localStorage.setItem(KEY, at);
      done(v);
    }
    function finish() {
      const files = shown.filter((r) => sel.has(r.path));
      if (o.directory) {
        // A folder that is selected is meant; otherwise the one that is open.
        const d = files.length === 1 && files[0].dir ? files[0].path : at;
        return d && close(d);
      }
      if (files.length === 1 && files[0].dir) return go(files[0].path);
      const chosen = files.filter((r) => !r.dir).map((r) => r.path);
      if (chosen.length) close(o.multiple ? chosen : chosen[0]);
    }
    async function go(p: string, select?: string) {
      const me = ++seq;
      let l: Listing;
      try {
        l = await invoke<Listing>("list", { path: p });
      } catch (e) {
        if (me === seq) toast(String(e));
        return;
      }
      if (me !== seq) return;
      if (at && at !== l.path) history.push(at);
      at = l.path;
      path.value = at;
      find.value = "";
      rows = l.names
        .map((name, i) => ({ name, path: join(l.path, name), dir: !!(l.flags[i] & DIR), size: l.sizes[i], time: l.times[i], hidden: !!(l.flags[i] & (HIDDEN | SYSTEM)) }))
        .filter((r) => !r.hidden && (r.dir || (!o.directory && (!exts.length || exts.some((e) => r.name.toLowerCase().endsWith(`.${e}`))))))
        .sort((a, b) => Number(b.dir) - Number(a.dir) || collator.compare(a.name, b.name));
      sel = new Set();
      cur = anchor = -1;
      if (select) {
        const i = rows.findIndex((r) => r.name.toLowerCase() === select.toLowerCase());
        if (i >= 0) (cur = anchor = i), sel.add(rows[i].path);
      }
      upB.disabled = !up(at);
      back.disabled = !history.length;
      draw();
      side.querySelectorAll(".pick-place").forEach((b) => b.classList.toggle("here", (b as HTMLElement).dataset.path?.toLowerCase() === at.toLowerCase()));
      list.focus();
    }
    function draw() {
      const q = find.value.trim().toLowerCase();
      shown = q ? rows.filter((r) => r.name.toLowerCase().includes(q)) : rows;
      list.replaceChildren(
        ...shown.map((r, i) => {
          const b = el("div", `pick-row${sel.has(r.path) ? " sel" : ""}${i === cur ? " cur" : ""}`);
          const ic = el("span", "pick-ic");
          ic.innerHTML = r.dir ? folderIcon(r.name) : fileIcon(r.name, 20);
          b.append(ic, el("span", "cut", r.name), el("span", "dim", day(r.time)), el("span", "dim num", r.dir ? "" : size(r.size)));
          b.title = r.name;
          b.onpointerdown = (e) => (e.preventDefault(), list.focus(), choose(i, e));
          b.ondblclick = () => (r.dir ? go(r.path) : ((sel = new Set([r.path])), finish()));
          return b;
        }),
      );
      if (!shown.length) list.append(el("p", "dim pick-empty", q ? "Nothing here has this in its name" : o.directory ? "No folders in here" : "Nothing here can be chosen"));
      list.querySelector(".cur")?.scrollIntoView({ block: "nearest" });
      const s = shown.filter((r) => sel.has(r.path));
      note.textContent = s.length > 1 ? `${s.length} selected, ${size(s.reduce((n, r) => n + r.size, 0))}` : s.length ? s[0].name : o.directory ? base(at) : "";
      ok.disabled = o.directory ? !at : !s.length || (s.length > 1 && s.some((r) => r.dir));
      ok.textContent = o.directory ? (s.length === 1 && s[0].dir ? `Choose ${s[0].name}` : "Choose this folder") : s.length === 1 && s[0].dir ? "Open folder" : "Open";
    }
    function choose(i: number, e: { ctrlKey?: boolean; shiftKey?: boolean } = {}) {
      const r = shown[i];
      if (!r) return;
      const many = o.multiple && !o.directory;
      if (many && e.shiftKey && anchor >= 0) {
        const [a, b] = [Math.min(anchor, i), Math.max(anchor, i)];
        sel = new Set(shown.slice(a, b + 1).map((x) => x.path));
      } else if (many && e.ctrlKey) {
        sel.has(r.path) ? sel.delete(r.path) : sel.add(r.path);
        anchor = i;
      } else (sel = new Set([r.path])), (anchor = i);
      cur = i;
      draw();
    }
    let typed = "";
    let typedAt = 0;
    function keys(e: KeyboardEvent) {
      const inField = e.target === path || e.target === find;
      e.stopPropagation();
      if (e.key === "Escape") return e.preventDefault(), close(null);
      if (e.target === path) {
        if (e.key === "Enter") {
          e.preventDefault();
          const v = path.value.trim().replace(/^"|"$/g, "");
          // A file typed out is taken at once.
          invoke<Listing>("list", { path: v }).then(() => go(v), () => (up(v) ? go(up(v)!, base(v)).then(() => !o.directory && cur >= 0 && finish()) : toast("This folder could not be found")));
        }
        return;
      }
      if (inField && !["ArrowDown", "ArrowUp", "Enter"].includes(e.key)) return;
      if (e.ctrlKey && e.key.toLowerCase() === "a" && o.multiple && !o.directory) return e.preventDefault(), (sel = new Set(shown.filter((r) => !r.dir).map((r) => r.path))), draw();
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        return choose(Math.max(0, Math.min(shown.length - 1, cur + (e.key === "ArrowDown" ? 1 : -1))), e);
      }
      if (e.key === "Home" || e.key === "End") return e.preventDefault(), choose(e.key === "Home" ? 0 : shown.length - 1, e);
      if (e.key === "Enter") return e.preventDefault(), shown[cur]?.dir && !(o.directory && e.ctrlKey) ? go(shown[cur].path) : finish();
      if (e.key === "Backspace") return e.preventDefault(), up(at) && go(up(at)!, base(at));
      if (e.altKey && e.key === "ArrowLeft") return back.click();
      if (e.key.length === 1 && !e.ctrlKey && !e.altKey) {
        // Typing jumps to a name, as in Explorer.
        typed = Date.now() - typedAt > 900 ? e.key : typed + e.key;
        typedAt = Date.now();
        const i = shown.findIndex((r) => r.name.toLowerCase().startsWith(typed.toLowerCase()));
        if (i >= 0) choose(i);
      }
    }
    async function newFolder() {
      try {
        const name = await invoke<string>("create", { dir: at, name: "New folder", folder: true });
        await go(at, name);
        history.pop();
      } catch (e) {
        toast(String(e));
      }
    }
    find.oninput = () => ((cur = shown.length ? 0 : -1), draw());
    addEventListener("keydown", keys, true);
    veil.onpointerdown = (e) => void (e.target === veil && close(null));

    invoke<[Place[], Drive[]]>("places").then(([places, drives]) => {
      const add = (name: string, p: string, glyph: string) => {
        const b = button("", "pick-place", () => go(p));
        b.dataset.path = p;
        const ic = el("span", "pick-ic");
        ic.innerHTML = folderIcon(name, glyph);
        b.append(ic, el("span", "cut", name));
        return b;
      };
      side.append(...places.filter((p) => p.icon !== "home").map((p) => add(p.name, p.path, p.icon)), el("div", "label", "Drives"), ...drives.map((d) => add(d.name, d.path, "")));
      side.querySelectorAll(".pick-place").forEach((b) => b.classList.toggle("here", (b as HTMLElement).dataset.path?.toLowerCase() === at.toLowerCase()));
    });
    document.body.append(veil);
    const start = o.defaultPath || localStorage.getItem(KEY) || "";
    const fallback = () => invoke<[Place[], Drive[]]>("places").then(([p, d]) => go(p.find((x) => x.icon === "documents")?.path ?? d[0]?.path ?? "C:\\"));
    (start ? invoke<Listing>("list", { path: start }).then(() => go(start), fallback) : fallback()).then(() => list.focus());
  });
}
