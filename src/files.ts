import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Field } from "./field";
import { $, base, button, call, Card, choice, DONE, el, failureList, files as nFiles, isLive, items as nItems, num, size, span, syncCards, toast, toFolder, unfinished, useLook, type Failure, type Job, type Settings, type Update } from "./jobs";
import { ARCHIVE, bucket, ext, IMAGE, isMedia, opensHere, PHOTO, render, release, thumb, isFilm, stillHere, tool } from "./view";
import { fileIcon, folderIcon } from "./icons";
import { lockedFile } from "./lock";
import { about, kindOf, when } from "./names";
import { resume as resumeShare, share } from "./share";
import { ask as askGit, bar as gitBar, diff, GIT, gitEntries, markOf } from "./git";
import { versions } from "./past";
import { GREW, openSpace, runSearch, saveSearch, saveSpace, searchMenu, spaceMenu, type Search, type Space } from "./spaces";
import { asked as asks, cell, COLUMNS, read as readCells, widest, type Cell } from "./columns";
import * as device from "./device";
import { isDev } from "./device";
import * as ssh from "./ssh";
import { isSsh, SSH } from "./ssh";
import { startTerm, termIn, toggleTerm } from "./term";
import { above, banner, CMP, checkShelf, compared, compareWith, compress, digStatus, dot, drawShelf, everywhere, extract, folderTools, hasTags, hoverShelf, isPdf, isReport, isVideo, isZip, keep, load as loadSpecial, loadTags, MAP, mapView, mergePdf, nothing, place as lies, readText, special, splitPdf, TAG, tagEntries, tagOf, SIM, protectPdf, openCopy, canLock, zipWithPassword, take, unlocked, unpacked, usedTags, waitingFor, ZIP } from "./more";

/* Paths and icons */

export const HOME = "glide:home";
const BIN = "glide:bin";
const NET = "glide:net";
/** Reports: the largest files, or identical files, below a folder. */
const BIG = "glide:big|";
const DUP = "glide:dup|";
/** A library of Windows: several folders shown as one. Its name follows. */
const LIB = "glide:lib|";
/** Dropping a folder here pins it. */
const PINS = "glide:pins";
const DIR = 1, HIDDEN = 2, LINK = 4, SYSTEM = 8, LOCKED = 16, FILM = 32, AWAY = 64, KEPT = 128;

export interface Item { name: string; path: string; size: number; time: number; flags: number; dir: boolean; made?: number; bin?: string; film?: boolean; set?: string; snip?: [string, string, string]; line?: number; note?: string; best?: boolean; mark?: string; plus?: boolean }
interface Listing { path: string; names: string[]; sizes: number[]; times: number[]; flags: number[]; created: number[]; writable: boolean; cloud: boolean }
interface Found { paths: string[]; sizes: number[]; times: number[]; flags: number[]; total: number; micros: number; indexing: boolean; indexed: number; live: boolean }
interface Place { name: string; path: string; icon: string }
interface Drive { name: string; path: string; total: number; free: number; removable: boolean; kind: "fixed" | "usb" | "net" | "disc"; state: "" | "locked" | "empty" | "slow" | "off" }
const STATE = { "": "", locked: "Locked with BitLocker", empty: "No disc", slow: "Not answering yet", off: "Not connected" };

export const join = (d: string, n: string) => (d.endsWith("\\") ? d + n : `${d}\\${n}`);
export const real = (p: string) => !p.startsWith("glide:");
/** Inside an archive, on a server or on a phone: Windows has no path for these. */
const far = (p: string) => isZip(p) || isSsh(p) || isDev(p);
let libraries: { name: string; folders: string[] }[] = [];
const libFolders = (p: string) => (p.startsWith(LIB) ? (libraries.find((l) => l.name === p.slice(LIB.length))?.folders ?? []) : []);
/** The folder that takes what is put here. */
const takes = (p: string) => libFolders(p)[0] ?? p;
export function parent(p: string): string {
  if (!real(p)) return above(p) ?? HOME;
  const t = p.replace(/\\+$/, "");
  const i = t.lastIndexOf("\\");
  if (i < 0 || (t.startsWith("\\\\") && t.split("\\").length <= 4)) return HOME;
  return i === 2 ? t.slice(0, 3) : t.slice(0, i);
}
export const title = (p: string): string => special(p) ?? (p === HOME ? "Home" : p === BIN ? "Recycle Bin" : p === NET ? "Network" : p.startsWith(LIB) ? p.slice(LIB.length) : p.startsWith(BIG) ? `Largest in ${p.slice(10) ? title(p.slice(10)) : "this PC"}` : p.startsWith(DUP) ? `Duplicates in ${title(p.slice(10))}` : /^[a-z]:\\?$/i.test(p) ? (drives.find((d) => d.path[0] === p[0].toUpperCase())?.name ?? p) : base(p));
const HAS_LOGO = new Set(["exe", "lnk", "scr"]);
const line = (d: string) => `<svg viewBox="0 0 18 18">${d}</svg>`;
const GLYPH: Record<string, string> = {
  space: line('<rect x="2.500" y="5.500" width="13" height="9.500" rx="1.800"/><path d="M4.500 5.500v-1.500h4v1.500M10.500 5.500v-1.500h3v1.500"/>'),
  find: line('<circle cx="8" cy="8" r="4.500"/><path d="m11.500 11.500 3.500 3.500"/>'),
  home: line('<path d="M3 8.500 9 3.500l6 5V15H11v-4H7v4H3z"/>'),
  desktop: line('<rect x="2.500" y="3.500" width="13" height="8.500" rx="1.500"/><path d="M6.500 15h5M9 12v3"/>'),
  downloads: line('<path d="M9 3v8M5.500 8 9 11.500 12.500 8M3.500 14.500h11"/>'),
  documents: line('<path d="M5 2.500h5.500L14 6v9.500H5zM10 3v3.500h3.500M7.500 9.500h4M7.500 12h4"/>'),
  pictures: line('<rect x="2.500" y="3.500" width="13" height="11" rx="1.500"/><circle cx="6.500" cy="7.200" r="1.200"/><path d="m3 13 3.500-3.500 2.500 2.500 3-3.500 3.500 4"/>'),
  music: line('<path d="M6.500 13V4l8-1.500v9"/><circle cx="4.800" cy="13" r="1.800"/><circle cx="12.800" cy="11.500" r="1.800"/>'),
  videos: line('<rect x="2.500" y="3.500" width="13" height="11" rx="1.500"/><path d="m7.500 6.800 3.800 2.200-3.800 2.200z"/>'),
  drive: line('<rect x="2.500" y="5" width="13" height="8" rx="2"/><path d="M5 10.500h4M12.500 10.500h.1"/>'),
  phone: line('<rect x="5" y="2.500" width="8" height="13" rx="1.800"/><path d="M8 13h2"/>'),
  usb: line('<rect x="5" y="6.500" width="8" height="9" rx="1.500"/><path d="M7 6.500v-4h4v4"/>'),
  bin: line('<path d="M3.500 5h11M7 5V3h4v2M5 5l.7 10h6.600L13 5"/>'),
  net: line('<rect x="6" y="2.500" width="6" height="4.500" rx="1"/><path d="M9 7v3.500M4 13.500v-3h10v3M2.500 13.500h3v2h-3zM12.500 13.500h3v2h-3z"/>'),
  pin: line('<path d="M2.500 6.500A1.500 1.500 0 0 1 4 5h3l1.500 1.500H14A1.500 1.500 0 0 1 15.500 8v5A1.500 1.500 0 0 1 14 14.500H4A1.500 1.500 0 0 1 2.500 13z"/>'),
};

const hasPicture = (i: Item, px: number) => !i.dir && !isZip(i.path) && !isSsh(i.path) && (IMAGE.has(ext(i.name)) || isFilm(i) || (px > 40 && /^(pdf|pptx?|docx?|psd)$/.test(ext(i.name))));
/** What is known of folders that have a picture: an icon of their own, or the photos in them. */
const faces = new Map<string, Promise<[boolean, [string, number][]]>>();
function face(i: Item, box: HTMLElement, px: number) {
  if (far(i.path) || i.bin || i.flags & AWAY) return;
  const icon = !!(i.flags & (LOCKED | SYSTEM)), inside = px >= 60;
  if (!icon && !inside) return;
  const k = `${inside}|${i.time}|${i.path}`;
  if (faces.size > 5000) faces.clear();
  if (!faces.has(k)) faces.set(k, invoke<[boolean, [string, number][]]>("folder_face", { path: i.path, icon, inside }).catch(() => [false, []]));
  faces.get(k)!.then(([own, l]) => {
    if (!own && !l.length) return;
    const pics = (own ? [[i.path, i.time] as [string, number]] : l.slice(0, px > 110 ? 3 : 1)).map(([p, t]) => {
      const img = new Image();
      img.draggable = false;
      img.alt = "";
      img.onerror = () => img.remove();
      img.src = own ? thumb(p, Math.ceil(px * devicePixelRatio), t, true) : thumb(p, bucket(px), t);
      return img;
    });
    if (own) return void (pics[0].onload = () => box.querySelector("svg.folder")?.replaceWith(pics[0]));
    const inner = el("div", "faces");
    inner.append(...pics);
    box.append(inner);
  });
}
const isLink = (i: Item) => !!(i.flags & LINK) || /\.(lnk|url)$/i.test(i.name);
export function picture(i: Item, px: number) {
  const box = el("div", "pic");
  // Shortcuts and links carry the small arrow people know.
  const arrow = () => {
    if (!isLink(i)) return;
    const a = el("i", "arrow");
    a.innerHTML = '<svg viewBox="0 0 12 12"><path d="M3.500 8.500 8 4M4.500 3.700H8.200V7.400"/></svg>';
    box.append(a);
  };
  if (i.dir) {
    const known = places.find((p) => p.path.toLowerCase() === i.path.toLowerCase())?.icon;
    box.innerHTML = folderIcon(i.name, known);
    arrow();
    if (!known) face(i, box, px);
    return box;
  }
  const e = ext(i.name);
  const own = () => (box.className = "pic", (box.innerHTML = fileIcon(i.name, px, i.film)), arrow());
  const visual = hasPicture(i, px);
  // Only programs bring a picture of their own. If one has none, it gets ours.
  const logo = !visual && HAS_LOGO.has(e) && !far(i.path);
  if (!visual && !logo) return own(), box;
  const img = new Image();
  img.draggable = false;
  img.decoding = "async";
  const s = Math.ceil(px * devicePixelRatio);
  const path = i.bin ?? (isDev(i.path) ? device.address(i.path) : i.path);
  // Windows can't draw SVG files, the page can.
  img.src = e === "svg" && i.size < 1 << 20 ? `${convertFileSrc(path)}?t=${i.time}` : visual ? thumb(path, bucket(s), i.time) : thumb(path, s, i.time, true);
  if (logo && px >= 40) box.classList.add("logo");
  box.classList.add("wait");
  img.onload = () => box.classList.remove("wait");
  img.onerror = own;
  box.append(img);
  arrow();
  return box;
}

/* Saved preferences */

/** "name", or a column. */
type SortKey = string;
type GroupKey = string;
interface View { grid: boolean; tile: number; sort: SortKey; down: boolean; group: GroupKey; /** How a grid is laid out, if not as icons. */ mode?: "list" | "tiles" | "content"; cols?: string[] }
const mainWindow = getCurrentWindow().label === "files";
export const prefs = {
  hidden: false, preview: false, compact: false, previewWidth: 320, ask: false, askWidth: 380,
  view: { grid: false, tile: 124, sort: "name", down: false, group: "" } as View,
  /** Folders whose view was changed by hand. */
  views: {} as Record<string, View>,
  widths: {} as Record<string, number>,
  /** Boxes to tick beside each item. */
  checks: false,
  /** Folders unfolded in the sidebar, and whether it follows the folder shown. */
  open: [] as string[], follow: false, libs: false, sideWidth: 208,
  /** Folders seen lately, newest first, and how much each is used. */
  trail: [] as string[], visits: {} as Record<string, number>,
  pins: [] as string[], servers: [] as string[], spaces: [] as Space[], searches: [] as Search[], syncs: [] as string[][], tabs: [] as string[][], tab: 0, held: 0,
  ...(JSON.parse(localStorage.getItem("files") ?? "{}") as { shell?: number; termHeight?: number }),
};
type Prefs = Record<string, unknown>;
/** What is on disk as far as this window knows. Only differences to it are written, so windows don't undo each other's changes. */
// Widths had other names once.
for (const [was, id] of [["c2", "time"], ["c3", "kind"], ["num", "size"]]) if (prefs.widths[was]) (prefs.widths[id] ??= prefs.widths[was]), delete prefs.widths[was];
const widthOf = (id: string): number => prefs.widths[id] ?? COLUMNS[id]?.width ?? 120;
const keptAs = new Map<string, string>(Object.entries(prefs as Prefs).map(([k, v]) => [k, JSON.stringify(v)]));
let saveTimer = 0;
function store() {
  clearTimeout(saveTimer);
  saveTimer = 0;
  if (mainWindow && tabs.length) {
    prefs.tabs = tabs.map((t) => t.panes.map((p) => p.path));
    prefs.tab = tabs.indexOf(tab);
    prefs.held = tabs.filter((t) => t.pinned).length;
  }
  const disk = JSON.parse(localStorage.getItem("files") ?? "{}") as Prefs;
  for (const [k, v] of Object.entries(prefs as Prefs)) {
    const now = JSON.stringify(v);
    const was = keptAs.get(k);
    if (now === was) continue;
    // The views of folders are many settings in one.
    if (k === "views" && was) {
      const old = JSON.parse(was) as Prefs, mine = v as Prefs, all = { ...(disk.views as Prefs) };
      for (const p of new Set([...Object.keys(old), ...Object.keys(mine)])) if (JSON.stringify(old[p]) !== JSON.stringify(mine[p])) p in mine ? (all[p] = mine[p]) : delete all[p];
      disk.views = prefs.views = all as Record<string, View>;
      keptAs.set(k, JSON.stringify(all));
      continue;
    }
    disk[k] = v;
    keptAs.set(k, now);
  }
  localStorage.setItem("files", JSON.stringify(disk));
}
export function save() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(store, 200);
}
addEventListener("pagehide", () => saveTimer && store());
/** Another window of Glide changed something. */
addEventListener("storage", (e) => {
  if (e.key !== "files" || !e.newValue) return;
  let changed = false;
  for (const [k, v] of Object.entries(JSON.parse(e.newValue) as Prefs)) {
    const now = JSON.stringify(v);
    // Changed here too and not written yet: that one is newer.
    if (/^(tabs|tab|held|preview|ask)$/.test(k) || now === keptAs.get(k) || JSON.stringify((prefs as Prefs)[k]) !== keptAs.get(k)) continue;
    (prefs as Prefs)[k] = v;
    keptAs.set(k, now);
    changed = true;
  }
  if (!changed || !ready) return;
  drawSide(true);
  tabs.forEach((t) => t.panes.forEach((p) => p.finding || p.arrange()));
});

/* Panes */

const ROW = () => (prefs.compact ? 27 : 34);
const HEAD = 40;
const still = matchMedia("(prefers-reduced-motion: reduce)");
const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
let cutPaths = new Set<string>();
let panes = 0;
const CLOUD = {
  away: ["Only in the cloud. Opening it downloads it", '<svg viewBox="0 0 16 16"><path d="M5 12.500h6.500a2.700 2.700 0 0 0 .3-5.400A3.900 3.900 0 0 0 4.300 7 2.800 2.800 0 0 0 5 12.500z"/></svg>'],
  kept: ["Always kept on this PC", '<svg viewBox="0 0 16 16"><circle class="full" cx="8" cy="8" r="6"/><path class="in" d="m5.300 8.200 1.900 1.900 3.600-3.900"/></svg>'],
  here: ["Also on this PC", '<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.500"/><path d="m5.500 8.200 1.800 1.800 3.300-3.700"/></svg>'],
};

const DAY = 864e5;
/** Rank and heading of the group an item belongs to. */
function groupOf(i: Item, by: GroupKey, bytes: number | undefined): [number, string] {
  if (by === "where") return [0, title(parent(i.path.split("\u0000")[0]))];
  if (asks(by)) {
    const c = i.dir ? undefined : cell(i, by);
    if (!COLUMNS[by].date) return c?.[0] ? [0, c[0]] : [1, i.dir ? "Folders" : "Not given"];
    i = { ...i, time: c?.[1] ?? 0 };
  }
  if (by === "made") i = { ...i, time: i.made ?? 0 };
  if (by === "kind") return [i.dir ? 0 : 1, kindOf(i)];
  if (by === "name") {
    const c = i.name[0]?.toUpperCase() ?? "";
    return /\d/.test(c) ? [0, "0 to 9"] : /\p{L}/u.test(c) ? [1, c] : [2, "Other"];
  }
  if (by === "size") {
    if (bytes === undefined) return [9, "Size not known"];
    const steps: [number, string][] = [[1 << 30, "Over 1 GB"], [100 << 20, "100 MB to 1 GB"], [10 << 20, "10 to 100 MB"], [1 << 20, "1 to 10 MB"], [1, "Under 1 MB"], [0, "Empty"]];
    const k = steps.findIndex((s) => bytes >= s[0]);
    return [k, steps[k][1]];
  }
  const start = new Date().setHours(0, 0, 0, 0);
  const d = new Date();
  const steps: [number, string][] = [[start, "Today"], [start - DAY, "Yesterday"], [start - 6 * DAY, "Last 7 days"], [new Date(d.getFullYear(), d.getMonth(), 1).getTime(), "Earlier this month"], [new Date(d.getFullYear(), 0, 1).getTime(), "Earlier this year"], [1, "Older"], [-Infinity, "No date"]];
  const k = steps.findIndex((s) => i.time >= s[0]);
  return [k, steps[k][1]];
}

export class Pane {
  root = el("section", "pane");
  private label = el("div", "pane-name cut");
  private heads = el("div", "heads");
  scroll = el("div", "scroll");
  private space = el("div", "space");
  private note = el("div", "empty");
  path = HOME;
  all: Item[] = [];
  view: Item[] = [];
  sel = new Set<string>();
  cur = -1;
  private anchor = -1;
  back: string[] = [];
  fwd: string[] = [];
  query = "";
  everywhere = false;
  /** Search the contents of files instead of their names. */
  inside = false;
  dug: { id: number; found: number; searched: number; total: number; done: boolean; ms: number; full: boolean } | null = null;
  found: Found | null = null;
  error = "";
  private sizes = new Map<string, number>();
  private live = new Map<string, HTMLElement>();
  private cols = 1;
  private groups: { title: string; from: number; count: number; top: number }[] = [];
  v: View = { ...prefs.view };
  private seq = 0;
  private spots = new Map<string, number>();
  private reveal: string | null = null;
  /** Items that just arrived here and should be selected. */
  wanted: Set<string> | null = null;
  /** They were asked for by name, so they are shown in the middle and light up. */
  private lit = false;
  private glow = new Map<string, number>();
  /** Hidden items show here until the folder is left, because one was asked for. */
  private bare = false;
  /** What was selected in each folder when it was left. */
  private held = new Map<string, string>();
  private bars = el("div", "colbar");
  private opened = false;
  /** This folder is in the cloud too. */
  private cloud = false;
  /** Results of a search in another order than the best first. */
  order: { sort: SortKey; down: boolean } | null = null;
  /** How many results are asked for. More follow when the end of the list is near. */
  private room = 1000;
  /** Values that are shown, by column. Empty means all. */
  private only = new Map<string, Set<string>>();
  private cellW = 200;
  private id = ++panes;

  constructor() {
    this.scroll.tabIndex = 0;
    this.scroll.setAttribute("role", "listbox");
    this.scroll.setAttribute("aria-multiselectable", "true");
    this.space.setAttribute("role", "presentation");
    this.scroll.append(this.space, this.note);
    this.root.append(this.label, this.heads, this.bars, this.scroll);
    this.scroll.addEventListener("scroll", () => {
      this.draw();
      this.heads.scrollLeft = this.scroll.scrollLeft;
      const s = this.scroll;
      if (this.found && !this.found.indexing && this.found.total > this.all.length && this.room < 100_000 && s.scrollTop + s.clientHeight > s.scrollHeight - 1500) (this.room *= 5), this.search(true);
    }, { passive: true });
    new ResizeObserver(() => this.layout()).observe(this.scroll);
    this.root.addEventListener("pointerdown", () => activate(this), true);
    this.scroll.addEventListener("pointerdown", (e) => this.press(e));
    // Asking Windows for its menu while the button is still down saves the wait.
    this.scroll.addEventListener("pointerdown", (e) => {
      if (e.button !== 2) return;
      const i = this.at(e.target);
      if (i >= 0 && !this.sel.has(this.view[i].path)) this.pick(i);
      else if (i < 0) this.choose([]);
      // Dragged with the right button, the drop asks what to do.
      if (i >= 0 && !this.view[i].bin && !far(this.path) && this.path !== NET) {
        const move = (m: PointerEvent) => {
          if (Math.hypot(m.clientX - e.clientX, m.clientY - e.clientY) < 8) return;
          stop();
          closeWindows();
          call("drag_out", { paths: this.selected.map((s) => s.path), right: true });
        };
        const stop = () => (removeEventListener("pointermove", move), removeEventListener("pointerup", stop));
        addEventListener("pointermove", move);
        addEventListener("pointerup", stop);
      }
      if (this.path !== BIN && this.path !== NET && !far(this.path) && (real(this.path) || i >= 0)) askWindows(this);
    });
    this.scroll.addEventListener("dblclick", (e) => {
      const i = this.at(e.target);
      if (i >= 0 && !(e.target as HTMLElement).closest("input, .check")) open(this.view[i]);
    });
    this.scroll.addEventListener("auxclick", (e) => {
      const i = this.view[this.at(e.target)];
      if (e.button === 1 && i?.dir) newTab(i.path, false);
    });
    this.scroll.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      const i = this.at(e.target);
      if (i >= 0 && !this.sel.has(this.view[i].path)) this.pick(i);
      else if (i < 0) this.choose([]);
      itemMenu(this, e.clientX, e.clientY);
    });
    this.scroll.addEventListener("wheel", (e) => {
      if (!e.ctrlKey || this.loose) return;
      e.preventDefault();
      // Like Explorer: from details up to very large pictures.
      if (!this.v.grid || this.v.mode) return this.setView(e.deltaY < 0 ? { grid: true, tile: 92, mode: undefined } : { grid: false, mode: undefined });
      const t = this.v.tile - Math.sign(e.deltaY) * 16;
      this.setView(t < 92 ? { grid: false } : { tile: Math.min(380, t) });
    });
  }

  get finding() { return !!this.query; }
  /** Items come from many folders. */
  get loose() { return this.finding || this.path.startsWith(BIG) || this.path.startsWith(DUP) || isReport(this.path); }
  private get grid() { return this.v.grid && (!this.loose || (this.path.startsWith(SIM) && !this.finding)); }
  private get mode() { return this.grid ? (this.v.mode ?? "icons") : "details"; }
  private get rowH() { return this.grid ? this.tileH : ROW(); }
  /** How large pictures are drawn. */
  private get px() { return { icons: this.v.tile - 30, list: 20, tiles: 46, content: 44, details: 20 }[this.mode]; }
  /** Columns after the name. */
  get columns(): string[] { return (this.v.cols ?? (this.path === BIN ? ["where", "time", "kind", "size"] : ["time", "kind", "size"])).filter((c) => COLUMNS[c]); }
  /** Results that belong in no order of their own. */
  private get free() { return this.loose && !this.path.startsWith(CMP) && !this.all.some((i) => i.set); }
  /** Reads columns that Windows has to be asked for, of everything here. */
  private async know(ids: string[]) {
    const l = ids.filter((c) => c && asks(c));
    if (!l.length) return;
    const all = this.all;
    await readCells(all, l, () => {});
    if (all === this.all && !this.loose) this.arrange();
  }
  setView(c: Partial<View>) {
    this.v = { ...this.v, ...c };
    const keys = Object.keys(prefs.views);
    if (keys.length > 400) delete prefs.views[keys[0]];
    prefs.views[this.path.toLowerCase()] = this.v;
    save();
    if ("sort" in c || "down" in c || "group" in c) this.finding || (this.arrange(), this.know([this.v.sort, this.v.group]));
    else this.layout(true);
    chrome();
    if ("grid" in c) this.warm(), this.measure(this.all);
  }
  /** Shows only items with one of these values in a column. None: all of them. */
  private sift(k: string, on: Set<string>) {
    on.size ? this.only.set(k, on) : this.only.delete(k);
    this.arrange();
    chrome();
  }
  private sifter(k: string, b: HTMLElement) {
    this.know([k]).then(() => {
      const groups = new Map<string, [number, number]>();
      for (const i of this.all) {
        if (!prefs.hidden && !this.bare && i.flags & (HIDDEN | SYSTEM)) continue;
        const [rank, t] = groupOf(i, k, this.bytes(i));
        groups.set(t, [rank, (groups.get(t)?.[1] ?? 0) + 1]);
      }
      const on = this.only.get(k) ?? new Set<string>();
      const l = [...groups].sort((a, b) => a[1][0] - b[1][0] || collator.compare(a[0], b[0])).slice(0, 300);
      const r = b.getBoundingClientRect();
      menu(r.left, r.bottom + 4, [
        ["Show all", "", () => this.sift(k, new Set()), !on.size],
        null,
        ...l.map(([t, [, n]]): Entry => [t, num.format(n), () => {
          const now = new Set(on);
          now.has(t) ? now.delete(t) : now.add(t);
          this.sift(k, now);
          // Several can be picked, so the list stays.
          requestAnimationFrame(() => { const h = this.heads.querySelector<HTMLElement>(`[data-k="${k}"]`); if (h) this.sifter(k, h); });
        }, false, { on: on.has(t) }]),
      ]);
    });
  }
  /** Makes a column as wide as what is in it. */
  private fit(ids: string[]) {
    const line = this.space.querySelector(".line");
    const s = getComputedStyle(line ?? this.scroll);
    const l = this.view.slice(0, 5000);
    for (const id of ids) prefs.widths[id] = Math.max(56, Math.min(620, Math.max(widest(l.map((i) => this.say(i, id)), `13px ${s.fontFamily}`) + 26, widest([this.headOf(id)], `600 13px ${s.fontFamily}`) + 34)));
    save();
    this.layout(true);
  }
  private headOf(id: string) { return id === "time" && this.path === BIN ? "Deleted" : COLUMNS[id].name; }
  /** The text of an item in a column. */
  private say(i: Item, id: string): string {
    if (id === "time") return when(i.time);
    if (id === "made") return when(i.made ?? 0);
    if (id === "kind") return kindOf(i);
    if (id === "where") return parent(i.path.split("\u0000")[0]);
    if (id === "size") return this.bytes(i) === undefined ? "" : size(this.bytes(i)!);
    const c = i.dir ? undefined : cell(i, id);
    return !c ? "" : COLUMNS[id].date ? when(c[1]) : c[0];
  }
  /** Prepares the thumbnails of the whole folder, not only those on screen. */
  private warm() {
    const px = this.px;
    const paths = this.view.filter((i) => hasPicture(i, px)).slice(0, 8000).map((i) => i.path);
    invoke("warm", { paths, size: bucket(Math.ceil(px * devicePixelRatio)) });
  }
  get selected() { return this.view.filter((i) => this.sel.has(i.path)); }
  private at(t: EventTarget | null) {
    const r = (t as HTMLElement).closest<HTMLElement>("[data-i]");
    return r ? Number(r.dataset.i) : -1;
  }

  async go(path: string, how: "new" | "back" | "fwd" | "stay" = "new", reveal?: string) {
    const seq = ++this.seq;
    const from = this.path;
    if (reveal) this.reveal = reveal;
    if (how !== "stay") {
      this.spots.set(from, this.scroll.scrollTop);
      const held = this.sel.size ? this.view[this.cur]?.name : undefined;
      if (held && !this.finding) this.held.set(from.toLowerCase(), held);
    }
    let list: Item[] = [];
    let error = "";
    let at = path;
    let cloud = false;
    try {
      if (path === BIN) list = await binItems();
      else if (path === NET || /^\\\\[^\\]+\\?$/.test(path)) {
        at = path.replace(/\\$/, "");
        if (path === NET) lookAround();
        const l = path === NET ? (computers ?? []) : await invoke<[string, string][]>("network", { path: at });
        list = l.map(([name, p]) => ({ name, path: p, size: 0, time: 0, flags: DIR, dir: true }));
        if (!l.length && path === NET && computers) error = "No computers answered. Network discovery may be turned off in Windows settings. You can still type an address such as \\\\server\\folder";
      } else if (path.startsWith(BIG)) list = found(await invoke<Listed>("largest", { scope: path.slice(BIG.length) || null }));
      else if (path.startsWith(DUP)) {
        if (how !== "stay" || this.path !== path || !this.all.length) {
          if (how !== "stay") $("status").textContent = "Comparing files";
          const g = await invoke<[number, string[]][]>("duplicates", { scope: path.slice(DUP.length) });
          list = g.flatMap(([size_, paths]) => paths.map((p) => ({ name: base(p), path: p, size: size_, time: 0, flags: 0, dir: false, set: `${paths.length} copies of ${base(paths[0])}, ${size(size_)} each` })));
        } else list = this.all.filter((i) => !gone.has(i.path));
      } else if (isSsh(path)) {
        if (how !== "stay" && !isSsh(from)) $("status").textContent = waitingFor(path);
        [at, list] = await ssh.list(path);
      } else if (isDev(path)) {
        if (how !== "stay") $("status").textContent = "Reading the device";
        list = await device.list(path);
        // A locked phone shows no storage, and nobody tells when it is unlocked.
        if (!list.length && !device.above(path)) setTimeout(() => this.path === path && !this.all.length && this.refresh(), 2500);
      } else if (path.startsWith(LIB)) {
        if (!libraries.length) libraries = await invoke("libraries");
        const dirs = libFolders(path);
        if (!dirs.length) throw "This library no longer exists";
        const all = await Promise.all(dirs.map((d) => invoke<Listing>("list", { path: d }).catch(() => null)));
        list = all.flatMap((l) => (l ? itemsOf(l, all.length > 1 ? l.path : undefined) : []));
      } else if (!real(path) && path !== HOME) {
        if (how !== "stay" && waitingFor(path)) $("status").textContent = waitingFor(path);
        list = (await loadSpecial(path, this, how === "stay")) ?? [];
      } else if (real(path)) {
        const l = await invoke<Listing>("list", { path });
        at = l.path;
        cloud = l.cloud;
        list = itemsOf(l);
      }
    } catch (e) {
      error = String(e);
    }
    if (seq !== this.seq) return;
    if (how === "new" && at !== from) this.back.push(from), (this.fwd = []);
    if (how === "back") this.back.pop(), this.fwd.push(from);
    if (how === "fwd") this.fwd.pop(), this.back.push(from);
    const moved = at !== from || how !== "stay" || !this.opened;
    if (moved && !this.reveal && how !== "stay") {
      // Coming out of a folder selects it. Going back otherwise selects what was selected there.
      const top = at.endsWith("\\") ? at : `${at}\\`;
      const out = real(at) && from.toLowerCase().startsWith(top.toLowerCase()) ? from.slice(top.length).split("\\")[0] : "";
      this.reveal = out || (how === "new" ? null : (this.held.get(at.toLowerCase()) ?? null));
    }
    if (leaving.size) list = list.filter((i) => !away(i.path));
    setTimeout(askGit, 0, this);
    // Nothing changed, so nothing is drawn again.
    if (!moved && !this.finding && !this.reveal && !this.wanted && error === this.error && same(list, this.all)) return;
    this.opened = true;
    this.path = at;
    this.error = error;
    this.cloud = cloud;
    if (moved) {
      if (ready && how === "new" && !error) visited(at);
      this.order = null;
      this.room = 1000;
      this.only.clear();
      this.everywhere = this.inside = false;
      this.query = "";
      this.found = this.dug = null;
      this.sel.clear();
      this.cur = this.anchor = -1;
      if (at.toLowerCase() !== from.toLowerCase()) this.bare = false, this.glow.clear();
    }
    this.all = list;
    if (moved) {
      this.sizes.clear();
      const media = list.length > 7 && list.filter(isMedia).length > list.length * 0.6;
      this.v = { ...(prefs.views[at.toLowerCase()] ?? { ...prefs.view, ...(media || at.startsWith(SIM) ? { grid: true, tile: at.startsWith(SIM) ? 188 : 156 } : {}) }) };
    }
    if (!this.finding) this.arrange();
    if (moved) this.scroll.scrollTop = this.spots.get(at) ?? 0;
    if (this.reveal) {
      const i = this.view.findIndex((x) => x.name.toLowerCase() === this.reveal!.toLowerCase());
      this.reveal = null;
      if (i >= 0) this.pick(i);
    }
    if (this.wanted) this.take();
    chrome();
    if (moved && ready) this.arrive(at === from ? 0 : how === "back" || from.toLowerCase().startsWith(at.toLowerCase()) ? -1 : 1);
    if (moved) save(), watchAll();
    if (!real(at) || this.finding) return;
    if (moved && !error) this.warm();
    this.know([this.v.sort, this.v.group, ...this.only.keys()]);
    if (this.grid && this.v.sort !== "size" && this.v.group !== "size") return;
    // The folder is on the screen; sizes follow, and nobody waits for them.
    this.measure(list).then(() => {
      if (seq === this.seq && !this.finding && (this.v.sort === "size" || this.v.group === "size")) this.arrange();
    });
  }
  /** Selects what is wanted here. */
  private take() {
    const w = this.wanted!;
    const lit = this.lit;
    this.wanted = null;
    this.lit = false;
    const is = (x: Item) => w.has(x.path.toLowerCase());
    if (lit && !this.view.some(is) && this.all.some(is)) {
      this.bare = true;
      this.arrange();
      toast("This item is hidden. Hidden items show here until you leave the folder");
    }
    const i = this.view.findIndex(is);
    if (i < 0) return void (lit && toast(`${base([...w][0])} isn't in this folder any more`));
    this.pick(i);
    this.sel = new Set(this.view.filter(is).map((x) => x.path));
    if (lit) {
      const now = performance.now();
      this.sel.forEach((p) => this.glow.set(p, now));
      setTimeout(() => (this.sel.forEach((p) => this.glow.delete(p)), this.draw()), 2200);
      this.show(i, true);
    }
    this.draw();
    chrome();
  }
  /** Another program, or a report, points at items of this folder. */
  async point(w: Set<string>) {
    this.wanted = new Set([...(this.wanted ?? []), ...w]);
    this.lit = true;
    if (this.finding) this.query = "", (this.found = this.dug = null);
    else if (this.opened && !this.error && [...w].every((p) => this.all.some((i) => i.path.toLowerCase() === p))) return this.take();
    await this.go(this.path, "stay");
  }
  /** The new folder comes in from the side it lies on. Short, and never in the way of a click. */
  private arrive(side: number) {
    if (still.matches) return;
    const e = this.scroll.hidden ? (this.root.querySelector<HTMLElement>(".home, .map") ?? this.scroll) : this.scroll;
    e.getAnimations().forEach((a) => a.cancel());
    e.animate([{ opacity: 0, translate: `${side * 10}px 0` }], { duration: 130, easing: "cubic-bezier(.2, .8, .3, 1)" });
  }
  /** Folder sizes come from the index a moment after the names. */
  private async measure(list: Item[]) {
    const dirs = list.filter((i) => i.dir);
    if (!dirs.length || !real(this.path)) return;
    const s = await invoke<([number, number] | null)[]>("folder_sizes", { paths: dirs.map((d) => d.path) });
    if (list !== this.all) return;
    dirs.forEach((d, i) => s[i] && this.sizes.set(d.path, s[i]![0]));
    this.draw(true);
  }
  refresh = () => (compared.delete(this), this.path === NET && (computers = null), this.finding ? this.search() : this.go(this.path, "stay"));

  async search(stay = false) {
    if (!this.query.trim()) {
      if (this.dug) invoke("grep", { id: 0, query: "", scope: null });
      if (this.found?.live) invoke("search_end");
      this.found = this.dug = null;
      this.query = "";
      return this.go(this.path, "stay");
    }
    if (this.inside) return this.dig();
    if (this.dug) invoke("grep", { id: 0, query: "", scope: null });
    this.dug = null;
    const q = this.query;
    const scope = this.everywhere || !real(this.path) ? null : this.path;
    if (!stay) this.room = 1000;
    // In another order the best 1,000 are not the ones wanted first.
    const f = await invoke<Found>("search", { query: q, scope, limit: this.order ? Math.max(20_000, this.room) : this.room });
    if (q !== this.query) return;
    this.found = f;
    this.error = "";
    const keep = this.view[this.cur]?.path;
    this.all = found(f).filter((i) => !away(i.path));
    this.view = this.ordered(this.all);
    if (stay) {
      const there = new Set(this.view.map((i) => i.path));
      this.sel.forEach((p) => there.has(p) || this.sel.delete(p));
      this.cur = this.view.findIndex((i) => i.path === keep);
    } else {
      this.cur = this.view.length ? 0 : -1;
      this.sel = new Set(this.view.slice(0, 1).map((i) => i.path));
      this.scroll.scrollTop = 0;
    }
    this.layout(true);
    chrome();
    if (q.trim().length > 2 && !/[:*?]/.test(q)) this.words(q, scope);
    // Only what can be seen soon: measuring hundreds of big folders is not free.
    const list = this.all;
    const near = list.slice(0, 60).filter((i) => i.dir);
    const s = near.length ? await invoke<([number, number] | null)[]>("folder_sizes", { paths: near.map((d) => d.path) }) : [];
    if (list !== this.all) return;
    near.forEach((d, i) => s[i] && this.sizes.set(d.path, s[i]![0]));
    this.draw(true);
  }

  /** Photos in which this can be read follow the names. */
  private async words(q: string, scope: string | null) {
    const l = await invoke<Dug["rows"]>("photo_words", { query: q, scope });
    if (q !== this.query || !l.length || this.inside) return;
    const had = new Set(this.all.map((i) => i.path));
    const first = !this.all.length;
    this.all.push(...l.filter((r) => !had.has(r.path) && !away(r.path)).map((r) => ({ name: base(r.path), path: r.path, size: r.size, time: r.time, flags: 0, dir: false, snip: r.snip })));
    this.reorder();
    if (first) (this.cur = 0), (this.sel = new Set([this.view[0].path]));
    this.layout();
    chrome();
  }
  /** Results in the order that was asked for. */
  private ordered(l: Item[]) {
    const o = this.order;
    if (!o || !this.free) return l;
    const way = o.down ? -1 : 1;
    const f: Record<string, (a: Item, b: Item) => number> = {
      name: () => 0,
      time: (a, b) => a.time - b.time,
      size: (a, b) => (this.bytes(a) ?? -1) - (this.bytes(b) ?? -1),
      where: (a, b) => collator.compare(parent(a.path), parent(b.path)),
    };
    return [...l].sort((a, b) => way * ((f[o.sort] ?? f.name)(a, b) || collator.compare(a.name, b.name)));
  }
  private reorder() {
    const keep = this.view[this.cur]?.path;
    this.view = this.ordered(this.all);
    this.cur = keep ? this.view.findIndex((i) => i.path === keep) : -1;
  }

  /** Looks inside files. Results come in while it reads. */
  private dig() {
    const id = ++digs;
    this.found = null;
    this.error = "";
    this.dug = { id, found: 0, searched: 0, total: 0, done: false, ms: 0, full: false };
    this.all = [];
    this.view = [];
    this.sel.clear();
    this.cur = -1;
    this.scroll.scrollTop = 0;
    this.layout(true);
    chrome();
    call("grep", { id, query: this.query, scope: this.everywhere || !real(this.path) ? null : this.path });
  }
  came(n: Dug) {
    if (!this.dug || n.id !== this.dug.id) return;
    const first = !this.all.length;
    this.all.push(...n.rows.map((r) => ({ name: base(r.path), path: r.path, size: r.size, time: r.time, flags: 0, dir: false, snip: r.snip, line: r.line })));
    this.reorder();
    this.dug = { ...n, found: this.all.length };
    if (first && this.all.length) (this.cur = 0), (this.sel = new Set([this.view[0].path]));
    if (n.rows.length || n.done) this.layout();
    chrome();
  }

  /** Takes rows away at once, before the files are really gone. */
  drop(paths: Set<string>) {
    if (!this.all.some((i) => paths.has(i.path.toLowerCase()))) return;
    const left = (i: Item) => !paths.has(i.path.toLowerCase());
    const was = this.view[this.cur];
    // What follows the deleted items is next, or what comes before them.
    const last = this.view.findLastIndex((i) => !left(i) && this.sel.has(i.path));
    const next = last < 0 ? undefined : (this.view.slice(last + 1).find(left) ?? this.view.slice(0, last).findLast(left));
    this.all = this.all.filter(left);
    this.view = this.view.filter(left);
    if (last >= 0) this.sel = new Set(next ? [next.path] : []);
    this.cur = this.view.indexOf(next ?? was);
    this.anchor = this.cur;
    this.layout(true);
    if (next) this.show(this.cur);
    chrome();
  }

  bytes(i: Item) { return i.dir ? (i.size && !real(this.path) ? i.size : this.sizes.get(i.path)) : i.size; }

  private tags = new Map<string, [number, string]>();
  arrange() {
    const keep = this.view[this.cur]?.path;
    const only = this.loose ? [] : [...this.only];
    const list = this.all.filter((i) => (prefs.hidden || this.bare || this.loose || !(i.flags & (HIDDEN | SYSTEM))) && only.every(([k, on]) => on.has(groupOf(i, k, this.bytes(i))[1])));
    const { sort, down, group } = this.v;
    const known = (i: Item): Cell => (i.dir ? undefined : cell(i, sort)) ?? ["", 0];
    const way = down ? -1 : 1;
    const by: Record<SortKey, (a: Item, b: Item) => number> = {
      name: () => 0,
      time: (a, b) => a.time - b.time,
      kind: (a, b) => collator.compare(kindOf(a), kindOf(b)),
      size: (a, b) => (this.bytes(a) ?? -1) - (this.bytes(b) ?? -1),
      made: (a, b) => (a.made ?? 0) - (b.made ?? 0),
      where: (a, b) => collator.compare(this.say(a, "where"), this.say(b, "where")),
    };
    const f = by[sort] ?? (asks(sort) ? (a: Item, b: Item) => { const [x, y] = [known(a), known(b)]; return x[1] - y[1] || collator.compare(x[0], y[0]); } : by.name);
    // A library keeps its folders apart.
    const part = new Map<string | undefined, number>();
    if (this.path.startsWith(LIB) && !group) for (const i of list) part.has(i.set) || part.set(i.set, part.size);
    // By size, folders and files compete; otherwise folders come first.
    const mixed = sort === "size" || !!group;
    this.tags.clear();
    if (group && !this.loose) for (const i of list) this.tags.set(i.path, groupOf(i, group, this.bytes(i)));
    const tag = (a: Item, b: Item) => {
      if (part.size > 1) return part.get(a.set)! - part.get(b.set)!;
      const [x, y] = [this.tags.get(a.path), this.tags.get(b.path)];
      return x && y ? x[0] - y[0] || collator.compare(x[1], y[1]) : 0;
    };
    // Reports arrive in the order that matters.
    this.view = this.loose ? this.ordered(list) : list.sort((a, b) => tag(a, b) || (mixed ? 0 : Number(b.dir) - Number(a.dir)) || way * (f(a, b) || collator.compare(a.name, b.name)));
    const there = new Set(this.view.map((i) => i.path));
    this.sel.forEach((p) => there.has(p) || this.sel.delete(p));
    this.cur = keep ? this.view.findIndex((i) => i.path === keep) : -1;
    this.layout(true);
  }

  layout(fresh = false) {
    const grid = this.grid;
    const w = this.scroll.clientWidth - 24;
    const mode = this.mode;
    if (mode === "list" && (fresh || this.cellW === 200)) this.cellW = Math.max(150, Math.min(360, widest(this.view.slice(0, 5000).map((i) => i.name), `14px ${getComputedStyle(this.scroll).fontFamily}`) + (prefs.checks ? 86 : 62)));
    this.cols = !grid || mode === "content" ? 1 : Math.max(1, Math.floor(w / (mode === "icons" ? this.v.tile : mode === "list" ? this.cellW : 270)));
    this.groups = [];
    let y = 0;
    const name = (i: Item) => (this.finding ? "" : this.v.group && this.tags.size ? (this.tags.get(i.path)?.[1] ?? "") : (i.set ?? this.tags.get(i.path)?.[1] ?? ""));
    for (let i = 0; i < this.view.length; ) {
      const t = name(this.view[i]);
      let n = i + 1;
      while (n < this.view.length && name(this.view[n]) === t) n++;
      this.groups.push({ title: t, from: i, count: n - i, top: y });
      y += (t ? HEAD : 0) + Math.ceil((n - i) / this.cols) * this.rowH;
      i = n;
    }
    this.space.style.height = `${y + 60}px`;
    this.root.style.setProperty("--row", `${ROW()}px`);
    this.setCols();
    this.root.classList.toggle("finding", this.loose);
    this.root.classList.toggle("checks", prefs.checks);
    this.scroll.setAttribute("aria-label", this.finding ? "Search results" : title(this.path));
    const map = this.path.startsWith(MAP);
    const special = (this.path === HOME || map) && !this.finding;
    this.heads.hidden = grid || special || !!this.error;
    this.drawHeads();
    this.drawBars(grid && !special && this.cols > 1 && this.view.length > this.cols);
    this.draw(fresh);
    this.drawNote();
    this.root.querySelector(".home")?.remove();
    // The map measures again only when another folder is shown.
    const shown = this.root.querySelector<HTMLElement>(".map");
    if (shown && (!special || shown.dataset.of !== this.path || fresh)) shown.remove();
    this.root.querySelector(".banner")?.remove();
    this.scroll.hidden = special;
    if (special && !map) this.root.append(homeView());
    if (special && map && !this.root.querySelector(".map")) this.root.append(mapView(this));
    if (special && map) this.root.querySelector<HTMLElement>(".map")!.dataset.of = this.path;
    const note = !this.finding && !this.error && banner(this);
    if (note) this.heads.before(note);
    if (this.only.size && !this.loose) {
      const b = el("div", "banner");
      b.append(el("span", "dim", `${num.format(this.view.length)} of ${nItems(this.all.length)} match the filter`), button("Show all", "btn", () => (this.only.clear(), this.arrange(), chrome())));
      this.heads.before(b);
    }
    if (this.path === BIN && !this.finding) {
      const b = el("div", "banner");
      const row = el("div", "row");
      const restore = button("Restore", "btn", () => restoreBin(this));
      restore.disabled = !this.sel.size;
      const empty = button("Empty Recycle Bin", "btn", emptyBin);
      empty.disabled = !this.all.length;
      row.append(restore, empty);
      b.append(el("span", "dim", "Deleted items stay here until you empty it"), row);
      this.heads.before(b);
    }
    if (this.path.startsWith(SIM) && this.all.length && !this.finding) {
      const b = el("div", "banner");
      const rest = this.view.filter((i) => !i.best);
      b.append(el("span", "dim", `The best of each comes first. The others take ${size(rest.reduce((n, i) => n + i.size, 0))}`), button("Select all but the best", "btn", () => this.choose(this.view.filter((i) => !i.best).map((i) => i.path))));
      this.heads.before(b);
    }
    if (this.path.startsWith(DUP) && this.all.length && !this.finding) {
      const b = el("div", "banner");
      const extra = () => {
        const firsts = new Set<string>();
        return this.view.filter((i) => firsts.has(i.set! + i.size) || !firsts.add(i.set! + i.size));
      };
      const x = extra();
      b.append(el("span", "dim", `${size(x.reduce((n, i) => n + i.size, 0))} could be freed. Contents were compared, not only names`), button("Select all but one of each", "btn", () => this.choose(x.map((i) => i.path))));
      this.heads.before(b);
    }
    this.label.textContent = title(this.path);
  }
  private setCols() {
    const ids = this.columns;
    this.root.style.setProperty("--cols", this.loose ? (this.dug ? "minmax(0, 2fr) minmax(0, 3fr) 150px 92px" : "minmax(0, 1fr) minmax(0, 1fr) 150px 92px") : `minmax(160px, 1fr)${ids.map((c) => ` ${widthOf(c)}px`).join("")}`);
    // More columns than fit make the list wider than the window.
    this.root.style.setProperty("--wide", this.loose || this.grid ? "0px" : `${ids.reduce((n, c) => n + widthOf(c), 160) + 34}px`);
  }
  private get tileH() { if (this.mode !== "icons") return this.mode === "list" ? ROW() : this.mode === "tiles" ? 68 : 62; return Math.round(this.v.tile * (this.v.tile > 150 ? 0.88 : 1)) + (this.path.startsWith(SIM) ? 40 : 22); }
  private groupAt(i: number) { return this.groups.findLastIndex((g) => g.from <= i); }
  private place(i: number) {
    const g = this.groups[this.groupAt(i)];
    return { col: (i - g.from) % this.cols, y: g.top + (g.title ? HEAD : 0) + Math.floor((i - g.from) / this.cols) * this.rowH };
  }
  /** Items whose row touches this stretch of the list. */
  private *between(top: number, end: number): Generator<number> {
    for (const g of this.groups) {
      const y = g.top + (g.title ? HEAD : 0);
      const rows = Math.ceil(g.count / this.cols);
      if (y > end || y + rows * this.rowH < top) continue;
      const a = Math.max(0, Math.floor((top - y) / this.rowH)), b = Math.min(rows - 1, Math.floor((end - y) / this.rowH));
      for (let i = g.from + a * this.cols; i < Math.min(g.from + g.count, g.from + (b + 1) * this.cols); i++) yield i;
    }
  }

  private drawHeads() {
    const h: [string, SortKey | null, string][] = this.loose
      ? [["Name", "name", ""], this.dug ? ["Text", null, "c2"] : ["Folder", "where", "c2"], this.dug ? ["Folder", "where", "c3"] : ["Modified", "time", "c3"], ["Size", "size", "num"]]
      : [["Name", "name", ""], ...this.columns.map((c): [string, string, string] => [this.headOf(c), c, COLUMNS[c].right ? "num" : "c2"])];
    const by = this.loose ? this.order : this.v;
    const free = !this.loose || this.free;
    let dragged = false;
    this.heads.replaceChildren(
      ...h.map(([t, k, c]) => {
        const b = button("", `${c} ${k && k === by?.sort ? `by ${by.down ? "down" : ""}` : ""}`, () => (dragged ? (dragged = false) : k && free && this.sortBy(k)));
        b.append(el("span", "cut", t));
        if (k) b.dataset.k = k;
        if (!c && prefs.checks) {
          const all = el("i", `check${this.view.length && this.sel.size === this.view.length ? " on" : ""}`);
          all.title = "Select everything";
          all.onclick = (e) => (e.stopPropagation(), this.choose(this.sel.size === this.view.length ? [] : this.view.map((i) => i.path)));
          b.prepend(all);
        }
        if (!k || this.loose) return b;
        if (this.only.has(k)) b.classList.add("sifted");
        const f = el("i", "sift");
        f.title = `Show only some, by ${t.toLowerCase()}`;
        f.onclick = (e) => (e.stopPropagation(), this.sifter(k, b));
        f.onpointerdown = (e) => e.stopPropagation();
        b.append(f);
        if (!c) return b;
        // Dragged sideways, a column goes elsewhere.
        b.onpointerdown = (d) => {
          if (d.button) return;
          const move = (m: PointerEvent) => {
            if (!dragged && Math.abs(m.clientX - d.clientX) < 8) return;
            dragged = true;
            b.classList.add("lifted");
            b.style.translate = `${m.clientX - d.clientX}px`;
          };
          const up = (m: PointerEvent) => {
            removeEventListener("pointermove", move);
            if (!dragged) return;
            const others = [...this.heads.querySelectorAll<HTMLElement>("button[data-k]")].filter((x) => x !== b && x.dataset.k !== "name");
            const cols = this.columns.filter((x) => x !== k);
            const at = others.findIndex((x) => { const r = x.getBoundingClientRect(); return m.clientX < r.left + r.width / 2; });
            cols.splice(at < 0 ? cols.length : at, 0, k);
            setTimeout(() => ((dragged = false), this.setView({ cols })));
          };
          addEventListener("pointermove", move);
          addEventListener("pointerup", up, { once: true });
        };
        // The left edge of a column can be dragged.
        const grip = el("i", "grip");
        grip.onclick = (e) => e.stopPropagation();
        grip.onpointerdown = (d) => {
          d.stopPropagation();
          grip.setPointerCapture(d.pointerId);
          const was = widthOf(k);
          grip.onpointermove = (m) => {
            prefs.widths[k] = Math.max(56, Math.min(620, was + d.clientX - m.clientX));
            this.setCols();
          };
          grip.onpointerup = () => ((grip.onpointermove = null), save());
        };
        grip.title = "Drag to resize, double click to fit";
        grip.ondblclick = (e) => (e.stopPropagation(), this.fit([k]));
        b.append(grip);
        return b;
      }),
    );
    this.heads.scrollLeft = this.scroll.scrollLeft;
    this.heads.oncontextmenu = (e) => {
      e.preventDefault();
      if (this.loose) return;
      const k = (e.target as HTMLElement).closest<HTMLElement>("[data-k]")?.dataset.k;
      menu(e.clientX, e.clientY, [
        ["Size this column to fit", "", () => this.fit([k!]), !k || k === "name"],
        ["Size all columns to fit", "", () => this.fit(this.columns)],
        null,
        ...columnEntries(this),
      ]);
    };
  }
  sortBy(k: SortKey) {
    if (this.loose) {
      const o = this.order;
      const first = k === "size" || k === "time";
      // The third click brings back the best matches first.
      this.order = o?.sort !== k ? { sort: k, down: first } : o.down === first ? { sort: k, down: !first } : null;
      if (this.found && this.found.total > this.all.length) return void this.search(true);
      this.reorder();
      this.scroll.scrollTop = 0;
      this.layout(true);
      return chrome();
    }
    const same = this.v.sort === k;
    this.setView({ sort: k, down: same ? !this.v.down : k === "size" || k === "time" });
  }

  /** One handle above each column of the grid: a click selects the column. */
  private drawBars(on: boolean) {
    this.bars.hidden = !on;
    if (!on || this.bars.childElementCount === this.cols) return;
    let from = -1;
    let keep = new Set<string>();
    const pull = (to: number) => {
      const [a, b] = [Math.min(from, to), Math.max(from, to)];
      this.sel = new Set(keep);
      this.view.forEach((it, i) => {
        const c = this.place(i).col;
        if (c >= a && c <= b) this.sel.add(it.path);
      });
      this.cur = this.anchor = this.view.findIndex((_, i) => this.place(i).col === from);
      this.draw();
      chrome();
    };
    this.bars.replaceChildren(
      ...Array.from({ length: this.cols }, (_, c) => {
        const b = button("", "", () => {});
        b.title = "Select this column";
        b.setAttribute("aria-label", `Select column ${c + 1}`);
        b.tabIndex = -1;
        b.onpointerdown = (e) => {
          if (e.button) return;
          from = c;
          keep = new Set(e.ctrlKey ? this.sel : []);
          pull(c);
          addEventListener("pointerup", () => ((from = -1), this.scroll.focus()), { once: true });
        };
        b.onpointerenter = () => from >= 0 && pull(c);
        return b;
      }),
    );
  }
  /** The rectangle between two items, like a block of cells. */
  private block(a: number, b: number) {
    const [p, q] = [this.place(a), this.place(b)];
    const [l, r, t, u] = [Math.min(p.col, q.col), Math.max(p.col, q.col), Math.min(p.y, q.y), Math.max(p.y, q.y)];
    const out = new Set<string>();
    for (const i of this.between(t + 1, u + 1)) {
      const c = this.place(i).col;
      if (c >= l && c <= r) out.add(this.view[i].path);
    }
    return out;
  }
  /** Alt+Shift+arrows: grows the rectangle from where it began. */
  grow(dx: number, dy: number) {
    if (this.cur < 0) return;
    if (this.anchor < 0) this.anchor = this.cur;
    const n = this.cur + dx;
    const to = dy ? this.below(this.cur, dy) : n < 0 || n >= this.view.length || this.place(n).y !== this.place(this.cur).y ? this.cur : n;
    this.cur = to;
    this.sel = this.block(this.anchor, to);
    this.show(to);
    this.draw();
    chrome();
  }

  private drawNote() {
    const n = this.note;
    n.replaceChildren();
    if (this.view.length || ((this.path === HOME || this.path.startsWith(MAP)) && !this.finding)) return;
    const say = (a: string, b = "") => n.append(el("b", "", a), el("span", "", b));
    if (this.path === NET && !computers && !this.finding) return say("Looking for computers", "This can take half a minute. An address such as \\\\server\\folder works right away");
    if (this.error) {
      say(this.path === NET ? "Nothing found on the network" : "This folder can't be opened", this.error);
      if (this.error === "Access denied") n.append(button("Open in File Explorer", "btn", () => call("open_path", { path: this.path, verb: "explore" })));
    } else if (this.finding) {
      if (this.dug) {
        if (!this.dug.done) return say("Reading files");
        say("No file here has this text", this.everywhere ? "Folders that only programs fill are left out" : "Only this folder was searched, without the folders programs fill");
        if (!this.everywhere && real(this.path)) n.append(button("Search the whole PC", "btn", () => ((this.everywhere = true), this.search())));
        return;
      }
      if (!this.found) return;
      say(this.found.live && this.found.indexing ? "Searching" : "Nothing found", this.found.live ? (this.found.indexing ? "This place has no index, so its folders are read one by one. Results appear as they come in" : "") : this.found.indexing ? "Still reading your drives. Results appear as they come in" : this.everywhere ? "" : "Only this folder was searched");
      if (!this.everywhere && real(this.path)) n.append(button("Search the whole PC", "btn", () => ((this.everywhere = true), this.search())));
    } else if (this.only.size && this.all.length) say("Nothing here matches the filter");
    else if (this.all.length) say("Only hidden items here", "Press Ctrl+H to show them");
    else if (nothing(this.path)) say(...nothing(this.path)!);
    else if (this.path.startsWith(DUP)) say("No duplicates here", "Files under 4 KB are left out");
    else say(this.path === BIN ? "The Recycle Bin is empty" : "This folder is empty", this.path === BIN ? "" : "Drop files here or press Ctrl+V");
  }

  draw(fresh = false) {
    const grid = this.grid;
    const rh = this.rowH;
    const top = this.scroll.scrollTop;
    const low = top + this.scroll.clientHeight;
    const show = [...this.between(top - rh * 3, low + rh * 3)];
    if (fresh) {
      if (renaming?.pane === this) return;
      this.live.clear();
      this.space.replaceChildren();
    }
    const want = new Set<string>();
    for (const g of this.groups) {
      if (!g.title || g.top > low + HEAD || g.top < top - HEAD) continue;
      const key = `group:${g.from}`;
      want.add(key);
      if (this.live.has(key)) continue;
      const h = button("", "group", () => this.choose(this.view.slice(g.from, g.from + g.count).map((i) => i.path)));
      h.append(el("b", "cut", g.title), el("span", "dim", num.format(g.count)));
      h.title = "Select this group";
      h.style.top = `${g.top}px`;
      this.live.set(key, h);
      this.space.append(h);
    }
    const w = (this.scroll.clientWidth - 24) / this.cols;
    const gap = this.mode === "list" ? 2 : 6;
    this.ask(show);
    for (const i of show) {
      const it = this.view[i];
      const key = it.bin ?? it.path;
      want.add(key);
      let r = this.live.get(key);
      if (!r) {
        r = grid ? this.tile(it) : this.row(it);
        this.live.set(key, r);
        this.space.append(r);
      }
      r.dataset.i = String(i);
      const on = this.sel.has(it.path);
      r.setAttribute("aria-selected", String(on));
      r.setAttribute("aria-posinset", String(i + 1));
      r.setAttribute("aria-setsize", String(this.view.length));
      if (i === this.cur && this.scroll.getAttribute("aria-activedescendant") !== r.id) this.scroll.setAttribute("aria-activedescendant", r.id);
      r.classList.toggle("sel", on);
      r.classList.toggle("cur", i === this.cur);
      r.classList.toggle("faint", !!(it.flags & HIDDEN) || cutPaths.has(it.path));
      const lit = this.glow.get(it.path);
      if (r.classList.toggle("lit", lit !== undefined)) r.style.setProperty("--since", `${Math.round(lit! - performance.now())}ms`);
      if (grid) {
        const at = this.place(i);
        Object.assign(r.style, { left: `${12 + at.col * w}px`, top: `${8 + at.y}px`, width: `${w - gap}px`, height: `${rh - gap}px` });
      } else r.style.top = `${this.place(i).y + 2}px`;
    }
    for (const [k, r] of this.live) if (!want.has(k)) r.remove(), this.live.delete(k);
    if (this.cur < 0) this.scroll.removeAttribute("aria-activedescendant");
  }
  private asking = 0;
  /** Reads what the columns on screen still miss. */
  private ask(show: number[]) {
    const ids = this.grid || this.loose ? [] : this.columns.filter(asks);
    if (!ids.length) return;
    const now = ++this.asking;
    // Fast scrolling passes over most rows.
    setTimeout(() => {
      if (now !== this.asking) return;
      readCells(show.map((i) => this.view[i]).filter(Boolean), ids, () => {
        for (const r of this.live.values()) {
          const i = this.view[Number(r.dataset.i)];
          if (i) r.querySelectorAll<HTMLElement>("[data-c]").forEach((c) => (c.textContent = c.title = this.say(i, c.dataset.c!)));
        }
      });
    }, 40);
  }

  private static rows = 0;
  /** What every row and tile has: a name for screen readers, a box to tick, a place to drop on. */
  private entry(cls: string, i: Item) {
    const r = el("div", cls);
    r.id = `r${this.id}-${++Pane.rows}`;
    r.setAttribute("role", "option");
    const state = [i.flags & HIDDEN ? "hidden" : "", isLink(i) ? "link" : "", i.flags & AWAY ? "only in the cloud" : ""];
    r.setAttribute("aria-label", [i.name, kindOf(i), i.dir && this.bytes(i) === undefined ? "" : size(this.bytes(i) ?? 0), when(i.time), ...(this.loose ? [`in ${title(parent(i.path))}`] : []), ...state].filter(Boolean).join(", "));
    if (i.dir && !i.bin) r.dataset.drop = i.path;
    if (prefs.checks) r.append(el("i", "check"));
    return r;
  }
  private cloudMark(i: Item) {
    if (!this.cloud) return null;
    const [t, svg] = CLOUD[i.flags & AWAY ? "away" : i.flags & KEPT ? "kept" : "here"];
    const m = el("i", "cloud");
    m.title = t;
    m.innerHTML = svg;
    return m;
  }

  private row(i: Item) {
    const r = this.entry("line", i);
    const who = el("div", "who");
    const text = el("span", "cut text", i.name);
    text.title = i.bin ? i.path.split("\u0000")[0] : i.name;
    who.append(...r.querySelectorAll(".check"), picture(i, 20), text);
    const cl = this.cloudMark(i);
    if (cl) who.append(cl);
    const c = tagOf(i.path);
    if (c) who.append(dot(c));
    const m = markOf(this, i);
    if (m) who.append(m);
    if (!this.loose) {
      r.append(who, ...this.columns.map((c) => {
        const t = this.say(i, c);
        const s = el("span", `dim cut ${COLUMNS[c].right ? "num" : "c2"}`, t);
        s.dataset.c = c;
        if (c !== "size") s.title = t;
        return s;
      }));
      return r;
    }
    const b = this.bytes(i);
    const sz = el("span", "dim num", b === undefined ? "" : i.plus ? `+${size(b)}` : size(b));
    r.append(who, ...(i.snip ? [snippet(i), Object.assign(el("span", "dim cut c3", title(parent(i.path))), { title: parent(i.path) })] : [Object.assign(el("span", "dim cut c2", lies(this, i)), { title: parent(i.path) }), el("span", "dim c3", when(i.time))]), sz);
    return r;
  }
  private tile(i: Item) {
    const mode = this.mode;
    const r = this.entry(mode === "icons" ? "tile" : `tile flat ${mode}`, i);
    if (mode === "icons") r.append(picture(i, this.v.tile - 30), el("span", "text", i.name));
    else {
      const mid = el("div", "told");
      mid.append(el("span", "text cut", i.name));
      const b = i.dir && this.bytes(i) === undefined ? "" : size(this.bytes(i) ?? 0);
      if (mode === "tiles") mid.append(el("span", "dim cut", kindOf(i)), el("span", "dim cut", b));
      if (mode === "content") mid.append(el("span", "dim cut", kindOf(i)));
      r.append(picture(i, this.px), mid);
      if (mode === "content") {
        const far = el("div", "facts dim");
        far.append(el("span", "", when(i.time)), el("span", "", b));
        r.append(far);
      }
    }
    const cl = this.cloudMark(i);
    if (cl) r.append(cl);
    if (i.note) {
      const n = el("span", "note dim cut", i.note);
      if (i.best) n.prepend(el("b", "best", "Best"), " ");
      r.append(n);
    }
    const c = tagOf(i.path);
    if (c) r.append(dot(c));
    const m = markOf(this, i);
    if (m) r.append(m);
    r.title = this.loose ? i.path : i.name;
    return r;
  }

  /* Selecting */

  choose(paths: Iterable<string>) {
    this.sel = new Set(paths);
    this.draw();
    chrome();
  }
  pick(i: number, e: { ctrlKey?: boolean; shiftKey?: boolean } = {}) {
    const it = this.view[i];
    if (!it) return;
    if (e.shiftKey && this.anchor >= 0) {
      const [a, b] = [Math.min(this.anchor, i), Math.max(this.anchor, i)];
      const range = this.view.slice(a, b + 1).map((x) => x.path);
      this.sel = new Set(e.ctrlKey ? [...this.sel, ...range] : range);
    } else {
      if (e.ctrlKey) this.sel.has(it.path) ? this.sel.delete(it.path) : this.sel.add(it.path);
      else this.sel = new Set([it.path]);
      this.anchor = i;
    }
    this.cur = i;
    this.show(i);
    this.draw();
    chrome();
  }
  private show(i: number, middle = false) {
    const h = this.rowH;
    const y = this.place(i).y;
    const s = this.scroll;
    if (middle) return void (s.scrollTop = y - (s.clientHeight - h) / 2);
    if (y < s.scrollTop) s.scrollTop = y;
    else if (y + h + 8 > s.scrollTop + s.clientHeight) s.scrollTop = y + h + 8 - s.clientHeight;
  }
  /** Ctrl and the arrows: only the frame moves, so more can be added with Ctrl+Space. */
  pass(i: number) {
    this.cur = Math.max(0, Math.min(this.view.length - 1, i));
    if (!this.view.length) return void (this.cur = -1);
    this.show(this.cur);
    this.draw();
  }
  step(dx: number, dy: number, e: KeyboardEvent) {
    if (!this.view.length) return;
    const page = Math.max(1, Math.floor(this.scroll.clientHeight / this.rowH) - 1);
    let n = this.cur < 0 ? 0 : this.cur + dx;
    if (this.cur >= 0) for (let k = Math.abs(dy) > 1 ? page : Math.abs(dy); k > 0; k--) n = this.below(n, Math.sign(dy));
    if (e.ctrlKey && !e.shiftKey) return this.pass(n);
    this.pick(Math.max(0, Math.min(this.view.length - 1, n)), { shiftKey: e.shiftKey, ctrlKey: e.ctrlKey });
  }
  /** The item one row up or down, also across groups. */
  private below(i: number, way: number) {
    const k = this.groupAt(i);
    const g = this.groups[k];
    if (!g) return i;
    const t = i + way * this.cols;
    if (t >= g.from && t < g.from + g.count) return t;
    const col = (i - g.from) % this.cols;
    const last = g.from + g.count - 1;
    if (way > 0 && Math.floor((last - g.from) / this.cols) > Math.floor((i - g.from) / this.cols)) return last;
    const o = this.groups[k + way];
    if (!o) return i;
    return way > 0 ? o.from + Math.min(col, o.count - 1) : o.from + Math.min(Math.floor((o.count - 1) / this.cols) * this.cols + col, o.count - 1);
  }
  private typed = "";
  private typedAt = 0;
  type(c: string) {
    const now = performance.now();
    this.typed = now - this.typedAt > 900 ? c : this.typed + c;
    this.typedAt = now;
    const same = [...this.typed].every((x) => x === this.typed[0]);
    const t = (same ? this.typed[0] : this.typed).toLowerCase();
    const n = this.view.length;
    const from = same ? this.cur + 1 : Math.max(0, this.cur);
    for (let k = 0; k < n; k++) {
      const i = (from + k) % n;
      if (this.view[i].name.toLowerCase().startsWith(t)) return this.pick(i);
    }
  }

  private press(e: PointerEvent) {
    if (e.button !== 0 || (e.target as HTMLElement).closest("input, button")) return;
    const i = this.at(e.target);
    const it = this.view[i];
    const was = it && this.sel.has(it.path);
    if (it && (e.target as HTMLElement).closest(".check")) return this.pick(i, { ctrlKey: true, shiftKey: e.shiftKey });
    if (it && e.altKey) return this.lasso(i, e);
    if (it && (!was || e.ctrlKey || e.shiftKey)) this.pick(i, e);
    const box = this.space.getBoundingClientRect();
    const [x0, y0] = [e.clientX, e.clientY - box.top];
    const keep = e.ctrlKey ? new Set(this.sel) : new Set<string>();
    let band: HTMLElement | null = null;
    if (!it && !e.ctrlKey) this.choose([]);
    const move = (m: PointerEvent) => {
      const b = this.space.getBoundingClientRect();
      const y = m.clientY - b.top;
      if (!band && Math.hypot(m.clientX - x0, y - y0) < 6) return;
      if (it) {
        stop();
        if (far(this.path)) {
          // Unpacked first. If the button was let go meanwhile there is nothing to drag.
          let down = true;
          addEventListener("pointerup", () => (down = false), { once: true });
          (isSsh(this.path) ? ssh.bring : isDev(this.path) ? device.bring : take)(this.selected).then((paths) => (down ? call("drag_out", { paths }) : toast("That took a moment. Drag them again, or copy and paste")), () => {});
        } else if (this.path !== BIN && this.path !== NET) call("drag_out", { paths: this.selected.map((s) => s.path) });
        return;
      }
      if (!band) this.space.append((band = el("div", "band")));
      const [l, r, t, u] = [Math.min(x0, m.clientX) - b.left, Math.max(x0, m.clientX) - b.left, Math.min(y0, y), Math.max(y0, y)];
      Object.assign(band.style, { left: `${l}px`, top: `${t}px`, width: `${r - l}px`, height: `${u - t}px` });
      const cw = (this.scroll.clientWidth - 24) / this.cols;
      const hit = new Set(keep);
      for (const i of this.between(t, u)) {
        const c = this.place(i).col;
        if (!this.grid || (r > 12 + c * cw && l < 6 + (c + 1) * cw)) hit.add(this.view[i].path);
      }
      this.sel = hit;
      this.draw();
      const s = this.scroll.getBoundingClientRect();
      if (m.clientY > s.bottom - 20) this.scroll.scrollTop += 14;
      if (m.clientY < s.top + 20) this.scroll.scrollTop -= 14;
    };
    const stop = () => {
      removeEventListener("pointermove", move);
      removeEventListener("pointerup", up);
      band?.remove();
    };
    const up = () => {
      stop();
      if (band) chrome();
      // A plain click inside a selection narrows it only on release, so it can be dragged.
      else if (was && !e.ctrlKey && !e.shiftKey) this.pick(i);
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
  }

  /** Alt and the mouse: a click takes the whole column, dragging a block. */
  private lasso(i: number, e: PointerEvent) {
    const start = e.shiftKey && this.anchor >= 0 ? this.anchor : i;
    const keep = e.ctrlKey ? new Set(this.sel) : new Set<string>();
    let to = -1;
    const draw = (n: number) => {
      to = n;
      this.cur = n;
      this.anchor = start;
      this.sel = new Set([...keep, ...this.block(start, n)]);
      this.draw();
    };
    if (e.shiftKey) draw(i);
    const move = (m: PointerEvent) => {
      const s = this.scroll.getBoundingClientRect();
      if (m.clientY > s.bottom - 20) this.scroll.scrollTop += 14;
      if (m.clientY < s.top + 20) this.scroll.scrollTop -= 14;
      const under = document.elementFromPoint(m.clientX, m.clientY);
      const n = under && this.scroll.contains(under) ? this.at(under) : -1;
      if (n >= 0 && n !== to && (to >= 0 || n !== i)) draw(n);
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", () => {
      removeEventListener("pointermove", move);
      if (to < 0 && this.grid) {
        const c = this.place(i).col;
        this.cur = this.anchor = i;
        this.sel = new Set([...keep, ...this.view.filter((_, k) => this.place(k).col === c).map((x) => x.path)]);
        this.draw();
      } else if (to < 0) this.pick(i, e);
      chrome();
    }, { once: true });
  }

  /* Renaming in place */

  rename(i = this.cur) {
    const it = this.view[i];
    if (isDev(this.path)) return toast("Names on this device can't be changed from here");
    if (!it || (!real(this.path) && !this.loose && !isSsh(this.path) && !this.path.startsWith(LIB))) return;
    this.show(i);
    this.draw();
    const text = this.live.get(it.path)?.querySelector<HTMLElement>(".text");
    if (!text) return;
    // In tiles the name wraps and the box grows downwards, over what is below, as in Explorer.
    const tile = text.closest<HTMLElement>(".tile:not(.flat)");
    const input = (tile ? el("textarea", "rename wrap") : el("input", "rename")) as HTMLInputElement;
    input.value = it.name;
    input.spellcheck = false;
    if (tile) {
      Object.assign(input.style, { top: `${text.offsetTop - 2}px` });
      (input as unknown as HTMLTextAreaElement).rows = 1;
      text.style.visibility = "hidden";
      tile.classList.add("renaming");
      tile.append(input);
      const fit = () => ((input.style.height = "0"), (input.style.height = `${input.scrollHeight + 2}px`));
      input.addEventListener("input", () => {
        // A name has no line breaks, also when one is pasted.
        if (/[\r\n]/.test(input.value)) {
          const at = input.selectionStart ?? 0;
          input.value = input.value.replace(/[\r\n]+/g, " ");
          input.setSelectionRange(at, at);
        }
        fit();
      });
      requestAnimationFrame(fit);
    } else text.replaceWith(input);
    renaming = { pane: this };
    input.focus();
    input.setSelectionRange(0, it.dir || !ext(it.name) ? it.name.length : it.name.length - ext(it.name).length - 1);
    let over = false;
    const finish = async (ok: boolean) => {
      if (over) return;
      over = true;
      renaming = null;
      const name = input.value.trim().replace(/[. ]+$/, "");
      if (tile) input.remove(), (text.style.visibility = ""), tile.classList.remove("renaming");
      else input.replaceWith(text);
      this.scroll.focus();
      if (!ok || !name || name === it.name) return;
      if (!it.dir && ext(it.name) && ext(it.name) !== ext(name) && !(await confirm(`Change the type from .${ext(it.name)} to ${ext(name) ? `.${ext(name)}` : "none"}?`, "The file may no longer open in its program.", "Change"))) return;
      if (isSsh(it.path)) {
        const e = await ssh.rename(it, name).then(() => null, String);
        if (e) return toast(e);
        this.reveal = name;
        return this.refresh();
      }
      let step = 0;
      try {
        step = await invoke<number>("rename", { pairs: [[it.path, name]] });
      } catch (e) {
        if (e !== "Access denied") return toast(String(e));
        if (!(await confirm("Administrator rights needed", `Renaming ${it.name} needs Windows' permission.`, "Continue"))) return;
        await call("elevated", { kind: "rename", paths: [it.path], dest: "", name });
      }
      if (this.loose && !this.finding) return void ((it.path = join(parent(it.path), name)), (it.name = name), this.layout(true));
      toast(`Renamed to ${name}`, step ? ["Undo", () => undo(step)] : undefined);
      if (!this.finding) this.reveal = name;
      await this.refresh();
    };
    input.onblur = () => finish(true);
    input.onkeydown = (e) => {
      e.stopPropagation();
      if (e.key === "Enter") finish(true);
      if (e.key === "Escape") finish(false);
      if (e.key === "Tab") {
        e.preventDefault();
        const next = this.view[this.view.indexOf(it) + (e.shiftKey ? -1 : 1)]?.path;
        finish(true).then(() => {
          const k = this.view.findIndex((x) => x.path === next);
          if (k >= 0) this.pick(k), this.rename(k);
        });
      }
    };
  }
}
interface Dug { id: number; rows: { path: string; size: number; time: number; snip: [string, string, string]; line: number }[]; searched: number; total: number; done: boolean; ms: number; full: boolean }
let digs = 0;
function snippet(i: Item) {
  const s = el("span", "dim cut c2", i.snip![0]);
  s.append(el("mark", "", i.snip![1]), i.snip![2]);
  s.title = i.line ? `Line ${num.format(i.line)}` : "";
  return s;
}
type Listed = Pick<Found, "paths" | "sizes" | "times" | "flags">;
const itemsOf = (l: Listing, set?: string): Item[] =>
  l.names.map((name, i) => ({ name, path: join(l.path, name), size: l.sizes[i], time: l.times[i], made: l.created[i], flags: l.flags[i], dir: !!(l.flags[i] & DIR), film: !!(l.flags[i] & FILM), ...(set ? { set } : {}) }));
export const found = (f: Listed): Item[] => f.paths.map((path, i) => ({ name: base(path), path, size: f.sizes[i], time: f.times[i], flags: f.flags[i], dir: !!(f.flags[i] & DIR) }));
/** Windows can take half a minute to find other computers, so this runs on the side. */
let computers: [string, string][] | null = null;
let searching = false;
async function lookAround() {
  if (computers || searching) return;
  searching = true;
  computers = await invoke<[string, string][]>("network", { path: null }).catch(() => []);
  searching = false;
  tabs.forEach((t) => t.panes.forEach((p) => p.path === NET && p.go(NET, "stay")));
}
/** Deleted lately; a duplicates report drops them without comparing again. */
export const gone = new Set<string>();
let renaming: { pane: Pane } | null = null;

/* Tabs */

interface Tab { panes: Pane[]; active: number; pinned?: boolean }
export let tabs: Tab[] = [];
let tab: Tab = { panes: [new Pane()], active: 0 };
const closed: string[][] = [];
export const pane = () => tab.panes[tab.active];

function activate(p: Pane) {
  const i = tab.panes.indexOf(p);
  if (i < 0 || i === tab.active) return;
  tab.active = i;
  chrome();
}
function showTab(t: Tab) {
  tab = t;
  $("panes").replaceChildren(...t.panes.map((p) => p.root));
  t.panes.forEach((p) => p.layout());
  chrome();
  watchAll();
  save();
  pane().scroll.focus();
}
/** What is open now, in the form in which it is kept. */
export const openTabs = () => ({ tabs: tabs.map((t) => t.panes.map((p) => p.path)), at: Math.max(0, tabs.indexOf(tab)), held: tabs.filter((t) => t.pinned).length });
/** Puts other tabs in the place of all that are open. */
export async function setTabs(s: { tabs: string[][]; at: number; held: number }) {
  tabs = s.tabs.map((l, k) => ({ active: 0, pinned: k < s.held, panes: l.map((path) => Object.assign(new Pane(), { path })) }));
  showTab(tabs[Math.min(s.at, tabs.length - 1)]);
  // The one in view first.
  await Promise.all(tab.panes.map((p) => p.go(p.path, "stay")));
  chrome();
  save();
  await Promise.all(tabs.filter((t) => t !== tab).flatMap((t) => t.panes.map((p) => p.go(p.path, "stay"))));
  chrome();
}
export async function newTab(path: string | string[] = HOME, show = true) {
  const t: Tab = { panes: [], active: 0 };
  for (const p of [path].flat()) {
    const n = new Pane();
    n.path = p;
    t.panes.push(n);
  }
  // Pinned tabs stay together at the front.
  tabs.splice(Math.max(tabs.indexOf(tab) + 1 || tabs.length, tabs.filter((x) => x.pinned).length), 0, t);
  if (show) showTab(t);
  await Promise.all(t.panes.map((p) => p.go(p.path, "stay")));
  chrome();
  save();
}
function closeTab(t: Tab) {
  if (t.pinned) return toast("This tab is pinned. Right-click it to unpin");
  closed.push(t.panes.map((p) => p.path));
  const i = tabs.indexOf(t);
  tabs.splice(i, 1);
  if (!tabs.length) {
    newTab(HOME);
    return win.close();
  }
  if (t === tab) showTab(tabs[Math.min(i, tabs.length - 1)]);
  else chrome();
  save();
}
function hold(t: Tab) {
  t.pinned = !t.pinned;
  tabs.splice(tabs.indexOf(t), 1);
  tabs.splice(tabs.filter((x) => x.pinned).length, 0, t);
  chrome();
  save();
}
/** Moves a tab along the row while it is held. Pinned ones stay in front. */
function dragTab(t: Tab, d: PointerEvent) {
  let on = false;
  const move = (m: PointerEvent) => {
    if (!on && Math.abs(m.clientX - d.clientX) < 8) return;
    on = true;
    const spots = [...$("tabs").children].map((c) => c.getBoundingClientRect());
    const from = tabs.indexOf(t);
    const held = tabs.filter((x) => x.pinned).length;
    let to = spots.findIndex((r) => m.clientX < r.right);
    if (to < 0) to = tabs.length - 1;
    to = t.pinned ? Math.min(to, held - 1) : Math.max(to, held);
    // Past the middle of the neighbour, or tabs of different widths would flicker.
    if (to === from || (to > from ? m.clientX < spots[to].left + spots[to].width / 2 : m.clientX > spots[to].left + spots[to].width / 2)) return;
    tabs.splice(from, 1);
    tabs.splice(to, 0, t);
    chrome();
    $("tabs").children[to]?.classList.add("lifted");
  };
  addEventListener("pointermove", move);
  addEventListener("pointerup", () => (removeEventListener("pointermove", move), on && (chrome(), save())), { once: true });
}
function cycle(d: number) {
  showTab(tabs[(tabs.indexOf(tab) + d + tabs.length) % tabs.length]);
}
function split() {
  if (tab.panes.length > 1) {
    tab.panes = [pane()];
    tab.active = 0;
    return showTab(tab);
  }
  const p = new Pane();
  p.path = pane().path;
  tab.panes.push(p);
  tab.active = 1;
  showTab(tab);
  p.go(p.path, "stay");
}
const watchAll = () => invoke("watch", { paths: [...new Set([...tabs.flatMap((t) => t.panes.flatMap((p) => (p.path.startsWith(LIB) ? libFolders(p.path) : [p.path]))).filter(real), ...prefs.open.filter((p) => kids.has(p.toLowerCase()))])] });

/* Where one has been */

function visited(p: string) {
  if (!real(p) && !isSsh(p)) return;
  prefs.trail = [p, ...prefs.trail.filter((x) => x.toLowerCase() !== p.toLowerCase())].slice(0, 40);
  if (!real(p)) return;
  // What was used long ago slowly counts for less.
  const v: Record<string, number> = {};
  for (const [k, n] of Object.entries(prefs.visits)) if (n * 0.985 > 0.2) v[k] = Math.round(n * 985) / 1000;
  v[p] = (v[p] ?? 0) + 1;
  prefs.visits = Object.fromEntries(Object.entries(v).sort((a, b) => b[1] - a[1]).slice(0, 120));
  save();
}
const often = () => {
  const had = new Set([...places.map((p) => p.path), ...drives.map((d) => d.path)].map((p) => p.toLowerCase()));
  return Object.entries(prefs.visits).filter(([p, n]) => n >= 2.5 && !had.has(p.toLowerCase())).slice(0, 8).map((x) => x[0]);
};
const trailMenu = (x: number, y: number) =>
  menu(x, y, [
    ...prefs.trail.slice(0, 25).map((p): Entry => [title(p), real(p) ? parent(p).replace(HOME, "") : "", () => pane().go(p), false, { on: p === pane().path }]),
    null,
    ["Forget these", "", () => ((prefs.trail = []), (prefs.visits = {}), save()), !prefs.trail.length],
  ]);
/** Several steps back or forward at once. */
async function jump(p: Pane, back: boolean, n: number) {
  const [from, to] = back ? [p.back, p.fwd] : [p.fwd, p.back];
  const over = from.splice(from.length - n + 1, n - 1);
  await p.go(from.at(-1)!, back ? "back" : "fwd");
  to.push(...over.reverse());
  chrome();
}
const steps = (back: boolean) => (e: MouseEvent) => {
  e.preventDefault();
  const p = pane();
  const l = [...(back ? p.back : p.fwd)].reverse().slice(0, 20);
  const r = $(back ? "back" : "fwd").getBoundingClientRect();
  if (l.length) menu(r.left, r.bottom + 4, l.map((x, k): Entry => [title(x), "", () => jump(p, back, k + 1)]));
};

/* Folders unfolded in the sidebar */

/** By folder: the names of those inside, and which are hidden. */
const kids = new Map<string, [string, boolean][]>();
async function readKids(p: string) {
  const l = await invoke<Listing>("list", { path: p }).catch(() => null);
  const hide = HIDDEN | SYSTEM;
  const now = l ? l.names.flatMap((n, i): [string, boolean][] => (l.flags[i] & DIR ? [[n, !!(l.flags[i] & hide)]] : [])).sort((a, b) => collator.compare(a[0], b[0])) : [];
  const was = kids.get(p.toLowerCase());
  kids.set(p.toLowerCase(), now);
  if (was?.join("|") === now.join("|")) return;
  drawSide(true);
  if (!was) watchAll();
}
/** Where the tree begins. The home folder is not in the sidebar. */
const roots = () => [...places.filter((p) => p.icon !== "home").map((p) => p.path), ...prefs.pins, ...drives.map((d) => d.path)];
const isOpen = (p: string) => prefs.open.some((x) => x.toLowerCase() === p.toLowerCase());
function unfold(p: string, on = !isOpen(p)) {
  if (on === isOpen(p)) return;
  prefs.open = on ? [...prefs.open, p] : prefs.open.filter((x) => x.toLowerCase() !== p.toLowerCase());
  if (!on) kids.delete(p.toLowerCase());
  save();
  drawSide(true);
}
let followed = "";
/** Unfolds the way to the folder shown. */
function unfoldTo(root: string, to: string) {
  const top = root.replace(/\\*$/, "\\");
  if (!to.toLowerCase().startsWith(top.toLowerCase())) return;
  const way = [root];
  let at = top.slice(0, -1);
  for (const n of to.slice(top.length).split("\\").slice(0, -1)) way.push((at = `${at}\\${n}`));
  const add = way.filter((p) => !isOpen(p));
  if (add.length) (prefs.open = [...prefs.open, ...add]), save();
}

/* Everything around the panes */

/** What the tabs and the address bar were last drawn for. Selecting changes neither. */
let [tabsKey, crumbsKey, titled] = ["", "", ""];
const tabIds = new WeakMap<Tab, number>();
let nextTab = 0;
const tabId = (t: Tab) => tabIds.get(t) ?? (tabIds.set(t, ++nextTab), nextTab);
function chrome() {
  const p = pane();
  $("panes").classList.toggle("split", tab.panes.length > 1);
  tab.panes.forEach((x) => x.root.classList.toggle("active", x === p));
  const names = drives.map((d) => d.name).join();
  const key = JSON.stringify([tabId(tab), names, tabs.map((t) => [tabId(t), !!t.pinned, t.active, t.panes.map((x) => x.path)])]);
  if (key !== tabsKey) (tabsKey = key), drawTabs();
  $<HTMLButtonElement>("back").disabled = !p.back.length;
  $<HTMLButtonElement>("fwd").disabled = !p.fwd.length;
  $<HTMLButtonElement>("up").disabled = !real(p.path) && !above(p.path);
  const now = title(p.path);
  if (now !== titled) win.setTitle((titled = now));
  const where_ = `${p.path}|${$("address").clientWidth}|${names}|${prefs.hidden}`;
  if (where_ !== crumbsKey) (crumbsKey = where_), drawCrumbs(p);
  drawRest(p);
}
function drawTabs() {
  $("tabs").replaceChildren(
    ...tabs.map((t) => {
      const e = el("div", t.pinned ? "tab held" : "tab");
      e.setAttribute("role", "tab");
      e.setAttribute("aria-selected", String(t === tab));
      const at = t.panes[t.active].path;
      if (real(at)) e.dataset.drop = at;
      e.append(el("span", "cut", t.panes.map((x) => title(x.path)).join(" | ")));
      const x = button("", "icon", () => closeTab(t));
      x.innerHTML = '<svg viewBox="0 0 16 16"><path d="m4 4 8 8M12 4l-8 8"/></svg>';
      x.setAttribute("aria-label", "Close tab");
      if (!t.pinned) e.append(x);
      e.title = `${t.panes.map((x) => (real(x.path) ? x.path : title(x.path))).join(" | ")}${t.pinned ? " (pinned)" : ""}`;
      e.onpointerdown = (ev) => {
        if (ev.button !== 0 || (ev.target as HTMLElement).closest("button")) return;
        if (t !== tab) showTab(t);
        dragTab(t, ev);
      };
      e.onauxclick = (ev) => ev.button === 1 && closeTab(t);
      e.oncontextmenu = (ev) => {
        ev.preventDefault();
        menu(ev.clientX, ev.clientY, [
          [t.pinned ? "Unpin" : "Pin", "", () => hold(t)],
          ["Duplicate", "", () => newTab(t.panes.map((x) => x.path))],
          ["Save all tabs as a workspace", "", saveSpace],
          ["Move to new window", "", () => call("window_new", { path: at }).then(() => closeTab(t)), !real(at)],
          null,
          ["Close", "Ctrl+W", () => closeTab(t), t.pinned],
          ["Close others", "", () => tabs.filter((x) => x !== t && !x.pinned).forEach(closeTab), !tabs.some((x) => x !== t && !x.pinned)],
          ["Reopen closed tab", "Ctrl+Shift+T", () => newTab(closed.pop()!), !closed.length],
        ]);
      };
      return e;
    }),
  );
}
function drawCrumbs(p: Pane) {
  // The arrow between two folders lists their neighbours.
  const sep = (dir: string | null, here: string | null) => {
    const b = button("", "crumb-sep", async () => {
      if (dir === null) return;
      const r = b.getBoundingClientRect();
      const l = dir === HOME ? drives.map((d) => [d.name, d.path]) : await call<Listing>("list", { path: dir }).then((l) => l.names.flatMap((n, i) => (l.flags[i] & DIR && (prefs.hidden || !(l.flags[i] & (HIDDEN | SYSTEM))) ? [[n, join(l.path, n)]] : [])));
      menu(r.left - 10, r.bottom + 12, l.slice(0, 500).sort((a, b) => collator.compare(a[0], b[0])).map(([n, p]) => [n, "", () => pane().go(p), false, { on: p === here }]));
    });
    b.tabIndex = -1;
    b.setAttribute("aria-label", "Folders here");
    return b;
  };
  const crumbs: HTMLElement[] = [];
  let at = p.path;
  while (real(at) || far(at)) {
    const to = at;
    const c = button(title(at), "crumb cut", () => pane().go(to));
    if (real(to)) c.dataset.drop = to;
    c.dataset.to = to;
    crumbs.unshift(far(to) ? sep(null, null) : sep(parent(to), to), c);
    at = parent(at);
  }
  // Long paths keep the drive and the last few folders; the rest go in a menu.
  const room = Math.max(2, Math.floor(($("address").clientWidth - 160) / 130));
  if (crumbs.length / 2 > room + 1) {
    const gone = crumbs.splice(2, crumbs.length - 2 - room * 2).filter((c) => c.dataset.to);
    const more = button("…", "crumb", () => {
      const b = more.getBoundingClientRect();
      menu(b.left, b.bottom + 6, gone.map((c) => [c.textContent!, "", () => pane().go(c.dataset.to!)]));
    });
    more.setAttribute("aria-label", "More folders");
    crumbs.splice(2, 0, sep(null, null), more);
  }
  const inPc = real(p.path) || far(p.path);
  crumbs.unshift(button(title(inPc ? HOME : p.path), "crumb", () => pane().go(inPc ? HOME : p.path)));
  $("crumbs").replaceChildren(...crumbs);
  // Where there is little room, the end of the path matters most.
  $("crumbs").scrollLeft = 1e5;
}
function drawRest(p: Pane) {
  const q = $<HTMLInputElement>("query");
  if (document.activeElement !== q) q.value = p.query;
  const where = real(p.path) && !p.everywhere ? title(p.path) : "the whole PC";
  q.placeholder = p.inside ? `Text in files in ${where}` : `Search ${where}`;
  $("inside").textContent = p.inside ? "Contents" : "Names";
  $("inside").classList.toggle("on", p.inside || !!p.query);
  $("scope").hidden = !p.query || !real(p.path);
  $("keep-search").hidden = !p.query.trim();
  $("scope").textContent = p.everywhere ? "Whole PC" : "This folder";

  const s = p.selected;
  const can = real(takes(p.path)) || p.loose;
  for (const [id, on] of [["b-cut", can && s.length], ["b-copy", (can || far(p.path)) && s.length], ["b-rename", (can || (isSsh(p.path) && s.length === 1)) && s.length], ["b-delete", s.length && !isZip(p.path)], ["b-paste", real(takes(p.path)) || isSsh(p.path) || isDev(p.path)], ["b-new", real(takes(p.path)) || isSsh(p.path)]] as const)
    $<HTMLButtonElement>(id).disabled = !on;
  dispatchEvent(new Event("glide:place"));
  $("b-split").classList.toggle("on", tab.panes.length > 1);
  $("b-preview").classList.toggle("on", prefs.preview);

  p.root.querySelector(".heads .check")?.classList.toggle("on", !!s.length && s.length === p.view.length);
  const restore = p.path === BIN ? p.root.querySelector<HTMLButtonElement>(".banner .row .btn") : null;
  if (restore) restore.disabled = !s.length;
  const total = s.reduce((n, i) => n + (p.bytes(i) ?? 0), 0);
  $("status").textContent = p.dug ? digStatus(p.dug)[0] : p.finding
    ? p.found ? `${num.format(p.found.total)} found${p.all.length < p.found.total && !p.found.indexing ? `, the first ${num.format(p.all.length)} are listed` : ""}, in ${p.found.micros < 1000 ? "under 1" : Math.round(p.found.micros / 1000)} ms` : ""
    : p.path === HOME || p.path.startsWith(MAP) ? "" : s.length ? `${num.format(s.length)} of ${nItems(p.view.length)} selected${total ? `, ${size(total)}` : ""}` : nItems(p.view.length);
  const d = drives.find((x) => x.path[0] === p.path[0]?.toUpperCase() && real(p.path));
  $("status2").textContent = p.dug ? digStatus(p.dug)[1] : p.found?.live ? (p.found.indexing ? "Reading folders" : "") : p.found?.indexing ? `Reading your drives, ${num.format(p.found.indexed)} items so far` : d ? `${size(d.free)} free` : "";
  gitBar();
  drawSide();
  look();
}

let places: Place[] = [];
let drives: Drive[] = [];
/** Phones take a moment to answer, so nothing waits for them. */
async function loadDevices() {
  if (!(await device.look())) return;
  drawSide(true);
  const there = new Set(device.devices.map((d) => d.path));
  every((p) => isDev(p.path) && ![...there].some((d) => p.path.startsWith(d)) && p.go(HOME));
}
async function loadLibraries() {
  libraries = prefs.libs ? await invoke<typeof libraries>("libraries") : [];
  drawSide(true);
}
async function loadPlaces() {
  const was = drives;
  [places, drives] = await invoke<[Place[], Drive[]]>("places");
  if (JSON.stringify(was) === JSON.stringify(drives)) return;
  drawSide(true);
  tab.panes.forEach((p) => p.path === HOME && p.layout());
  chrome();
  if (!ready) return;
  // Folders on a drive that left say so, and are read again when it is back.
  const ok = (l: Drive[]) => new Set(l.filter((d) => !d.state).map((d) => d.path[0]));
  const [a, b] = [ok(was), ok(drives)];
  const turned = [...new Set([...a, ...b])].filter((c) => a.has(c) !== b.has(c));
  if (turned.length) every((p) => turned.includes(p.path[0]?.toUpperCase()) && real(p.path) && p.path[1] === ":" && renaming?.pane !== p && p.refresh());
  const came = drives.find((d) => d.removable && !d.state && !was.some((w) => w.path === d.path));
  if (came && was.length && document.hasFocus()) toast(`${came.name} is connected`, ["Open", () => newTab(came.path)]);
}
listen("drives", async () => {
  loadDevices();
  await loadPlaces();
  if (ready) watchAll();
});
let sideKey = "";
function drawSide(force = false) {
  const here = pane().path;
  const key = here + JSON.stringify([prefs.spaces.map((s: Space) => s.name), prefs.searches]) + pane().query + prefs.pins.join() + prefs.servers.join() + places.length + usedTags().join();
  if (!force && key === sideKey) return;
  sideKey = key;
  // Deeper inside, the closest place on the way stays marked.
  const low = here.toLowerCase();
  const inside = (p: string) => low !== p.toLowerCase() && low.startsWith(p.toLowerCase().replace(/\\*$/, "\\"));
  let near = real(here) ? roots().filter(inside).sort((a, b) => b.length - a.length)[0] : "";
  if (prefs.follow && here !== followed && near) unfoldTo(near, here);
  followed = here;
  // The way down may be unfolded, and then the folder itself is there to be marked.
  const tops = roots();
  const all = real(here) ? prefs.open.flatMap((p) => (kids.get(p.toLowerCase()) ?? []).map((n) => join(p, n[0]))).filter((p) => tops.some((r) => p.toLowerCase().startsWith(r.toLowerCase()))) : [];
  near = [near, ...all.filter(inside)].sort((a, b) => (b?.length ?? 0) - (a?.length ?? 0))[0];
  const add = (name: string, path: string, glyph: string, extra?: HTMLElement, go: () => unknown = () => pane().go(path)) => {
    const b = button("", `place${path === here || (isSsh(path) && here.startsWith(path)) ? " here" : path === near ? " near" : ""}`, go);
    if (real(path) || path === BIN) b.dataset.drop = path;
    b.innerHTML = GLYPH[glyph];
    const t = el("span");
    t.append(el("div", "cut", name));
    if (extra) t.append(extra);
    b.append(t);
    b.onauxclick = (e) => e.button === 1 && newTab(path, false);
    b.oncontextmenu = (e) => (e.preventDefault(), placeMenu(e, path));
    if (path === here) b.setAttribute("aria-current", "true");
    return b;
  };
  /** A folder with those inside it, when it is unfolded. */
  const branch = (b: HTMLElement, path: string, depth = 0): HTMLElement[] => {
    if (!real(path)) return [b];
    const on = isOpen(path);
    const has = kids.get(path.toLowerCase());
    if (on && !has) readKids(path);
    const t = el("i", `twist${on ? " on" : ""}`);
    t.innerHTML = '<svg viewBox="0 0 10 10"><path d="m3.500 2 3 3-3 3"/></svg>';
    t.title = on ? "Fold" : "Show the folders inside";
    t.onclick = (e) => (e.stopPropagation(), unfold(path));
    b.prepend(t);
    b.setAttribute("aria-expanded", String(on));
    b.dataset.at = path;
    if (depth) b.style.paddingLeft = `${10 + depth * 13}px`;
    if (!on || depth > 24) return [b];
    // Hidden folders show when one is on the way to the folder open.
    const wanted = (n: string) => isOpen(join(path, n)) || `${low}\\`.startsWith(`${join(path, n).toLowerCase()}\\`);
    let room = 500;
    const shown = (has ?? []).filter(([n, hid]) => wanted(n) || ((!hid || prefs.hidden) && room-- > 0));
    return [b, ...shown.flatMap(([n]) => { const p = join(path, n); const k = add(n, p, "pin"); k.classList.add("kid"); k.title = n; return branch(k, p, depth + 1); })];
  };
  /** An entry that is not a place to go to. */
  const other = (name: string, glyph: string, run: () => unknown, entries: () => Entry[], on = false) => {
    const b = button("", `place${on ? " here" : ""}`, run);
    b.innerHTML = GLYPH[glyph];
    b.append(el("span", "", name));
    b.oncontextmenu = (e) => (e.preventDefault(), menu(e.clientX, e.clientY, entries()));
    return b;
  };
  const pins = el("div", "label", "Pinned");
  pins.dataset.drop = PINS;
  pins.title = "Drop a folder here to pin it";
  const [scrolled, focus] = [$("side").scrollTop, (document.activeElement as HTMLElement | null)?.closest<HTMLElement>("#side [data-at]")?.dataset.at];
  $("side").style.width = `${prefs.sideWidth}px`;
  $("side").replaceChildren(
    add("Home", HOME, "home"),
    ...places.filter((p) => p.icon !== "home").flatMap((p) => branch(add(p.name, p.path, p.icon), p.path)),
    ...(prefs.pins.length ? [pins, ...prefs.pins.flatMap((p: string) => {
      const b = add(title(p), p, "pin");
      b.dataset.pin = p;
      b.onpointerdown = (d) => dragPin(p, b, d);
      return branch(b, p);
    })] : []),
    ...(libraries.length ? [el("div", "label", "Libraries"), ...libraries.map((l) => add(l.name, LIB + l.name, ({ Documents: "documents", Music: "music", Pictures: "pictures", Videos: "videos" } as Record<string, string>)[l.name] ?? "space"))] : []),
    ...(usedTags().length ? [el("div", "label", "Tags"), ...usedTags().map(([c, name]) => {
      const b = add(name, TAG + c, "pin");
      b.firstElementChild!.replaceWith(dot(c));
      return b;
    })] : []),
    ...(prefs.spaces.length ? [el("div", "label", "Workspaces"), ...prefs.spaces.map((s: Space) => other(s.name, "space", () => openSpace(s), () => spaceMenu(s)))] : []),
    ...(prefs.searches.length ? [el("div", "label", "Searches"), ...prefs.searches.map((s: Search) => other(s.name, "find", () => runSearch(s), () => searchMenu(s), pane().query === s.query && pane().inside === s.inside))] : []),
    el("div", "label", "Drives"),
    ...drives.flatMap((d) => {
      const u = d.state ? el("div", "dim cut", STATE[d.state]) : el("div", `use${d.free / d.total < 0.08 ? " full" : ""}`);
      if (!d.state) {
        const i = el("i");
        i.style.width = `${d.total ? (1 - d.free / d.total) * 100 : 0}%`;
        u.append(i);
      }
      const b = add(d.name, d.path, d.kind === "net" ? "net" : d.removable ? "usb" : "drive", u, () => openDrive(d));
      if (d.removable) {
        const out = el("i", "eject");
        out.innerHTML = '<svg viewBox="0 0 16 16"><path d="M8 3 3.500 9h9zM3.500 12.500h9"/></svg>';
        out.title = `Eject ${d.name}`;
        out.onclick = (e) => (e.stopPropagation(), eject(d.path));
        b.append(out);
      }
      return d.state ? [b] : branch(b, d.path);
    }),
    ...(device.devices.length ? [el("div", "label", "Phones and cameras"), ...device.devices.map((d) => add(d.name, d.path, "phone"))] : []),
    ...(prefs.servers.length ? [el("div", "label", "Servers"), ...prefs.servers.map((h: string) => add(h, `${SSH}${h}|`, "net"))] : []),
    el("div", "label", ""),
    add("Network", NET, "net"),
    add("Recycle Bin", BIN, "bin"),
  );
  $("side").scrollTop = scrolled;
  if (focus) [...$("side").querySelectorAll<HTMLElement>("[data-at]")].find((b) => b.dataset.at === focus)?.focus();
}
/** Pins change places when one is dragged. */
function dragPin(p: string, b: HTMLElement, d: PointerEvent) {
  if (d.button || (d.target as HTMLElement).closest(".twist")) return;
  let on = false;
  const all = () => [...$("side").querySelectorAll<HTMLElement>("[data-pin]")];
  const move = (m: PointerEvent) => {
    if (!on && Math.abs(m.clientY - d.clientY) < 7) return;
    on = true;
    b.classList.add("lifted");
    b.style.translate = `0 ${m.clientY - d.clientY}px`;
  };
  addEventListener("pointermove", move);
  addEventListener("pointerup", (m) => {
    removeEventListener("pointermove", move);
    if (!on) return;
    // The click that follows would open the folder.
    addEventListener("click", (e) => e.stopPropagation(), { capture: true, once: true });
    const rest = prefs.pins.filter((x) => x !== p);
    const next = all().filter((x) => x !== b).find((x) => { const r = x.getBoundingClientRect(); return m.clientY < r.top + r.height / 2; })?.dataset.pin;
    rest.splice(next ? rest.indexOf(next) : rest.length, 0, p);
    prefs.pins = rest;
    save();
    setTimeout(() => drawSide(true));
  }, { once: true });
}
$("side").addEventListener("contextmenu", (e) => {
  e.preventDefault();
  if (e.target !== $("side") && !(e.target as HTMLElement).classList.contains("label")) return;
  menu(e.clientX, e.clientY, [
    ["Follow the folder shown", "", () => ((prefs.follow = !prefs.follow), save(), (followed = ""), drawSide(true)), false, { on: prefs.follow }],
    ["Fold everything", "", () => ((prefs.open = []), kids.clear(), save(), drawSide(true)), !prefs.open.length],
    ["Libraries", "", () => ((prefs.libs = !prefs.libs), save(), loadLibraries()), false, { on: prefs.libs }],
  ]);
});
// Arrows walk through the sidebar, and Right and Left unfold and fold.
$("side").addEventListener("keydown", (e) => {
  if (!/^Arrow/.test(e.key) || e.ctrlKey || e.altKey) return;
  e.preventDefault();
  e.stopPropagation();
  const l = [...$("side").querySelectorAll<HTMLElement>("button.place")];
  const b = (e.target as HTMLElement).closest<HTMLElement>("button.place");
  const at = b?.dataset.at;
  if (e.key === "ArrowRight" && at && !isOpen(at)) return unfold(at, true);
  if (e.key === "ArrowLeft" && at) return isOpen(at) ? unfold(at, false) : [...l].reverse().find((x) => x.dataset.at === parent(at))?.focus();
  l[l.indexOf(b!) + (e.key === "ArrowUp" || e.key === "ArrowLeft" ? -1 : 1)]?.focus();
});
// Its right edge can be dragged.
$("side-grip").onpointerdown = (d) => {
  const g = $("side-grip");
  g.setPointerCapture(d.pointerId);
  const was = $("side").offsetWidth;
  g.onpointermove = (m) => ($("side").style.width = `${(prefs.sideWidth = Math.max(150, Math.min(innerWidth / 2, was + m.clientX - d.clientX)))}px`);
  g.onpointerup = () => ((g.onpointermove = null), save());
};
$("side-grip").ondblclick = () => (($("side").style.width = `${(prefs.sideWidth = 208)}px`), save());
/** The menu of a place in the sidebar, and of a drive or folder on the home page. */
function placeMenu(e: MouseEvent, path: string) {
  const pinned = prefs.pins.includes(path);
  const d = drives.find((d) => d.path === path);
  const extra = path === NET ? ([null, ["Map network drive", "", () => call("map_drive", { connect: true })], ["Disconnect network drive", "", () => call("map_drive", { connect: false })], ["Connect to a server (SSH)", "", ssh.connect]] as Entry[]) : isSsh(path) ? ssh.serverMenu(path) : path === BIN ? ([null, ["Empty Recycle Bin", "", emptyBin]] as Entry[]) : [];
  // A drive that does not answer would hold up its menu too.
  const win32 = real(path) && !(d?.state && d.kind === "net") ? windowsEntries([path], null).catch(() => []) : Promise.resolve([]);
  menu(e.clientX, e.clientY, [
    ["Open", "", () => (d ? openDrive(d) : pane().go(path))],
    ["Open in new tab", "", () => newTab(path)],
    ["Open in new window", "", () => call("window_new", { path }), isDev(path)],
    ...(real(path) && !d?.state ? ([null, [isOpen(path) ? "Fold" : "Show the folders inside", "", () => unfold(path)]] as Entry[]) : []),
    ...(real(path) && !pinned && !d && !places.some((p) => p.path === path) ? ([["Pin to sidebar", "", () => pin(path)]] as Entry[]) : []),
    ...(pinned ? ([null, ["Unpin", "", () => pin(path)]] as Entry[]) : []),
    ...extra,
    ...(d ? ([null, ...(d.removable ? ([["Eject", "", () => eject(path)]] as Entry[]) : []), ...(d.kind === "net" ? ([["Disconnect network drive", "", () => call("map_drive", { connect: false })]] as Entry[]) : [["Rename drive", "", () => renameDrive(d), !!d.state] as Entry]), ["What grew lately", "", () => newTab(GREW + path)]] as Entry[]) : []),
    ...(real(path) ? ([null, ["Largest files", "", () => newTab(BIG + path)], ["Find duplicates", "", () => newTab(DUP + path)], ...folderTools(path), ["Windows options", "", () => {}, false, { sub: () => win32 }], null, ["Properties", "", () => call("properties", { paths: [path] })]] as Entry[]) : []),
  ], closeWindows);
}
function openDrive(d: Drive) {
  if (d.state === "locked") return void call("drive_unlock", { path: d.path }).catch(() => {});
  return pane().go(d.path);
}
async function renameDrive(d: Drive) {
  const was = d.name.replace(/ \([A-Z]:\)$/, "");
  const name = await askText(`Rename ${d.name}`, "Name", was);
  if (name !== null && name !== was) call("drive_rename", { path: d.path, name }).catch(() => {});
}
/** Like `ask`, but the answer may be empty. */
const askText = (head: string, label: string, v: string) =>
  dialog<string>((box, done) => {
    const l = el("label", "", label);
    const i = el("input") as HTMLInputElement;
    i.value = v;
    i.spellcheck = false;
    i.onkeydown = (e) => void (e.key === "Enter" && done(i.value.trim()));
    l.append(i);
    const row = el("div", "row");
    row.append(button("Cancel", "btn", () => done(null)), button("Rename", "btn primary", () => done(i.value.trim())));
    box.append(el("h2", "", head), l, row);
    setTimeout(() => i.select());
    return i;
  });
function pin(p: string) {
  prefs.pins = prefs.pins.includes(p) ? prefs.pins.filter((x: string) => x !== p) : [...prefs.pins, p];
  save();
  drawSide(true);
}

function homeView() {
  const h = el("div", "home");
  h.tabIndex = -1;
  const list = el("div", "drives");
  for (const d of drives) {
    const b = button("", "drive", () => openDrive(d));
    b.dataset.drop = d.path;
    b.oncontextmenu = (e) => (e.preventDefault(), placeMenu(e, d.path));
    b.onauxclick = (e) => e.button === 1 && newTab(d.path, false);
    const cv = document.createElement("canvas");
    b.append(el("h2", "cut", d.name), cv, el("div", "dim", d.state ? STATE[d.state] : `${size(d.free)} free of ${size(d.total)}`));
    b.querySelector("h2")!.style.margin = "0";
    const f = new Field(cv);
    requestAnimationFrame(() => requestAnimationFrame(() => f.set(d.total ? 1 - d.free / d.total : 0, 0.75)));
    list.append(b);
  }
  const spots = el("div", "spots");
  for (const p of places.filter((p) => p.icon !== "home")) {
    const b = button("", "spot", () => pane().go(p.path));
    b.dataset.drop = p.path;
    b.oncontextmenu = (e) => (e.preventDefault(), placeMenu(e, p.path));
    b.onauxclick = (e) => e.button === 1 && newTab(p.path, false);
    b.innerHTML = GLYPH[p.icon];
    b.append(el("span", "cut", p.name));
    spots.append(b);
  }
  const tools = el("div", "spots");
  const system = drives[0]?.path;
  const offers: [string, string, () => unknown][] = [["Text in files", "documents", findInside], ...(system ? ([["Disk map", "drive", () => newTab(MAP + system)], ["What grew", "drive", () => newTab(GREW + system)]] as [string, string, () => unknown][]) : []), ["Compare folders", "net", () => compareWith()], ["Temporary files", "bin", () => newTab("glide:temp")]];
  for (const [t, g, run] of offers) {
    const b = button("", "spot", run);
    b.innerHTML = GLYPH[g];
    b.append(el("span", "cut", t));
    tools.append(b);
  }
  const used = el("div", "spots");
  for (const p of often()) {
    const b = button("", "spot", () => pane().go(p));
    b.dataset.drop = p;
    b.title = p;
    b.oncontextmenu = (e) => {
      e.preventDefault();
      menu(e.clientX, e.clientY, [["Open", "", () => pane().go(p)], ["Open in new tab", "", () => newTab(p)], [prefs.pins.includes(p) ? "Unpin from sidebar" : "Pin to sidebar", "", () => pin(p)], null, ["Remove from here", "", () => (delete prefs.visits[p], (prefs.visits = { ...prefs.visits }), save(), b.remove())]]);
    };
    b.onauxclick = (e) => e.button === 1 && newTab(p, false);
    b.innerHTML = GLYPH.pin;
    const t = el("span");
    t.append(el("div", "cut", title(p)), el("div", "dim cut", title(parent(p))));
    b.append(t);
    used.append(b);
  }
  h.append(el("h2", "", "Folders"), spots, ...(used.childElementCount ? [el("h2", "", "Used often"), used] : []), el("h2", "", "Drives"), list, el("h2", "", "Tools"), tools);
  invoke<Listed>("recent", { scopes: [...places.filter((p) => p.icon !== "home").map((p) => p.path), ...prefs.pins] }).then((f) => {
    if (!f.paths.length) return;
    const row = el("div", "recent");
    row.append(
      ...found(f).map((i) => {
        const b = button("", "fresh", () => open(i));
        const t = el("span");
        t.append(el("div", "cut", i.name), el("div", "dim cut", `${when(i.time)}, ${title(parent(i.path))}`));
        b.append(picture(i, 34), t);
        b.title = i.path;
        b.oncontextmenu = (e) => (e.preventDefault(), menu(e.clientX, e.clientY, [["Open", "", () => open(i)], ["Show in folder", "", () => showIn(pane(), i.path)]]));
        return b;
      }),
    );
    h.append(el("h2", "", "Recent files"), row);
  });
  return h;
}

/** Goes to the folder of an item and points it out. */
async function showIn(p: Pane, path: string) {
  await p.go(parent(path));
  await p.point(new Set([path.toLowerCase()]));
}

/* Menus and dialogs */

interface More { dot?: string; icon?: string | null; on?: boolean; sub?: () => Entry[] | Promise<Entry[]> }
export type Entry = [label: string, keys: string, run: () => unknown, off?: boolean, more?: More] | null;

let closeMenu = () => {};
/** `gone` runs when the menu closes without a choice. */
export function menu(x: number, y: number, entries: Entry[], gone?: () => void, quick?: HTMLElement[]) {
  closeMenu();
  const open: HTMLElement[] = [];
  let chosen = false;
  const close = () => {
    open.splice(0).forEach((m) => m.remove());
    removeEventListener("pointerdown", away, true);
    removeEventListener("blur", close);
    closeMenu = () => {};
    if (!chosen) gone?.();
  };
  const away = (e: Event) => !open.some((m) => m.contains(e.target as Node)) && close();
  const build = (list: Entry[], level: number) => {
    const m = el("div", "menu");
    m.setAttribute("role", "menu");
    m.tabIndex = -1;
    let timer = 0;
    for (const e of list) {
      if (!e) {
        if (m.lastElementChild && m.lastElementChild.tagName !== "HR") m.append(el("hr"));
        continue;
      }
      const [label, keys, run, off, more] = e;
      const b = button("", "", () => {
        if (more?.sub) return show(true);
        chosen = true;
        close();
        pane().scroll.focus();
        run();
      });
      const ic = el("span", more?.on && !more.dot ? "ic tick" : "ic");
      if (more?.dot) ic.append(dot(`${more.dot}${more.on ? " on" : ""}`));
      if (more?.icon) {
        const img = new Image();
        img.src = more.icon;
        ic.append(img);
      }
      b.append(ic, el("span", "cut", label), el("kbd", more?.sub ? "into" : "", keys));
      b.setAttribute("role", "menuitem");
      b.disabled = !!off;
      const show = async (focus = false) => {
        clearTimeout(timer);
        open.splice(level + 1).forEach((o) => o.remove());
        m.querySelectorAll(".open").forEach((o) => o.classList.remove("open"));
        if (!more?.sub) return;
        b.classList.add("open");
        const inner = await more.sub();
        if (!b.classList.contains("open") || !b.isConnected || open.length > level + 1) return;
        const s = build(inner.length ? inner : [["Nothing here", "", () => {}, true]], level + 1);
        const r = b.getBoundingClientRect();
        place(s, r.right + 2, r.top - 6, r.left - 2);
        if (focus) s.querySelector<HTMLElement>("button:enabled")?.focus();
      };
      b.onpointerenter = () => (clearTimeout(timer), (timer = setTimeout(show, 110)));
      b.onkeydown = (k) => {
        if (k.key === "ArrowRight" && more?.sub) k.stopPropagation(), show(true);
      };
      m.append(b);
    }
    if (m.lastElementChild?.tagName === "HR") m.lastElementChild.remove();
    m.onkeydown = (e) => {
      e.stopPropagation();
      const all = [...m.querySelectorAll<HTMLButtonElement>("button:enabled")];
      const i = all.indexOf(document.activeElement as HTMLButtonElement);
      if (e.key === "Escape") close(), pane().scroll.focus();
      if (e.key === "ArrowDown") all[(i + 1) % all.length]?.focus();
      if (e.key === "ArrowUp") all[(i - 1 + all.length) % all.length]?.focus();
      if (e.key === "ArrowLeft" && level) open.splice(level).forEach((o) => o.remove()), open[level - 1].querySelector<HTMLElement>(".open")?.focus();
      if (e.key.length === 1 && e.key !== " ") all.slice(i + 1).concat(all).find((b) => b.textContent!.toLowerCase().startsWith(e.key.toLowerCase()))?.focus();
      if (e.key.startsWith("Arrow") || e.key === "Tab") e.preventDefault();
    };
    m.oncontextmenu = (e) => e.preventDefault();
    open.push(m);
    return m;
  };
  const place = (m: HTMLElement, left: number, top: number, flip?: number) => {
    document.body.append(m);
    // Long menus use tighter rows before they have to scroll.
    m.classList.toggle("tight", m.scrollHeight > m.clientHeight + 1);
    const w = m.offsetWidth;
    if (flip !== undefined && left + w > innerWidth - 6) left = flip - w;
    m.style.left = `${Math.max(6, Math.min(left, innerWidth - w - 8))}px`;
    m.style.top = `${Math.max(6, Math.min(top, innerHeight - m.offsetHeight - 8))}px`;
  };
  const m = build(entries, 0);
  if (quick) {
    const bar = el("div", "quick");
    quick.forEach((b) => b.addEventListener("click", () => close()));
    bar.append(...quick);
    m.prepend(bar);
  }
  place(m, x, y);
  m.focus();
  closeMenu = close;
  addEventListener("pointerdown", away, true);
  addEventListener("blur", close);
}

/* Entries other programs add to the Windows menu */

interface Native { label: string; id: number; verb: string; icon: string | null; off: boolean; sub: number }
const toEntry = (n: Native): Entry =>
  n.label ? [n.label, "", () => invoke("menu_run", { id: n.id }), n.off, { icon: n.icon, sub: n.sub ? async () => (await invoke<Native[]>("menu_sub", { handle: n.sub })).map(toEntry) : undefined }] : null;
/** Glide has its own version of these. */
const OWN = new Set("open opennewwindow opennewtab opennewprocess explore cut copy paste pastelink delete rename properties link copyaspath undo redo refresh windows.sharing".split(" "));
const OWN_NAMES = /^(view|sort by|group by|refresh|paste|paste shortcut|undo.*|redo.*|open in terminal|properties|customi[sz]e this folder.*)$/i;
const closeWindows = () => void invoke("menu_close");

async function windowsMenu(paths: string[], folder: string | null) {
  const all = await invoke<Native[]>("menu_open", { paths, folder });
  return all.filter((n) => !OWN.has(n.verb) && !OWN_NAMES.test(n.label));
}
const windowsEntries = (paths: string[], folder: string | null) => windowsMenu(paths, folder).then((l) => l.map(toEntry));
let asked: { key: string; list: Promise<Native[]> } | null = null;
function askWindows(p: Pane) {
  const paths = p.selected.map((i) => i.path);
  const key = [p.path, ...paths].join("|");
  if (asked?.key !== key) asked = { key, list: windowsMenu(paths, paths.length ? null : p.path).catch(() => []) };
  const list = asked.list;
  return list;
}

export function dialog<T>(build: (box: HTMLElement, done: (v: T | null) => void) => HTMLElement | void) {
  return new Promise<T | null>((ok) => {
    const veil = el("div", "veil");
    const box = el("div", "dialog");
    box.setAttribute("role", "dialog");
    box.setAttribute("aria-modal", "true");
    const done = (v: T | null) => {
      veil.remove();
      pane().scroll.focus();
      ok(v);
    };
    veil.append(box);
    veil.addEventListener("pointerdown", (e) => e.target === veil && done(null));
    veil.onkeydown = (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(null);
    };
    const focus = build(box, done);
    document.body.append(veil);
    focus?.focus();
  });
}
export const confirm = (head: string, body: string, yes: string, danger = false) =>
  dialog<true>((box, done) => {
    const row = el("div", "row");
    const ok = button(yes, `btn ${danger ? "danger" : "primary"}`, () => done(true));
    row.append(button("Cancel", "btn", () => done(null)), ok);
    box.append(el("h2", "", head), el("p", "", body), row);
    return ok;
  });

const ICON = {
  cut: $("b-cut").innerHTML, copy: $("b-copy").innerHTML, paste: $("b-paste").innerHTML, rename: $("b-rename").innerHTML, remove: $("b-delete").innerHTML,
};
const VIEWS: [string, Partial<View>, string][] = [
  ["Extra large icons", { grid: true, tile: 300, mode: undefined }, "Ctrl+Shift+1"], ["Large icons", { grid: true, tile: 188, mode: undefined }, "Ctrl+Shift+2"], ["Medium icons", { grid: true, tile: 124, mode: undefined }, "Ctrl+Shift+3"], ["Small icons", { grid: true, tile: 92, mode: undefined }, "Ctrl+Shift+4"],
  ["List", { grid: true, mode: "list" }, "Ctrl+Shift+5"], ["Details", { grid: false, mode: undefined }, "Ctrl+Shift+6"], ["Tiles", { grid: true, mode: "tiles" }, "Ctrl+Shift+7"], ["Content", { grid: true, mode: "content" }, "Ctrl+Shift+8"],
];
const SORTS: [string, SortKey][] = [["Name", "name"], ["Date modified", "time"], ["Type", "kind"], ["Size", "size"], ["Date created", "made"]];
/** The usual ones, and the other columns this folder shows. */
const sortsOf = (p: Pane): [string, SortKey][] => [...SORTS, ...[...new Set([...p.columns, p.v.sort, p.v.group])].filter((c) => COLUMNS[c] && !SORTS.some((s) => s[1] === c)).map((c): [string, string] => [COLUMNS[c].name, c])];
const viewEntries = (p: Pane): Entry[] => VIEWS.map(([t, v, k]) => [t, k, () => p.setView(v), false, { on: v.grid === p.v.grid && v.mode === p.v.mode && (!v.grid || !!v.mode || v.tile === p.v.tile) }]);
/** Which columns the details view shows. */
function columnEntries(p: Pane): Entry[] {
  const now = p.columns;
  const flip = (c: string) => () => p.setView({ cols: now.includes(c) ? now.filter((x) => x !== c) : [...now, c] });
  const one = (c: string): Entry => [COLUMNS[c].name, "", flip(c), false, { on: now.includes(c) }];
  const all = Object.keys(COLUMNS).filter((c) => c !== "where" || p.path === BIN);
  const usual = all.filter((c) => now.includes(c) || ["time", "kind", "size", "made", "pixels", "length", "taken"].includes(c));
  return [...usual.map(one), ["More", "", () => {}, false, { sub: () => all.filter((c) => !usual.includes(c)).map(one) }], null, ["The usual columns", "", () => p.setView({ cols: undefined }), !p.v.cols]];
}
async function eject(path: string) {
  const name = drives.find((d) => d.path === path)?.name ?? path;
  // Glide itself must not be the one holding the drive.
  every((p) => p.path.toLowerCase().startsWith(path.toLowerCase()) && p.go(HOME));
  $("status").textContent = `Taking out ${name}`;
  try {
    await invoke("eject", { path });
    toast(`${name} can be unplugged now`);
  } catch (e) {
    toast(String(e));
  }
  watchAll();
  loadPlaces();
}
const sortEntries = (p: Pane): Entry[] => [
  ...sortsOf(p).map(([t, k]): Entry => [t, "", () => p.setView({ sort: k }), false, { on: p.v.sort === k }]),
  null,
  ["Ascending", "", () => p.setView({ down: false }), false, { on: !p.v.down }],
  ["Descending", "", () => p.setView({ down: true }), false, { on: p.v.down }],
];
const groupEntries = (p: Pane): Entry[] => [["None", "", () => p.setView({ group: "" }), false, { on: !p.v.group }], null, ...sortsOf(p).map(([t, k]): Entry => [t, "", () => p.setView({ group: k }), false, { on: p.v.group === k }])];
function viewMenu(p: Pane): Entry[] {
  return [
    ...viewEntries(p),
    null,
    ["Sort by", "", () => {}, false, { sub: () => sortEntries(p) }],
    ["Group by", "", () => {}, false, { sub: () => groupEntries(p) }],
    ["Columns", "", () => {}, p.v.grid || p.loose, { sub: () => columnEntries(p) }],
    null,
    ["Boxes to tick", "", () => ((prefs.checks = !prefs.checks), save(), tabs.forEach((t) => t.panes.forEach((x) => x.layout(true)))), false, { on: prefs.checks }],
    ["Compact rows", "", () => ((prefs.compact = !prefs.compact), save(), tabs.forEach((t) => t.panes.forEach((x) => x.layout(true)))), false, { on: prefs.compact }],
    ["Hidden items", "Ctrl+H", toggleHidden, false, { on: prefs.hidden }],
    ["Preview pane", "Alt+P", () => togglePreview(), false, { on: prefs.preview }],
    ["Use this view for all folders", "", () => ((prefs.view = { ...p.v }), (prefs.views = {}), save(), toast("All folders now use this view"))],
    null,
    ["Theme", "", () => {}, false, { sub: () => [["Same as Windows", "system"], ["Light", "light"], ["Dark", "dark"]].map(([t, k]): Entry => [t, "", () => setLook({ theme: k }), false, { on: settings?.theme === k }]) }],
  ];
}

function quickTools(p: Pane): Entry[] {
  if (far(p.path)) return [];
  const s = p.selected;
  const one = s.length === 1 ? s[0] : null;
  const paths = s.map((i) => i.path);
  const here = one?.dir ? one.path : !s.length ? p.path : null;
  const photos = s.filter((i) => PHOTO.has(ext(i.name)));
  return [
    ...(s.length || real(p.path) ? ([[s.length ? "Send to a phone" : "Receive from a phone", "", () => share(paths, real(p.path) ? p.path : (parent(paths[0]) ?? ""))]] as Entry[]) : []),
    ...(s.length ? ([["Share with Windows", "", () => call("share_windows", { paths })]] as Entry[]) : []),
    ...(s.length ? ([["Put on the shelf", "Ctrl+B", () => keep(paths)], ["Move into new folder", "", () => intoFolder(paths)]] as Entry[]) : []),
    ...(one && PHOTO.has(ext(one.name)) ? ([["Copy text from picture", "", () => readText(one)]] as Entry[]) : []),
    ...(s.length && s.every(isVideo) ? ([["Compress video", "", () => compress(s)]] as Entry[]) : []),
    ...(s.length > 1 && s.every(isPdf) ? ([["Merge PDFs", "", () => mergePdf(s)]] as Entry[]) : []),
    ...(one && isPdf(one) ? ([["Split PDF", "", () => splitPdf(one)], ["Copy with a password", "", () => protectPdf(one)]] as Entry[]) : []),
    ...(one && canLock(one) ? ([["Copy without password", "", () => openCopy(one)]] as Entry[]) : []),
    ...(s.length ? ([["ZIP with a password", "", () => zipWithPassword(s)]] as Entry[]) : []),
    ...(s.length === 2 && s.every((i) => i.dir) ? ([["Compare these folders", "", () => compareWith(paths[0], paths[1])]] as Entry[]) : []),
    ...(!s.length && tab.panes.length > 1 && tab.panes.every((x) => real(x.path)) ? ([["Compare both sides", "", () => newTab(`${CMP}${tab.panes[0].path}|${tab.panes[1].path}`)]] as Entry[]) : []),
    ...(photos.length ? ([["Resize or convert pictures", "", () => convert(photos)]] as Entry[]) : []),
    ...(one && !one.dir ? ([["Checksums", "", () => checksums(one)]] as Entry[]) : []),
    ...(s.length && s.every((i) => !i.dir) ? ([["See what's using this", "", () => lockers(s)]] as Entry[]) : []),
    ["Copy names", "", () => navigator.clipboard.writeText((s.length ? s : p.view).map((i) => i.name).join("\r\n")).then(() => toast("Names copied"))],
    ...(here && real(here) ? ([null, ["Largest files", "", () => newTab(BIG + here)], ["Find duplicates", "", () => newTab(DUP + here)], ...folderTools(here)] as Entry[]) : []),
  ];
}

async function itemMenu(p: Pane, x: number, y: number) {
  const s = p.selected;
  const one = s.length === 1 ? s[0] : null;
  if (p.path === BIN && !p.finding) {
    return menu(x, y, [
      ["Restore", "", () => restoreBin(p), !s.length],
      ["Delete permanently", "Del", () => remove(true), !s.length],
      null,
      ["Empty Recycle Bin", "", emptyBin, !p.all.length],
    ]);
  }
  if (p.path === NET) return menu(x, y, [["Open", "Enter", () => open(one!), !one], ["Refresh", "F5", p.refresh], null, ["Map network drive", "", () => call("map_drive", { connect: true })], ["Connect to a server (SSH)", "", ssh.connect]]);
  if (isSsh(p.path) && !p.finding) return menu(x, y, ssh.menuOf(p, open, quickLook));
  if (isDev(p.path)) return menu(x, y, device.menuOf(p, open, quickLook));
  if (isZip(p.path) && !p.finding) {
    return menu(x, y, [
      ["Open", "Enter", () => open(one!), !one],
      ["Quick look", "Space", quickLook, !one || (one.dir && (isSsh(one.path) || isZip(one.path)))],
      null,
      ["Copy", "Ctrl+C", () => clip(false), !s.length],
      ["Extract here", "", () => extract(s), !s.length],
      ["Extract to", "", () => extract(s, true), !s.length],
      null,
      ["Copy names", "", () => navigator.clipboard.writeText((s.length ? s : p.view).map((i) => i.name).join("\r\n")).then(() => toast("Names copied"))],
    ]);
  }
  const paths = s.map((i) => i.path);
  if (!s.length && !real(p.path)) return;
  // Usually ready at once. If a program is slow, its entries go in a submenu instead,
  // so nothing moves under the pointer.
  const list = askWindows(p);
  asked = null;
  const native = await Promise.race([list, new Promise<null>((ok) => setTimeout(ok, 450, null))]);
  const fromWindows: Entry[] = native ? native.filter((n) => s.length || !/^new$/i.test(n.label)).map(toEntry) : [["More from Windows", "", () => {}, false, { sub: () => list.then((l) => l.map(toEntry)) }]];
  const tools: Entry = ["Quick tools", "", () => {}, false, { sub: () => quickTools(p) }];
  if (!s.length) {
    return menu(x, y, [
      ["View", "", () => {}, false, { sub: () => viewEntries(p) }],
      ["Sort by", "", () => {}, false, { sub: () => sortEntries(p) }],
      ["Group by", "", () => {}, false, { sub: () => groupEntries(p) }],
      ["Select", "", () => {}, false, { sub: () => selectEntries(p) }],
      ["Refresh", "F5", again],
      null,
      ["New", "", () => {}, false, { sub: () => newEntries(list) }],
      ["Paste", "Ctrl+V", paste],
      ["Undo", "Ctrl+Z", () => undo()],
      ["Redo", "Ctrl+Y", redo],
      null,
      ["Open in Terminal", "Ctrl+`", () => termIn(p.path)],
      ...fromWindows,
      null,
      tools,
      ["Copy path", "Ctrl+Shift+C", () => copyPath([p.path])],
      ["Properties", "Alt+Enter", () => call("properties", { paths: [p.path] })],
    ], closeWindows);
  }
  const quick = ([["Cut (Ctrl+X)", ICON.cut, () => clip(true)], ["Copy (Ctrl+C)", ICON.copy, () => clip(false)], ["Paste into folder", ICON.paste, () => paste(one?.path), !one?.dir], ["Rename (F2)", ICON.rename, rename], ["Delete (Del)", ICON.remove, () => remove(false)]] as [string, string, () => unknown, boolean?][]).map(([t, svg, run, off]) => {
    const b = tool(t, "", run);
    b.innerHTML = svg;
    b.disabled = !!off;
    return b;
  });
  menu(x, y, [
    ["Open", "Enter", () => openAll(s)],
    ...(one?.dir ? ([["Open in new tab", "Ctrl+Enter", () => newTab(one.path)], ["Open in new window", "", () => call("window_new", { path: one.path })], ["Open in Terminal", "", () => termIn(one.path)], [prefs.pins.includes(one.path) ? "Unpin from sidebar" : "Pin to sidebar", "", () => pin(one.path)]] as Entry[]) : []),
    ...(one?.dir && !one.bin && !isSsh(one.path) && !isZip(one.path) ? ([["Quick look", "Space", () => view(one, true, true)]] as Entry[]) : []),
    ...(one && !one.dir ? ([["Quick look", "Space", () => view(one, true, true)], ...(isZip(one.path) || isSsh(one.path) ? [] : [["Earlier versions", "", () => versions(one)]])] as Entry[]) : []),
    ...(one && !one.dir && !native?.some((n) => /^open with/i.test(n.label)) ? ([["Open with", "", () => call("open_path", { path: one.path, verb: "openas" })]] as Entry[]) : []),
    ...(p.loose && one ? ([["Show in folder", "", () => showIn(p, one.path)]] as Entry[]) : []),
    ...gitEntries(p, one),
    null,
    ...(s.every((i) => ARCHIVE.has(ext(i.name))) ? ([["Extract here", "", () => unlocked("archive", { paths, extract: true })]] as Entry[]) : []),
    ["Compress to ZIP", "", () => call("archive", { paths, extract: false }), p.loose && s.length > 1],
    ...fromWindows,
    null,
    ...(s.length === 1 && !s[0].dir && editable(s[0]) ? ([["Edit in Glide", "", () => view(s[0], true)]] as Entry[]) : []),
    ["Select", "", () => {}, false, { sub: () => selectEntries(p) }],
    ["Tag", "", () => {}, false, { sub: () => tagEntries(s) }],
    tools,
    ["Copy path", "Ctrl+Shift+C", () => copyPath(paths)],
    ["Create shortcut", "", () => call("make_shortcut", { paths, dest: parent(paths[0]) })],
    ["Properties", "Alt+Enter", () => call("properties", { paths })],
  ], closeWindows, quick);
}
/** New folder and text file, plus whatever installed programs offer. */
async function newEntries(list: Promise<Native[]>): Promise<Entry[]> {
  const own: Entry[] = [["Folder", "Ctrl+Shift+N", () => make(true)], ["Text document", "", () => make(false)], ["Markdown document", "", () => make(false, "New document.md")]];
  const n = (await list).find((e) => /^new$/i.test(e.label) && e.sub);
  if (!n) return own;
  const more = (await invoke<Native[]>("menu_sub", { handle: n.sub })).filter((e) => e.label && !/^(folder|text document)$/i.test(e.label));
  return [...own, null, ...more.map(toEntry)];
}

/* Selecting */

const invert = (p: Pane) => p.choose(p.view.filter((i) => !p.sel.has(i.path)).map((i) => i.path));
function sameType(p: Pane) {
  const t = new Set(p.selected.map((i) => (i.dir ? "/" : ext(i.name))));
  p.choose(p.view.filter((i) => t.has(i.dir ? "/" : ext(i.name))).map((i) => i.path));
}
const selectEntries = (p: Pane): Entry[] => [
  ["Everything", "Ctrl+A", () => p.choose(p.view.map((i) => i.path))],
  ["The opposite", "Ctrl+Shift+I", () => invert(p)],
  ["All of this type", "", () => sameType(p), !p.selected.length],
  ["Nothing", "Esc", () => p.choose([])],
];

/* Quick tools */

export function ask(head: string, label: string, v: string, yes: string) {
  return dialog<string>((box, done) => {
    const l = el("label", "", label);
    const i = el("input") as HTMLInputElement;
    i.value = v;
    i.spellcheck = false;
    i.onkeydown = (e) => void (e.key === "Enter" && i.value.trim() && done(i.value.trim()));
    l.append(i);
    const row = el("div", "row");
    row.append(button("Cancel", "btn", () => done(null)), button(yes, "btn primary", () => i.value.trim() && done(i.value.trim())));
    box.append(el("h2", "", head), l, row);
    setTimeout(() => i.select());
    return i;
  });
}
async function intoFolder(paths: string[]) {
  const p = pane();
  const name = await ask(`Move ${paths.length === 1 ? base(paths[0]) : nItems(paths.length)} into a new folder`, "Folder name", "New folder", "Move");
  if (name) await call("into_folder", { paths, name }), p.refresh();
}
function convert(photos: Item[]) {
  dialog<[string, number]>((box, done) => {
    const ask = (label: string, options: [string, string][]) => {
      const l = el("label", "", label);
      const s = choice(label, options);
      l.append(s);
      return [l, s] as const;
    };
    const [a, side] = ask("Longest side", [["0", "Keep the size"], ["3840", "3840 pixels (4K)"], ["2560", "2560 pixels (2K)"], ["1920", "1920 pixels"], ["1280", "1280 pixels"], ["800", "800 pixels"]]);
    const [b, format] = ask("Format", [["jpg", "JPEG, small files"], ["png", "PNG, no quality loss"]]);
    side.value = "1920";
    const ok = button("Make copies", "btn primary", () => done([format.value, Number(side.value)]));
    const row = el("div", "row");
    row.append(button("Cancel", "btn", () => done(null)), ok);
    box.append(el("h2", "", `Resize or convert ${photos.length === 1 ? photos[0].name : `${photos.length} pictures`}`), el("p", "", "New files are made next to the originals, which stay as they are."), a, b, row);
    return ok;
  }).then((r) => r && call("convert", { paths: photos.map((i) => i.path), format: r[0], max: r[1] }));
}
function checksums(i: Item) {
  dialog((box, done) => {
    const list = el("div", "sums", "Reading the file");
    const l = el("label", "", "Compare with");
    const cmp = el("input") as HTMLInputElement;
    cmp.spellcheck = false;
    l.append(cmp);
    const verdict = el("p");
    const row = el("div", "row");
    row.append(button("Close", "btn", () => done(null)));
    box.append(el("h2", "cut", i.name), list, l, verdict, row);
    call<[string, string]>("checksums", { path: i.path }).then((v) => {
      list.replaceChildren(...["SHA-256", "MD5"].flatMap((n, k) => [el("span", "dim", n), button(v[k], "sum", () => navigator.clipboard.writeText(v[k]).then(() => toast(`${n} copied`)))]));
      cmp.oninput = () => {
        const t = cmp.value.trim().toLowerCase();
        verdict.textContent = !t ? "" : v.includes(t) ? "They match" : "They do not match";
        verdict.className = !t || v.includes(t) ? "good" : "bad";
      };
    });
    return cmp;
  });
}
async function lockers(s: Item[]) {
  const l = await call<string[]>("lockers", { paths: s.map((i) => i.path) });
  toast(l.length ? `In use by ${l.join(", ")}` : "No program is using it");
}

/** Ctrl+K: run any action or jump to any folder by typing a few letters. */
function palette() {
  const p = pane();
  const go = (path: string) => () => pane().go(path);
  const all: [string, string, () => unknown][] = [
    ["New folder", "Ctrl+Shift+N", () => make(true)], ["New text document", "", () => make(false)], ["New tab", "Ctrl+T", () => newTab()], ["New window", "Ctrl+N", () => call("window_new", { path: p.path })],
    ["Split view", "Ctrl+\\", split], ["Preview pane", "Alt+P", togglePreview], ["Ask AI", "Ctrl+I", () => askAi()], ["Hidden items", "Ctrl+H", toggleHidden], ["Undo", "Ctrl+Z", undo], ["Redo", "Ctrl+Y", redo],
    ["Select all", "Ctrl+A", () => p.choose(p.view.map((i) => i.path))], ["Invert selection", "Ctrl+Shift+I", () => invert(p)], ...(p.selected.length ? ([["Select all of this type", "", () => sameType(p)]] as [string, string, () => unknown][]) : []),
    ...(!p.selected.length && real(p.path) ? ([["Receive from a phone", "", () => share([], p.path)]] as [string, string, () => unknown][]) : []),
    ["Search text inside files", "Ctrl+Shift+F", findInside], ["Save these tabs as a workspace", "", saveSpace], ...prefs.spaces.map((s: Space): [string, string, () => unknown] => [`Workspace: ${s.name}`, "", () => openSpace(s)]), ...(p.query.trim() ? ([["Save this search", "", () => saveSearch(p)]] as [string, string, () => unknown][]) : []), ...prefs.searches.map((s: Search): [string, string, () => unknown] => [`Search: ${s.name}`, "", () => runSearch(s)]), ...everywhere(), ...drives.map((d): [string, string, () => unknown] => [`Disk map of ${d.name}`, "", () => newTab(MAP + d.path)]), ...drives.map((d): [string, string, () => unknown] => [`Why is ${d.name} full? What grew`, "", () => newTab(GREW + d.path)]),
    ["Largest files on this PC", "", () => newTab(BIG)], ...(real(p.path) ? ([["Largest files here", "", () => newTab(BIG + p.path)], ["Find duplicates here", "", () => newTab(DUP + p.path)], ...folderTools(p.path).map(([t, k, f]): [string, string, () => unknown] => [`${t} (this folder)`, k, f]), ["Open in Terminal", "Ctrl+`", () => termIn(p.path)], ["Open in Windows Terminal", "", () => call("terminal", { dir: p.path })], ["Copy path of this folder", "", () => copyPath([p.path])]] as [string, string, () => unknown][]) : []),
    ...quickTools(p).flatMap((e): [string, string, () => unknown][] => (e && p.selected.length ? [[`${e[0]} (selection)`, "", e[2]]] : [])),
    ...VIEWS.map(([t, v, k]): [string, string, () => unknown] => [`View: ${t}`, k, () => p.setView(v)]),
    ...SORTS.flatMap(([t, k]): [string, string, () => unknown][] => [[`Sort by ${t.toLowerCase()}`, "", () => p.sortBy(k)], [`Group by ${t.toLowerCase()}`, "", () => p.setView({ group: k })]]),
    ["Theme: same as Windows", "", () => setLook({ theme: "system" })], ["Theme: light", "", () => setLook({ theme: "light" })], ["Theme: dark", "", () => setLook({ theme: "dark" })],
    ["Map network drive", "", () => call("map_drive", { connect: true })], ["Empty Recycle Bin", "", emptyBin], ["Settings", "Ctrl+,", () => call("show_copier", { settings: true })],
    ...[...places, ...drives].map((x): [string, string, () => unknown] => [`Go to ${x.name}`, "", go(x.path)]), ["Go to Network", "", go(NET)], ["Go to Recycle Bin", "", go(BIN)],
  ];
  let run: (() => unknown) | null = null;
  dialog<true>((box, done) => {
    box.classList.add("palette");
    const i = el("input") as HTMLInputElement;
    i.placeholder = "Type an action or a folder name";
    i.spellcheck = false;
    const list = el("div", "hits");
    let [at, seq] = [0, 0];
    const mark = () => [...list.children].forEach((c, k) => (c.classList.toggle("sel", k === at), k === at && c.scrollIntoView({ block: "nearest" })));
    const row = (t: string, k: string, f: () => unknown) => {
      const b = button("", "hit", () => ((run = f), done(true)));
      b.append(el("span", "cut", t), el("kbd", "cut", k));
      return b;
    };
    const draw = async () => {
      const q = i.value.trim().toLowerCase();
      const n = ++seq;
      const words = q.split(/\s+/);
      const hit = all.filter((a) => words.every((w) => a[0].toLowerCase().includes(w))).sort((a, b) => Number(b[0].toLowerCase().startsWith(q)) - Number(a[0].toLowerCase().startsWith(q)));
      at = 0;
      list.replaceChildren(...hit.slice(0, q ? 8 : 40).map((a) => row(...a)));
      mark();
      if (q.length < 2) return;
      const f = await invoke<Found>("search", { query: `folder: ${q}`, scope: null });
      if (n !== seq) return;
      list.append(...f.paths.slice(0, 12).map((x) => row(base(x), parent(x) === HOME ? "" : parent(x), go(x))));
      mark();
    };
    i.oninput = draw;
    i.onkeydown = (e) => {
      const d = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
      if (d) e.preventDefault(), (at = (at + d + list.children.length) % Math.max(1, list.children.length)), mark();
      if (e.key === "Enter") (list.children[at] as HTMLElement)?.click();
    };
    box.append(i, list);
    draw();
    return i;
  }).then(() => run?.());
}

/* Actions */

async function open(i: Item | undefined) {
  if (!i || i.bin) return;
  if (i.dir) return pane().go(i.path);
  if (pane().path.startsWith(GIT) && !pane().finding) return diff(pane(), i);
  if (isZip(i.path)) i = await unpacked(i);
  if (isSsh(i.path)) i = await ssh.opened(i).catch(() => undefined);
  else if (isDev(i.path)) i = await device.opened(i).catch(() => undefined);
  if (!i) return;
  // Disc images are mounted by Windows, as before.
  if (settings?.viewer && ARCHIVE.has(ext(i.name)) && !/^(iso|jar)$/.test(ext(i.name))) return pane().go(`${ZIP}${i.path}|`);
  if (settings?.viewer && opensHere(i)) return view(i, false);
  const folder = await call<string | null>("open_path", { path: i.path });
  if (folder) pane().go(folder);
}
const copyPath = (p: string[]) => navigator.clipboard.writeText(p.map((x) => `"${x}"`).join("\r\n")).then(() => toast(p.length === 1 ? "Path copied" : "Paths copied"));

async function clip(cut: boolean) {
  const s = pane().selected;
  if (!s.length || s[0].bin) return;
  if (isSsh(s[0].path)) return cut ? toast("Files on a server can be copied, not cut") : ssh.copy(s);
  if (isDev(s[0].path)) return cut ? toast("Files on a phone can be copied, not cut") : device.copy(s);
  if (isZip(s[0].path)) {
    if (cut) return toast("Files can be copied out of an archive, not cut");
    await call("clip_write", { files: await take(s), cut: false });
    return toast(`${s.length === 1 ? s[0].name : nItems(s.length)} copied`);
  }
  await call("clip_write", { files: s.map((i) => i.path), cut });
  cutPaths = new Set(cut ? s.map((i) => i.path) : []);
  tab.panes.forEach((p) => p.draw());
}
export async function transfer(sources: string[], dest: string, moving: boolean, seq: number | null = null, sure = false): Promise<void> {
  try {
    await invoke("start", { sources, dest, moving, seq, sure });
  } catch (e) {
    const [, need, free] = /^no-room\|(\d+)\|(\d+)$/.exec(String(e))?.map(Number) ?? [];
    if (need) {
      if (await confirm("There is not enough room", `This takes ${size(need)}, and ${/^[a-z]:/i.test(dest) ? title(dest.slice(0, 3)) : title(dest)} has ${size(free)} free. ${size(need - free)} more is needed, unless files there are replaced or skipped.`, "Try anyway")) return transfer(sources, dest, moving, seq, true);
      return;
    }
    if (e !== "needs-admin") return toast(String(e));
    if (await confirm("Administrator rights needed", `Windows protects ${title(dest)}. It will ask for permission and finish this itself.`, "Continue"))
      await call("elevated", { kind: moving ? "move" : "copy", paths: sources, dest, name: "" });
  }
}
async function paste(into?: string) {
  const dest = typeof into === "string" ? into : takes(pane().path);
  if (!real(dest) && !isSsh(dest) && !isDev(dest)) return;
  if (!isDev(dest) && (await ssh.pasteTo(dest))) return;
  if (!isSsh(dest) && (await device.pasteTo(dest, pane()))) return;
  const c = await call<[string[], boolean, number] | null>("clip_read");
  if (isDev(dest)) return c ? device.send(c[0], pane(), dest) : toast("There are no files on the clipboard to copy");
  if (isSsh(dest)) return c ? ssh.send(c[0], dest) : toast("There are no files on the clipboard to upload");
  if (!c) {
    // A copied picture or text becomes a file.
    const made = await call<[string, number] | null>("clip_save", { dir: dest });
    if (!made) return toast("There is nothing on the clipboard to paste");
    const [name, step] = made;
    toast(`${name} made from the clipboard`, ["Undo", () => undo(step)]);
    const p = pane();
    return void (p.path === dest && !p.finding && p.go(dest, "stay", name));
  }
  cutPaths.clear();
  await transfer(c[0], dest, c[1], c[2]);
}
async function remove(permanent: boolean) {
  const p = pane();
  const s = p.selected;
  if (!s.length) return;
  if (isSsh(s[0].path)) return ssh.remove(s);
  if (isDev(s[0].path)) return device.remove(s, p);
  if (isZip(s[0].path)) return toast("Files inside an archive can't be deleted here");
  const what = s.length === 1 ? s[0].name : nItems(s.length);
  const bins = s.filter((i) => i.bin).map((i) => i.bin!);
  if (bins.length || permanent) {
    if (!(await confirm(`Delete ${what} permanently?`, "This can't be undone.", "Delete", true))) return;
    if (bins.length) return call("bin_delete", { bins });
  }
  gone.clear();
  s.forEach((i) => gone.add(i.path));
  const set = new Set(s.map((i) => i.path.toLowerCase()));
  const key = --waiting;
  leaving.set(key, set);
  release($("preview")); // an open video can't be deleted
  every((x) => x.drop(set));
  const id = await call<number>("delete", { paths: s.map((i) => i.path), permanent }).catch(() => 0);
  leaving.delete(key);
  if (!id || seen.has(id)) return afterJob(set);
  leaving.set(id, set);
}
/** Items being deleted, by job. They are not shown while that goes on. */
const leaving = new Map<number, Set<string>>();
let waiting = 0;
const away = (path: string) => {
  const p = path.toLowerCase();
  for (const s of leaving.values()) if (s.has(p)) return true;
  return false;
};
const stamp = (i: Item) => `${i.name}|${i.size}|${i.time}|${i.flags}|${i.path}`;
const same = (a: Item[], b: Item[]) => {
  if (a.length !== b.length) return false;
  const s = new Set(b.map(stamp));
  return a.every((i) => s.has(stamp(i)));
};
const every = (f: (p: Pane) => unknown) => tabs.forEach((t) => t.panes.forEach(f));
/** Brings every view up to date that may show these items, or all of them. */
function afterJob(paths?: Set<string>) {
  const from = paths && new Set([...paths].map((p) => parent(p).toLowerCase()));
  every((p) => {
    if (renaming?.pane === p) return;
    if (p.finding) return p.dug ? undefined : p.search(true);
    if (p.path === BIN || !from || from.has(p.path.toLowerCase())) p.refresh();
  });
}

/** With `step` only that one; without, whatever was done last. */
export async function undo(step?: number) {
  try {
    toast(await call<string>("undo", { redo: false, step: typeof step === "number" ? step : null }));
  } finally {
    gone.clear();
    afterJob();
  }
}
async function redo() {
  await call<string>("undo", { redo: true, step: null }).then(toast, () => {});
  afterJob();
}
async function make(folder: boolean, wanted = folder ? "New folder" : "New text document.txt") {
  const p = pane();
  if (isSsh(p.path)) return ssh.make(p, folder);
  const dir = takes(p.path);
  if (!real(dir)) return;
  let name = wanted;
  try {
    name = await invoke<string>("create", { dir, name: wanted, folder });
  } catch (e) {
    if (e !== "Access denied" || !folder) return toast(String(e));
    if (!(await confirm("Administrator rights needed", `Windows protects ${title(dir)}. It will ask for permission.`, "Continue"))) return;
    await call("elevated", { kind: "folder", paths: [], dest: dir, name });
  }
  if (p.finding) p.query = "";
  await p.go(p.path, "stay", name);
  p.rename();
}
function rename() {
  const p = pane();
  if (isZip(p.path) && !p.finding) return toast("Files inside an archive can't be renamed here");
  const s = p.selected;
  if (s.length < 2) return p.rename(s.length ? p.view.indexOf(s[0]) : -1);
  dialog<[string, string][]>((box, done) => {
    const field = (label: string, v = "") => {
      const l = el("label", "", label);
      const i = el("input") as HTMLInputElement;
      i.value = v;
      i.spellcheck = false;
      i.oninput = show;
      l.append(i);
      return [l, i] as const;
    };
    const sample = el("div", "sample dim");
    const go = button("Rename", "btn primary", () => done(result()));
    const [a, pattern] = field("New name. {name} is the old name, {n} a number", "{name}");
    const [b, find] = field("Find in name");
    const [c, swap] = field("Replace with");
    const result = (): [string, string][] =>
      s.map((i, k) => {
        const e = i.dir ? "" : ext(i.name) && i.name.slice(i.name.lastIndexOf("."));
        let stem = e ? i.name.slice(0, -e.length) : i.name;
        if (find.value) stem = stem.split(find.value).join(swap.value);
        const n = String(k + 1).padStart(String(s.length).length, "0");
        return [i.path, pattern.value.replaceAll("{name}", stem).replaceAll("{n}", n) + e];
      });
    function show() {
      const r = result();
      const names = r.map((x) => x[1].toLowerCase());
      const clash = new Set(names).size < names.length;
      go.disabled = clash || names.some((n) => !n || /[\\/:*?"<>|]/.test(n));
      sample.replaceChildren(...(clash ? [el("span", "", "Some names would be the same. Add {n} to number them")] : r.slice(0, 40).map((x) => el("span", "cut", x[1]))));
    }
    const row = el("div", "row");
    row.append(button("Cancel", "btn", () => done(null)), go);
    box.append(el("h2", "", `Rename ${nItems(s.length)}`), a, b, c, sample, row);
    show();
    return pattern;
  }).then(async (pairs) => {
    if (!pairs) return;
    const step = await call<number>("rename", { pairs }).finally(p.refresh);
    toast(`${nItems(pairs.length)} renamed`, step ? ["Undo", () => undo(step)] : undefined);
  });
}
function toggleHidden() {
  prefs.hidden = !prefs.hidden;
  save();
  tabs.forEach((t) => t.panes.forEach((p) => p.finding || p.arrange()));
  chrome();
}

async function binItems(): Promise<Item[]> {
  const l = await invoke<{ original: string; bin: string; size: number; deleted: number; dir: boolean }[]>("bin_list");
  return l.map((b) => ({ name: base(b.original), path: b.original + "\u0000" + b.bin, bin: b.bin, size: b.size, time: b.deleted / 1e4 - 11644473600000, flags: b.dir ? DIR : 0, dir: b.dir }));
}
async function restoreBin(p: Pane) {
  const s = p.selected;
  await call("bin_restore", { items: s.map((i) => [i.path.split("\u0000")[0], i.bin]) }).finally(p.refresh);
  toast(`${s.length === 1 ? s[0].name : nItems(s.length)} restored`);
}
async function emptyBin() {
  if (!(await confirm("Empty the Recycle Bin?", "Everything in it is deleted for good.", "Empty", true))) return;
  await call("bin_empty");
  tabs.forEach((t) => t.panes.forEach((p) => p.path === BIN && p.refresh()));
}

/* Preview */

/** Draws an item and its details into the preview pane. */
async function fill(stage: HTMLElement, meta: HTMLElement, i: Item) {
  meta.textContent = about(i);
  if (isSsh(i.path)) {
    if (i.dir) return;
    // Small ones are fetched to be shown; a large one waits until it is asked for.
    if (i.size > 3e6) return void stage.append(el("p", "dim", "On the server. Open it to download and see it"));
    i = { ...i, path: (await ssh.bring([i]))[0] };
  }
  if (isDev(i.path)) {
    if (i.dir) return;
    if (i.size > 40e6) return void stage.append(el("p", "dim", "On the device. Open it to copy and see it"));
    i = await device.opened(i);
  }
  if (isZip(i.path)) {
    if (i.dir || i.size > 60e6) return;
    const [zip, name] = i.path.slice(ZIP.length).split("|");
    const real = await invoke<string[]>("pack_take", { path: zip, names: [name] }).catch((e) => void stage.append(el("p", "dim", lockedFile(e) ? "Protected by a password. Open the file to enter it" : String(e))));
    if (!real) return;
    i = { ...i, path: real[0] };
  }
  const add = (t?: string) => t && meta.isConnected && (meta.textContent += `, ${t}`);
  stage.addEventListener("meta", (e) => add((e as CustomEvent<string>).detail));
  stage.addEventListener("expand", () => view(i, true));
  stage.addEventListener("again", () => ((lookKey = ""), look()));
  add((await render(stage, i, false)).meta);
}

let lookKey = "";
let lookTimer = 0;
function look() {
  const i = pane().selected[0];
  const host = $("preview");
  const key = prefs.preview ? `${i?.path}|${i?.time}` : "";
  host.hidden = !prefs.preview;
  host.style.width = `${prefs.previewWidth}px`;
  if (key === lookKey) return;
  // An editor reads the file again by itself, so the cursor stays where it is.
  const same = !!i && lookKey.startsWith(`${i.path}|`);
  lookKey = key;
  if (same && prefs.preview && stillHere(host)) return void (host.querySelector(".look > .dim")!.textContent = about(i!));
  clearTimeout(lookTimer);
  release(host);
  if (!prefs.preview || !i || i.bin) return host.replaceChildren(el("p", "dim", "Select a file to preview it"));
  // Holding an arrow key should not open every file on the way.
  lookTimer = setTimeout(() => {
    const [box, stage, meta] = [el("div", "look"), el("div", "stage-host"), el("div", "dim")];
    box.append(stage, el("h2", "", i.name), meta);
    host.replaceChildren(grip(), box);
    fill(stage, meta, i);
  }, 60);
}
/** The bar between the files and the preview. A double click goes to half and back. */
function grip() {
  const g = el("i", "grip");
  const room = () => $("panes").parentElement!.clientWidth;
  g.title = "Drag to resize, double click for half";
  g.ondblclick = () => {
    prefs.previewWidth = Math.abs($("preview").offsetWidth - room() / 2) < 4 ? 320 : Math.round(room() / 2);
    $("preview").style.width = `${prefs.previewWidth}px`;
    save();
  };
  g.onpointerdown = (d) => {
    g.setPointerCapture(d.pointerId);
    const was = $("preview").offsetWidth;
    g.onpointermove = (m) => ($("preview").style.width = `${(prefs.previewWidth = Math.max(220, Math.min(room() - 180, was + d.clientX - m.clientX)))}px`);
    g.onpointerup = () => ((g.onpointermove = null), save());
  };
  return g;
}

/** Opens a file in the viewer window, with its neighbours to leaf through. */
function view(start: Item, quick: boolean, hold = false) {
  $("preview").querySelectorAll<HTMLMediaElement>("video, audio").forEach((v) => v.pause());
  const media = isMedia(start);
  const list = pane().view.filter((i) => !i.dir && !i.bin && (media ? isMedia(i) : quick || opensHere(i)));
  const at = list.findIndex((i) => i.path === start.path);
  if (at < 0) list.splice(0, list.length, start);
  const slim = list.map(({ name, path, size, time, dir, film }) => ({ name, path, size, time, dir, film }));
  call("view_open", { show: { list: slim, at: Math.max(0, at), from: getCurrentWindow().label, hold } });
}
// The selection follows the viewer, so closing it leaves you at the last file seen.
getCurrentWindow().listen<{ path: string; done: boolean }>("viewed", ({ payload: v }) => {
  const p = tab.panes.find((x) => x.view.some((i) => i.path === v.path));
  if (p) p.pick(p.view.findIndex((i) => i.path === v.path));
  if (v.done) pane().scroll.focus();
});
const editable = (i: Item) => !i.film && i.size < 8 << 20 && /^(txt|log|md|markdown|html?|xhtml|css|scss|sass|less|[cm]?[jt]sx?|json[c5]?|xml|svg|ya?ml|toml|ini|cfg|conf|env|properties|py|rs|c|h|cpp|hpp|cs|java|kt|go|php|rb|lua|sql|sh|bat|cmd|ps1|vue|svelte|gitignore|editorconfig)$/.test(ext(i.name));
/** Space. Held down, the viewer closes when it is let go. */
function quickLook(e?: KeyboardEvent) {
  if (e?.repeat) return;
  const i = pane().selected[0];
  if (i && isDev(i.path)) return i.dir ? undefined : device.opened(i).then((x) => view(x, true, true), () => {});
  if (i && isSsh(i.path)) return i.dir ? undefined : ssh.opened(i).then((x) => view(x, true, true), () => {});
  if (i && isZip(i.path)) return i.dir ? undefined : unpacked(i).then((x) => view(x, true, true));
  if (i && !i.bin) view(i, true, true);
}

/* Address and search */

function editPath() {
  const i = $<HTMLInputElement>("path");
  $("crumbs").hidden = true;
  i.hidden = false;
  i.value = real(pane().path) ? pane().path : "";
  i.focus();
  i.select();
}
$("b-trail").onclick = () => {
  const r = $("address").getBoundingClientRect();
  trailMenu(r.left, r.bottom + 6);
};
$("back").oncontextmenu = steps(true);
$("fwd").oncontextmenu = steps(false);
$("path").onblur = () => (($("path").hidden = true), ($("crumbs").hidden = false), $("hints").replaceChildren());
let hintSeq = 0;
$("path").oninput = async () => {
  const v = $<HTMLInputElement>("path").value;
  const cutAt = v.lastIndexOf("\\");
  const n = ++hintSeq;
  if (!v.trim() || !v.includes("\\")) {
    // Before a path takes shape, folders seen before that hold these letters.
    const q = v.trim().toLowerCase();
    return $("hints").replaceChildren(
      ...(q ? prefs.trail.filter((p) => title(p).toLowerCase().includes(q)).slice(0, 8) : []).map((p) => {
        const b = button(real(p) ? p : title(p), "", () => {});
        b.dataset.whole = p;
        b.onpointerdown = (e) => (e.preventDefault(), $("path").blur(), pane().go(p));
        return b;
      }),
    );
  }
  if (cutAt < 2) return $("hints").replaceChildren();
  const l = await invoke<Listing>("list", { path: v.slice(0, cutAt + 1) }).catch(() => null);
  if (n !== hintSeq || $("path").hidden) return;
  const start = v.slice(cutAt + 1).toLowerCase();
  const names = l ? l.names.filter((x, i) => l.flags[i] & DIR && x.toLowerCase().startsWith(start)).sort(collator.compare).slice(0, 9) : [];
  $("hints").replaceChildren(
    ...names.map((x) => {
      const b = button(x, "", () => {});
      b.onpointerdown = (e) => (e.preventDefault(), $("path").blur(), pane().go(join(l!.path, x)));
      return b;
    }),
  );
};
function hint(d: number) {
  const all = [...$("hints").children];
  if (!all.length) return;
  const i = all.findIndex((b) => b.classList.contains("on"));
  const k = (i + d + all.length + (i < 0 && d < 0 ? 1 : 0)) % all.length;
  all.forEach((b, n) => b.classList.toggle("on", n === k));
  const f = $<HTMLInputElement>("path");
  f.value = (all[k] as HTMLElement).dataset.whole ?? f.value.slice(0, f.value.lastIndexOf("\\") + 1) + all[k].textContent;
}
$("path").onkeydown = (e) => {
  e.stopPropagation();
  const i = $<HTMLInputElement>("path");
  if (e.key === "Escape") i.blur(), pane().scroll.focus();
  if (e.key === "ArrowDown" || e.key === "ArrowUp") e.preventDefault(), hint(e.key === "ArrowDown" ? 1 : -1);
  if (e.key === "Tab") {
    e.preventDefault();
    hint(1);
    if ($("hints").children.length) (i.value += "\\"), i.dispatchEvent(new Event("input"));
  }
  if (e.key === "Enter") {
    const v = i.value.trim();
    i.blur();
    pane().scroll.focus();
    if (/^(cmd|powershell|wt|terminal)$/i.test(v)) call("terminal", { dir: pane().path });
    else if (ssh.address(v)) pane().go(ssh.address(v)!);
    else if (/^[a-z][a-z+.-]{2,}:/i.test(v)) call("open_path", { path: v, verb: "" });
    else if (v) goTo(v);
  }
};
/** What was typed or pasted: a folder is shown, a file is opened, as in File Explorer. */
async function goTo(v: string) {
  const is = await invoke<[string, boolean, number, number] | null>("what_is", { path: v }).catch(() => null);
  if (!is || is[1]) return pane().go(v);
  const [path, , size_, time] = is;
  await showIn(pane(), path);
  open({ name: base(path), path, size: size_, time, flags: 0, dir: false });
}
/** Several folders at once: the first here, the others in tabs beside it. */
function openAll(items: Item[]) {
  const dirs = items.filter((i) => i.dir);
  if (dirs.length < 2) return items.forEach((i) => open(i));
  items.filter((i) => !i.dir).forEach((i) => open(i));
  if (far(pane().path)) return open(dirs[0]);
  dirs.slice(1).reverse().forEach((i) => newTab(i.path, false));
  return open(dirs[0]);
}
$("address").onclick = (e) => (e.target as HTMLElement).closest("button") || editPath();

let findTimer = 0;
$("query").oninput = () => {
  const p = pane();
  p.query = $<HTMLInputElement>("query").value;
  if (!real(p.path)) p.everywhere = true;
  clearTimeout(findTimer);
  findTimer = setTimeout(() => p.search(), p.inside ? 220 : 25);
};
$("query").onkeydown = (e) => {
  e.stopPropagation();
  const p = pane();
  const done = () => p.scroll.focus();
  if (e.key === "Escape") ($<HTMLInputElement>("query").value = p.query = ""), p.search(), done();
  if (e.key === "ArrowDown") e.preventDefault(), done();
  if (e.key === "Enter") done(), open(p.view[p.cur]);
};
$("scope").onclick = () => ((pane().everywhere = !pane().everywhere), pane().search());
$("inside").onclick = () => {
  const p = pane();
  p.inside = !p.inside;
  chrome();
  if (p.query) p.search();
  $("query").focus();
};
function findInside() {
  pane().inside = true;
  if (!real(pane().path)) pane().everywhere = true;
  chrome();
  focusFind();
  if (pane().query) pane().search();
}
getCurrentWindow().listen<Dug>("grep", ({ payload }) => tabs.forEach((t) => t.panes.forEach((p) => p.came(payload))));
const focusFind = () => ($("query").focus(), $<HTMLInputElement>("query").select());
// While drives are still being read, keep open searches up to date.
setInterval(() => {
  const p = pane();
  // Selection and scroll position stay as they are.
  if (p.found?.indexing && p.finding && (p.found.live || Date.now() % 1600 < 400)) p.search(true);
}, 400);

/* Keyboard */

const goUp = () => {
  const to = real(pane().path) ? parent(pane().path) : above(pane().path);
  if (to) pane().go(to, "new", title(pane().path));
};
const goBack = () => {
  const p = pane();
  if (p.finding) return (p.query = ""), p.search();
  if (p.back.length) p.go(p.back.at(-1)!, "back");
};
const goFwd = () => pane().fwd.length && pane().go(pane().fwd.at(-1)!, "fwd");
const move = (x: number, y: number) => (e: KeyboardEvent) => pane().step(x, y, e);
/** F5 and the button. Reads again even if nothing seems to have changed. */
async function again() {
  const b = $("b-again");
  b.classList.remove("turned");
  void b.offsetWidth;
  b.classList.add("turned");
  const p = pane();
  if (!p.finding) p.all = [...p.all, {} as Item];
  await p.refresh();
  loadPlaces();
}
const flipPane = () => tab.panes.length > 1 && (activate(tab.panes[1 - tab.active]), pane().scroll.focus());

const KEYS: Record<string, ((e: KeyboardEvent) => unknown) | undefined> = {
  arrowup: move(0, -1), arrowdown: move(0, 1), "shift+arrowup": move(0, -1), "shift+arrowdown": move(0, 1),
  arrowleft: (e) => pane().v.grid && pane().step(-1, 0, e), arrowright: (e) => pane().v.grid && pane().step(1, 0, e),
  "shift+arrowleft": (e) => pane().v.grid && pane().step(-1, 0, e), "shift+arrowright": (e) => pane().v.grid && pane().step(1, 0, e),
  pageup: move(0, -2), pagedown: move(0, 2), "shift+pageup": move(0, -2), "shift+pagedown": move(0, 2),
  "ctrl+arrowup": move(0, -1), "ctrl+arrowdown": move(0, 1), "ctrl+shift+arrowup": move(0, -1), "ctrl+shift+arrowdown": move(0, 1),
  "ctrl+arrowleft": (e) => pane().v.grid && pane().step(-1, 0, e), "ctrl+arrowright": (e) => pane().v.grid && pane().step(1, 0, e),
  "ctrl+shift+arrowleft": (e) => pane().v.grid && pane().step(-1, 0, e), "ctrl+shift+arrowright": (e) => pane().v.grid && pane().step(1, 0, e),
  "ctrl+pageup": move(0, -2), "ctrl+pagedown": move(0, 2), "ctrl+home": () => pane().pass(0), "ctrl+end": () => pane().pass(pane().view.length - 1),
  "ctrl+ ": () => pane().cur >= 0 && pane().pick(pane().cur, { ctrlKey: true }),
  "ctrl+shift+e": () => {
    const [to, low] = [pane().path, pane().path.toLowerCase()];
    const root = roots().filter((p) => low.startsWith(p.toLowerCase())).sort((a, b) => b.length - a.length)[0];
    if (root && real(to)) unfoldTo(root, to), drawSide(true);
  },
  home: (e) => pane().pick(0, e), end: (e) => pane().pick(pane().view.length - 1, e),
  "shift+home": (e) => pane().pick(0, e), "shift+end": (e) => pane().pick(pane().view.length - 1, e),
  enter: () => openAll(pane().selected),
  "ctrl+enter": () => pane().selected.filter((i) => i.dir).forEach((i) => newTab(i.path)),
  "alt+enter": () => real(pane().path) && call("properties", { paths: pane().selected.length ? pane().selected.map((i) => i.path) : [pane().path] }),
  " ": quickLook,
  backspace: goBack, "alt+arrowleft": goBack, "alt+arrowright": goFwd, "alt+arrowup": goUp,
  f5: () => again(), "ctrl+r": () => again(),
  f2: rename, f3: focusFind, "ctrl+f": focusFind, "ctrl+e": focusFind, "ctrl+shift+f": findInside,
  "ctrl+b": () => pane().selected.length && !far(pane().path) && keep(pane().selected.map((i) => i.path)),
  f4: editPath, "alt+d": editPath, "ctrl+l": editPath,
  f6: flipPane, tab: flipPane, f11: async () => {
    const on = !(await win.isFullscreen());
    await win.setFullscreen(on);
    document.body.classList.toggle("whole", on);
  },
  delete: (e) => e.repeat || remove(false), "ctrl+d": () => remove(false), "shift+delete": (e) => e.repeat || remove(true),
  "ctrl+c": () => clip(false), "ctrl+x": () => clip(true), "ctrl+v": () => paste(), "ctrl+insert": () => clip(false), "shift+insert": () => paste(),
  "ctrl+z": () => undo(), "ctrl+y": redo, "ctrl+shift+z": redo, "ctrl+k": palette, "ctrl+shift+p": palette, "ctrl+a": () => pane().choose(pane().view.map((i) => i.path)), "ctrl+shift+i": () => invert(pane()),
  "alt+shift+arrowup": () => pane().grow(0, -1), "alt+shift+arrowdown": () => pane().grow(0, 1), "alt+shift+arrowleft": () => pane().grow(-1, 0), "alt+shift+arrowright": () => pane().grow(1, 0),
  "ctrl+shift+n": () => make(true), "ctrl+shift+c": () => copyPath(pane().selected.length ? pane().selected.map((i) => i.path) : [pane().path]),
  "ctrl+t": () => newTab(), "ctrl+w": () => closeTab(tab), "ctrl+n": () => call("window_new", { path: pane().path }),
  "ctrl+shift+t": () => closed.length && newTab(closed.pop()!),
  "ctrl+tab": () => cycle(1), "ctrl+shift+tab": () => cycle(-1),
  "ctrl+h": toggleHidden, "ctrl+\\": split, "ctrl+`": toggleTerm, "alt+p": () => togglePreview(), "ctrl+i": () => askAi(), "ctrl+,": () => call("show_copier", { settings: true }),
  "shift+f10": () => keyMenu(), contextmenu: () => keyMenu(),
  escape: () => (pane().finding ? goBack() : pane().choose([])),
};
for (let n = 1; n <= 9; n++) KEYS[`ctrl+${n}`] = () => (n === 9 ? tabs.at(-1) : tabs[n - 1]) && showTab((n === 9 ? tabs.at(-1) : tabs[n - 1])!);
// Ctrl+Shift+number, whatever the layout puts on the shifted key.
const VIEW_KEYS: Record<string, number> = { Digit1: 0, Digit2: 1, Digit3: 2, Digit4: 3, Digit5: 4, Digit6: 5, Digit7: 6, Digit8: 7 };
function keyMenu() {
  const r = (pane().scroll.querySelector(".cur") ?? pane().scroll).getBoundingClientRect();
  itemMenu(pane(), r.left + 60, r.top + 24);
}
/** Loaded when first wanted, so opening Glide stays quick. */
const askAi = async (on?: boolean) => (await import("./ai")).toggle(on);
$("b-ask").onclick = () => askAi();
function togglePreview() {
  prefs.preview = !prefs.preview;
  save();
  chrome();
}
document.addEventListener("keydown", (e) => {
  if (e.ctrlKey && e.shiftKey && e.code in VIEW_KEYS) return e.preventDefault(), pane().setView(VIEWS[VIEW_KEYS[e.code]][1]);
  if (e.metaKey || (e.altKey && (e.key === "F4" || e.key === " "))) return; // Windows handles these
  const k = (e.ctrlKey ? "ctrl+" : "") + (e.altKey ? "alt+" : "") + (e.shiftKey ? "shift+" : "") + e.key.toLowerCase();
  const on = e.target as HTMLElement;
  if (on.closest("input")) return;
  if (on.closest("button") && (k === "enter" || k === " ")) return;
  const f = KEYS[k];
  if (f) {
    e.preventDefault();
    return f(e);
  }
  if (e.ctrlKey || /^f\d+$/i.test(e.key)) return e.preventDefault();
  if (e.key.length === 1 && !e.altKey) pane().type(e.key);
});

/* Dropping */

let over: Element | null = null;
let hoverTimer = 0;
getCurrentWebview().onDragDropEvent(async ({ payload: p }) => {
  const mark = (t: Element | null) => {
    if (t === over) return;
    over?.classList.remove("over");
    over = t;
    over?.classList.add("over");
    clearTimeout(hoverTimer);
    // Hovering a tab opens it, as in a browser.
    if (t?.classList.contains("tab")) {
      const i = [...$("tabs").children].indexOf(t);
      hoverTimer = setTimeout(() => tabs[i] && tabs[i] !== tab && showTab(tabs[i]), 550);
    }
  };
  if (p.type === "leave") return mark(null), hoverShelf(false), says(null);
  if (p.type !== "drop") hoverShelf(true);
  const under = document.elementFromPoint(p.position.x / devicePixelRatio, p.position.y / devicePixelRatio);
  const onShelf = !!under?.closest("#shelf");
  if (onShelf) {
    mark($("shelf"));
    says(null);
    if (p.type !== "drop") return;
    mark(null);
    hoverShelf(false);
    return keep(p.paths);
  }
  if (p.type === "drop") hoverShelf(false);
  const t = under?.closest<HTMLElement>("[data-drop]") ?? null;
  const inPane = tabs.length ? tab.panes.find((x) => x.root.contains(under)) : undefined;
  const dest = t?.dataset.drop ?? (inPane && takes(inPane.path));
  if (p.type === "enter") dragged = p.paths;
  if (p.type !== "drop") {
    mark(dest && (real(dest) || dest === BIN || dest === PINS || isSsh(dest) || isDev(dest)) ? (t ?? inPane?.root ?? null) : null);
    return says(dest, p.position);
  }
  mark(null);
  const right = wasRight;
  says(null);
  const paths = p.paths.filter((x) => x !== dest);
  if (dest && isSsh(dest) && paths.length) return ssh.send(paths, dest);
  if (dest && isDev(dest) && paths.length) return device.send(paths, inPane ?? pane(), dest);
  if (dest === PINS) {
    const dirs = await Promise.all(paths.map((p_) => invoke<[string, boolean] | null>("what_is", { path: p_ })));
    const add = dirs.filter((d) => d?.[1]).map((d) => d![0]).filter((d) => !prefs.pins.includes(d));
    return add.length ? ((prefs.pins = [...prefs.pins, ...add]), save(), drawSide(true)) : toast("Only folders can be pinned");
  }
  if (dest === BIN && paths.length) return binPaths(paths);
  if (!dest || !real(dest) || !paths.length) return;
  const how = await dropHow(paths[0], dest);
  // Dropping something back where it came from does nothing.
  const back = paths.every((x) => parent(x).toLowerCase() === dest.toLowerCase());
  if (right) {
    const usual = (w: string) => (w === how ? { on: true } : undefined);
    return menu(p.position.x / devicePixelRatio, p.position.y / devicePixelRatio, [
      ["Copy here", "", () => transfer(paths, dest, false), false, usual("copy")],
      ["Move here", "", () => transfer(paths, dest, true), back, usual("move")],
      ["Create shortcuts here", "", () => call("make_shortcut", { paths, dest }).then(() => afterJob()), false, usual("link")],
      null,
      ["Cancel", "", () => {}],
    ]);
  }
  if (how === "link") return call("make_shortcut", { paths, dest }).then(() => afterJob());
  if (how === "move" && back) return;
  transfer(paths, dest, how === "move");
});
type How = "copy" | "move" | "link" | "none";
async function dropHow(from: string, dest: string): Promise<How> {
  const [ctrl, shift, alt, right] = await invoke<boolean[]>("modifiers");
  wasRight = right;
  if (alt || (ctrl && shift)) return "link";
  return shift || (!ctrl && (await invoke<boolean>("same_drive", { a: from, b: dest }))) ? "move" : "copy";
}
let dragged: string[] = [];
/** Dragged with the right button. */
let wasRight = false;
let saying = 0;
let said = "";
/** Says beside the pointer what letting go would do. */
async function says(dest: string | null | undefined, at?: { x: number; y: number }) {
  const n = ++saying;
  let how: How = "none";
  if (dest === BIN) how = "move";
  else if (dest === PINS) how = "link";
  else if (dest && (isSsh(dest) || isDev(dest))) how = "copy";
  else if (dest && real(dest) && dragged.length) how = await dropHow(dragged[0], dest);
  if (n !== saying) return;
  if (how !== said) invoke("drag_says", { what: dest === null ? "" : (said = how) });
  if (dest === null) said = "", dragged = [], (wasRight = false);
  let tip = document.getElementById("drop-tip");
  if (!at || how === "none" || !dest) return void tip?.remove();
  if (!tip) (tip = el("div", "")), (tip.id = "drop-tip"), document.body.append(tip);
  tip.textContent = dest === BIN ? "Move to the Recycle Bin" : dest === PINS ? "Pin to the sidebar" : `${how === "move" ? "Move" : how === "link" ? "Create shortcut in" : "Copy"} ${how === "link" ? "" : "to "}${title(dest)}`;
  tip.style.translate = `${Math.min(at.x / devicePixelRatio + 18, innerWidth - tip.offsetWidth - 8)}px ${Math.min(at.y / devicePixelRatio + 22, innerHeight - 34)}px`;
}
/** Files from anywhere, dropped on the Recycle Bin. */
async function binPaths(paths: string[]) {
  const set = new Set(paths.map((x) => x.toLowerCase()));
  release($("preview"));
  every((x) => x.drop(set));
  const id = await call<number>("delete", { paths, permanent: false }).catch(() => 0);
  if (!id || seen.has(id)) return afterJob(set);
  leaving.set(id, set);
}

/* Transfers */

const cards = new Map<number, Card>();
const seen = new Set<number>();
let ready = false;

async function oops(j: Job) {
  const f = await invoke<Failure[]>("failures", { id: j.id });
  const box = el("article", "oops");
  const close = () => box.remove();
  const head = j.fatal ?? `${num.format(j.failed)} not ${DONE[j.op]}`;
  const row = el("div", "row");
  row.style.flexWrap = "wrap";
  const paths = f.map((x) => x[0]);
  if (j.retryable) row.append(button("Retry", "btn", () => (close(), seen.delete(j.id), call("act", { id: j.id, action: "retry" }))));
  if (j.op === "recycle" && f.some((x) => x[1].startsWith("Can't go")))
    row.append(button("Delete permanently", "btn danger", async () => {
      const big = f.filter((x) => x[1].startsWith("Can't go")).map((x) => x[0]);
      if (await confirm(`Delete ${big.length === 1 ? base(big[0]) : nItems(big.length)} permanently?`, "This can't be undone.", "Delete", true)) close(), call("delete", { paths: big, permanent: true });
    }));
  if ((j.op === "recycle" || j.op === "delete") && f.some((x) => x[1] === "Access denied"))
    row.append(button("Try as administrator", "btn", () => (close(), call("elevated", { kind: j.op === "delete" ? "erase" : "delete", paths, dest: "", name: "" }).finally(() => afterJob()))));
  row.append(button("Dismiss", "btn", close));
  box.append(el("strong", "", head), failureList(f, j.failed), row);
  $("dock").append(box);
}

function onJobs(u: Update) {
  syncCards(cards, $("dock"), u.jobs);
  for (const j of u.jobs) {
    if (isLive(j) || seen.has(j.id)) continue;
    seen.add(j.id);
    if (!ready) continue;
    const far = j.dest.startsWith("/");
    if (far) every((p) => isSsh(p.path) && renaming?.pane !== p && p.refresh());
    tabs.forEach((t) => t.panes.forEach((p) => (p.path === BIN || p.path === j.dest || (p.loose && (p.path.startsWith(CMP) ? /^(sync of|Undo)/.test(j.title) : j.op !== "copy"))) && !p.finding && p.refresh()));
    checkShelf();
    if (hasTags()) refreshTags();
    const was = leaving.get(j.id);
    leaving.delete(j.id);
    if (j.op !== "copy" && j.op !== "archive") afterJob(was);
    // What was pasted or unpacked here is selected, so it is easy to find.
    const here = pane();
    if (j.op !== "delete" && j.op !== "recycle" && j.title !== "Undo" && j.state === "done" && here.path === j.dest && !here.finding && document.hasFocus())
      invoke<string[]>("made", { id: j.id }).then((l) => {
        if (!l.length || pane() !== here || here.path !== j.dest || renaming) return;
        here.wanted = new Set(l.map((x) => x.toLowerCase()));
        here.refresh();
      });
    loadPlaces();
    if (j.failed) gone.clear();
    if (j.failed || j.fatal) oops(j);
    else if (j.state === "done" && j.doneFiles && j.title !== "Undo" && !j.dest.includes("\\Glide servers\\")) {
      const n = toFolder(j) || j.op === "delete" ? nFiles(j.doneFiles) : j.title;
      const t = j.op === "archive" ? `${j.title.replace(/^sync of/, "Sync of")} finished` : `${n} ${DONE[j.op]}${j.verify && toFolder(j) && j.checkedBytes >= j.totalBytes ? " and checked" : ""}${j.seconds > 0.6 ? ` in ${span(j.seconds)}` : ""}`;
      toast(t, j.step && !far ? ["Undo", () => undo(j.step)] : undefined);
    }
  }
}

/* Start */

const win = getCurrentWindow();
$("min").onclick = () => win.minimize();
$("max").onclick = () => win.toggleMaximize();
$("close").onclick = () => win.close();
$("tab-new").onclick = () => newTab();
$("back").onclick = goBack;
$("fwd").onclick = goFwd;
$("up").onclick = goUp;
$("b-again").onclick = () => again();
$("b-undo").onclick = () => undo();
$("b-redo").onclick = () => redo();
$("b-new").onclick = () => {
  const r = $("b-new").getBoundingClientRect();
  const list = askWindows({ path: pane().path, selected: [] } as unknown as Pane);
  asked = null;
  newEntries(list).then((l) => menu(r.left, r.bottom + 4, l, closeWindows));
};
$("b-cut").onclick = () => clip(true);
$("b-copy").onclick = () => clip(false);
$("b-paste").onclick = () => paste();
/** The clipboard window pastes here: into the box being typed in, or else into the open folder. */
getCurrentWindow().listen<{ files: boolean; text: string }>("paste", ({ payload: c }) => {
  const a = document.activeElement;
  if (a instanceof HTMLTextAreaElement || (a instanceof HTMLInputElement && a.type !== "checkbox")) {
    if (c.text) return void document.execCommand("insertText", false, c.text);
  }
  if (document.querySelector(".veil")) return;
  if (!real(takes(pane().path))) return toast("Open a folder first, then paste");
  pane().scroll.focus();
  paste();
});
$("b-clips").onclick = () => call("clip_show");
$("b-rename").onclick = rename;
$("b-delete").onclick = () => remove(false);
$("b-split").onclick = split;
$("b-term").onclick = toggleTerm;
startTerm();
$("b-preview").onclick = togglePreview;
$("b-view").onclick = () => {
  const r = $("b-view").getBoundingClientRect();
  menu(r.right - 240, r.bottom + 4, viewMenu(pane()));
};
$("b-gear").onclick = () => call("show_copier", { settings: true });
document.addEventListener("contextmenu", (e) => (e.target as HTMLElement).closest("input") || e.preventDefault());
document.addEventListener("mouseup", (e) => (e.button === 3 ? goBack() : e.button === 4 && goFwd()));

/** When each folder was last read because of a change, and whether that is due again. */
const changes = new Map<string, { at: number; due: boolean }>();
getCurrentWindow().listen<string>("changed", ({ payload: d }) => {
  if (hasTags()) refreshTags();
  if (kids.has(d.toLowerCase())) readKids(d);
  const c = changes.get(d) ?? { at: 0, due: false };
  changes.set(d, c);
  if (c.due) return;
  c.due = true;
  // At once, and while changes keep coming about once a second. It never waits for them to end.
  setTimeout(async () => {
    c.due = false;
    const t = performance.now();
    await Promise.all(tabs.flatMap((t) => t.panes).filter((p) => (p.path === d || libFolders(p.path).includes(d)) && !p.finding && renaming?.pane !== p).map((p) => p.refresh()));
    // A folder that takes long to read is read less often.
    c.at = performance.now() + Math.min(8000, (performance.now() - t) * 4);
  }, Math.max(30, c.at + 700 - performance.now()));
});
let tagTimer = 0;
/** A rename elsewhere keeps its tag; the list is redrawn only if something changed. */
function refreshTags() {
  clearTimeout(tagTimer);
  tagTimer = setTimeout(async () => {
    if (!(await loadTags())) return;
    tabs.forEach((t) => t.panes.forEach((p) => (p.path.startsWith(TAG) ? p.refresh() : p.draw(true))));
    drawSide();
  }, 120);
}
listen("tags", refreshTags);
listen<Update>("jobs", (e) => onJobs(e.payload));
unfinished($("dock"));
let settings: Settings | null = null;
const setLook = (c: Partial<Settings>) => settings && call("save_settings", { settings: { ...settings, ...c } });
listen<Settings>("settings", (e) => useLook((settings = e.payload)));
const takeOpen = async () => {
  const p = await invoke<string[]>("take_open");
  const plain = (s: string) => s.toLowerCase().replace(/\\+$/, "");
  for (const x of p) {
    // A folder that is open already is shown again, not opened twice.
    const t = tabs.find((t) => !t.panes[t.active].finding && plain(t.panes[t.active].path) === plain(x));
    if (t) showTab(t), await pane().refresh();
    else await newTab(x);
  }
  return p.length;
};
/** Two frames: the first is drawn with the new folder, the second shows it. */
const drawn = () => new Promise((ok) => requestAnimationFrame(() => requestAnimationFrame(ok)));
const within = (ms: number, p: Promise<unknown>) => Promise.race([p, new Promise((ok) => setTimeout(ok, ms))]);
/** One after the other: a folder has to be open before something in it is selected. */
let asking: Promise<unknown> = Promise.resolve();
const inTurn = (f: () => Promise<unknown>) => (asking = asking.then(f).catch(() => {}));
if (mainWindow)
  listen("open", async () => {
    // At the start the page asks by itself.
    if (ready) await within(260, inTurn(async () => (await takeOpen(), await takeReveal())));
    await within(120, drawn());
    invoke("files_ready");
  });
/** Programs name several files one by one. They end up selected together. */
let pointed = { dir: "", at: 0, items: new Set<string>() };
/** Another program asks to show files. */
const takeReveal = async () => {
  const l = await invoke<string[]>("take_reveal");
  if (!l.length) return;
  const dirs = new Map<string, Set<string>>();
  for (const f of l) dirs.set(parent(f), (dirs.get(parent(f)) ?? new Set()).add(f.toLowerCase()));
  for (const [dir, w] of dirs) {
    const d = dir.toLowerCase();
    const now = performance.now();
    if (pointed.dir === d && now - pointed.at < 1500) pointed.items.forEach((x) => w.add(x));
    pointed = { dir: d, at: now, items: w };
    const has = (t: Tab) => t.panes.some((p) => p.path.toLowerCase() === d);
    const t = has(tab) ? tab : tabs.findLast(has);
    if (t && t !== tab) showTab(t);
    if (!t) await newTab(dir);
    const p = tab.panes.find((x) => x.path.toLowerCase() === d);
    if (!p) continue;
    activate(p);
    await p.point(w);
    p.scroll.focus();
  }
  win.setFocus();
};
if (mainWindow) listen("reveal", () => ready && inTurn(takeReveal));
addEventListener("servers", () => drawSide(true));
addEventListener("side", () => drawSide(true));
$("keep-search").onclick = () => saveSearch(pane());
addEventListener("paste-here", () => paste());
addEventListener("focus", () => {
  if (!ready) return;
  ssh.edited();
  loadPlaces();
  // Some drives send no news of changes, network ones above all.
  if (!renaming && !document.querySelector(".veil, .menu")) tab.panes.forEach((p) => real(p.path) && !p.finding && p.refresh());
});
new ResizeObserver(() => ready && chrome()).observe($("address"));

(async () => {
  const [first, set] = await invoke<[Update, Settings]>("load");
  useLook((settings = set));
  await Promise.all([loadPlaces(), loadTags()]);
  drawShelf();
  checkShelf();
  resumeShare();
  tabs = [];
  const saved = mainWindow ? prefs.tabs.filter((t: string[]) => t.length) : [];
  const at = prefs.tab;
  // The tab in view comes first. The others, and drives that don't answer, must not hold up the window.
  tabs = saved.map((l: string[], i: number) => ({ active: 0, pinned: i < prefs.held, panes: l.map((path) => Object.assign(new Pane(), { path })) }));
  const fetchTab = (t: Tab) => Promise.all(t.panes.map((p) => p.go(p.path, "stay")));
  const first_ = async () => {
    if (await takeOpen()) return;
    if (!tabs.length) return newTab();
    showTab(tabs[Math.min(at, tabs.length - 1)]);
    await fetchTab(tab);
  };
  await within(1500, first_());
  onJobs(first);
  ready = true;
  await win.show();
  await win.setFocus();
  pane().scroll.focus();
  // What was asked for while the page was still starting.
  if (mainWindow) await inTurn(async () => (await takeOpen(), await takeReveal()));
  if (prefs.ask && mainWindow) askAi(true);
  loadDevices();
  if (prefs.libs) loadLibraries();
  for (const t of [...tabs]) if (t !== tab) await fetchTab(t);
  chrome();
})();
