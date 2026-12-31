/** Tools around the file list: archives, comparing, cleaning up, the disk map,
 *  tags, the shelf, sorting rules, PDF, video and text from pictures. */
import { invoke } from "@tauri-apps/api/core";
import { pick as choose } from "./picker";
import { $, base, button, call, choice, el, items as nItems, num, size, span, toast } from "./jobs";
import { lockedFile, passwordForm } from "./lock";
import { ext, isFilm } from "./view";
import { ask, confirm, dialog, found, join, menu, newTab, pane, parent, picture, prefs, real, save, title, transfer, undo, type Entry, type Item, type Pane, gone } from "./files";
import { lost } from "./past";
import { GREW, grew, grewBanner } from "./spaces";
import { above as sshAbove, connect as connectServer, called as sshName, isSsh } from "./ssh";
import { changes, GIT, MADE, madeBanner } from "./git";
import { above as devAbove, called as devName, isDev } from "./device";

export const ZIP = "glide:zip|";
export const CMP = "glide:cmp|";
export const EMPTY = "glide:empty|";
export const TEMP = "glide:temp";
export const MAP = "glide:map|";
export const TAG = "glide:tag|";
export const SIM = "glide:sim|";
type Listed = Parameters<typeof found>[0];

export const isZip = (p: string) => p.startsWith(ZIP);
/** Archive and the path inside it. */
const within = (p: string) => p.slice(ZIP.length).split("|") as [string, string];
/** Lists whose items come from many folders. */
export const isReport = (p: string) => p === TEMP || [CMP, EMPTY, TAG, SIM, GIT, MADE, GREW].some((x) => p.startsWith(x));

export function special(p: string): string | null {
  if (isZip(p)) return base(within(p)[1] || within(p)[0]);
  if (isSsh(p)) return sshName(p);
  if (isDev(p)) return devName(p);
  if (p.startsWith(CMP)) return sides(p).map(title).join(" and ");
  if (p.startsWith(EMPTY)) return `Empty folders in ${title(p.slice(EMPTY.length))}`;
  if (p === TEMP) return "Temporary files";
  if (p.startsWith(GIT)) return `Changes in ${title(p.slice(GIT.length))}`;
  if (p.startsWith(GREW)) return `What grew on ${title(p.slice(GREW.length))}`;
  if (p.startsWith(MADE)) return `Build folders in ${title(p.slice(MADE.length))}`;
  if (p.startsWith(SIM)) return `Similar photos in ${title(p.slice(SIM.length))}`;
  if (p.startsWith(MAP)) return `Disk map of ${title(p.slice(MAP.length))}`;
  if (p.startsWith(TAG)) return `Tagged ${colourName(p.slice(TAG.length)).toLowerCase()}`;
  return null;
}
/** The place one step up, for places that aren't plain folders. */
export function above(p: string): string | null {
  if (isSsh(p)) return sshAbove(p);
  if (isDev(p)) return devAbove(p);
  if (isZip(p)) {
    const [zip, inner] = within(p);
    return inner ? `${ZIP}${zip}|${inner.includes("\\") ? inner.slice(0, inner.lastIndexOf("\\")) : ""}` : parent(zip);
  }
  if (p.startsWith(MAP)) {
    const up = parent(p.slice(MAP.length));
    return real(up) ? MAP + up : null;
  }
  return null;
}

export async function load(path: string, p: Pane, stay: boolean): Promise<Item[] | null> {
  if (isZip(path)) return inside(path);
  if (path.startsWith(EMPTY)) return found(await invoke<Listed>("empty_folders", { scope: path.slice(EMPTY.length) }));
  if (path.startsWith(SIM)) return stay && p.all.length ? p.all.filter((i) => !gone.has(i.path)) : alike(path.slice(SIM.length));
  if (path.startsWith(GREW)) return grew(path.slice(GREW.length));
  if (path.startsWith(GIT)) return changes(path.slice(GIT.length));
  if (path.startsWith(MADE)) return stay && p.all.length ? p.all.filter((i) => !gone.has(i.path)) : found(await invoke<Listed>("build_folders", { scope: path.slice(MADE.length) }));
  if (path === TEMP) return found(await invoke<Listed>("temp_files"));
  if (path.startsWith(TAG)) return found(await invoke<Listed>("tagged", { colour: path.slice(TAG.length) }));
  if (path.startsWith(CMP)) return stay && compared.has(p) ? p.all : compare(path, p);
  if (path.startsWith(MAP)) return [];
  return null;
}
export const waitingFor = (p: string) => (isSsh(p) ? "Connecting" : p.startsWith(CMP) ? "Comparing the folders" : p.startsWith(SIM) ? "Looking at the photos" : p.startsWith(MADE) ? "Looking for build folders" : p === TEMP ? "Looking through temporary files" : p.startsWith(EMPTY) ? "Looking for empty folders" : "");
export function nothing(p: string): [string, string] | null {
  if (isDev(p)) return ["Nothing in here", devAbove(p) ? "" : "If this is a phone, unlock it and choose file transfer in its USB message. Its storage then shows here by itself"];
  if (isZip(p) || isSsh(p)) return ["Nothing in here", ""];
  if (p.startsWith(CMP)) return ["Both folders are the same", ""];
  if (p.startsWith(EMPTY)) return ["No empty folders here", "Program folders and hidden folders are left out"];
  if (p.startsWith(SIM)) return ["No photos here look alike", "Copies in other sizes, copies sent by messengers and photos taken in a row are found"];
  if (p.startsWith(GREW)) return ["No folder grew much", "Folders that gained 10 MB or more are listed"];
  if (p.startsWith(GIT)) return ["Nothing has changed", "Everything here is in the last commit"];
  if (p.startsWith(MADE)) return ["No build folders here", "node_modules, target, dist and the like are listed when their project can make them again"];
  if (p === TEMP) return ["Nothing to clean up", "Only files untouched for two days are listed"];
  if (p.startsWith(TAG)) return ["No files with this tag", "Right-click a file and choose Tag"];
  return null;
}

/** Photos that look alike, the best of each group first. */
async function alike(scope: string): Promise<Item[]> {
  const l = await invoke<[boolean, { path: string; size: number; time: number; w: number; h: number }[]][]>("similar", { scope });
  return l.flatMap(([row, g], n) => g.map((i, k) => ({ name: base(i.path), path: i.path, size: i.size, time: i.time, flags: 0, dir: false, set: `${row ? "Taken in a row" : "The same photo"}: ${base(g[0].path)}${n % 2 ? "\u200b" : ""}`, note: `${i.w} × ${i.h}, ${size(i.size)}`, best: !k })));
}

/* Passwords */

/** Like `call`, but asks for the password when a file turns out to be protected. */
export async function unlocked<T>(cmd: string, args: Record<string, unknown>): Promise<T> {
  for (;;) {
    try {
      return await invoke<T>(cmd, args);
    } catch (e) {
      const path = lockedFile(e);
      if (!path) throw (toast(String(e)), e);
      if (!(await passwordFor(path))) throw "This file needs its password";
    }
  }
}
const passwordFor = (path: string) =>
  dialog<true>((box, done) => {
    const f = passwordForm(path, () => done(true), () => done(null));
    box.append(f.box);
    return f.field;
  });
/** A new password, typed twice. */
const newPassword = (head: string, body: string, yes: string) =>
  dialog<string>((box, done) => {
    const field = (label: string) => {
      const l = el("label", "", label);
      const i = el("input") as HTMLInputElement;
      i.type = "password";
      i.autocomplete = "new-password";
      l.append(i);
      return [l, i] as const;
    };
    const [l1, a] = field("Password");
    const [l2, b] = field("Password again");
    const note = el("p", "dim", "There is no way to open it if you forget the password.");
    note.setAttribute("role", "status");
    const ok = button(yes, "btn primary", () => {
      if (!a.value) return a.focus();
      if (a.value !== b.value) return (note.textContent = "The two passwords are not the same"), note.classList.add("bad"), b.select();
      done(a.value);
    });
    b.onkeydown = a.onkeydown = (e) => void (e.key === "Enter" && (e.target === a && !b.value ? b.focus() : ok.click()));
    const row = el("div", "row");
    row.append(button("Cancel", "btn", () => done(null)), ok);
    box.append(el("h2", "cut", head), el("p", "", body), l1, l2, note, row);
    return a;
  });
export async function zipWithPassword(list: Item[]) {
  const password = await newPassword("ZIP with a password", "The contents are encrypted with AES-256. File names stay visible. Windows Explorer can't open this kind, but Glide, 7-Zip and WinRAR can.", "Make ZIP");
  if (password) call("zip_locked", { paths: list.map((i) => i.path), password });
}
export async function protectPdf(i: Item) {
  if (await call<boolean>("is_locked", { path: i.path })) return toast("This PDF already has a password");
  const password = await newPassword(i.name, "Makes a copy that asks for this password. The original stays as it is.", "Make protected copy");
  if (password) shown(await call<string>("pdf_protect", { path: i.path, password }), i);
}
export const canLock = (i: Item) => isPdf(i) || /^(docx|docm|xlsx|xlsm|xlsb|pptx|pptm|zip|7z|rar)$/.test(ext(i.name));
export async function openCopy(i: Item) {
  if (/^(zip|7z|rar)$/.test(ext(i.name))) {
    if (await call<boolean>("pack_locked", { path: i.path })) return unlocked("pack_unlocked", { path: i.path });
    return toast("This archive has no password");
  }
  if (!(await call<boolean>("is_locked", { path: i.path }))) return toast("This file has no password");
  shown(await unlocked<string>("without_password", { path: i.path }), i);
}
function shown(name: string, i: Item) {
  toast(`${name} made`, ["Undo", () => undo()]);
  const p = pane();
  if (p.path === parent(i.path)) p.go(p.path, "stay", name);
}

/* Archives */

interface Inner { name: string; size: number; time: string; dir: boolean }
let opened: { zip: string; at: number; list: Promise<Inner[]> } | null = null;
async function inside(path: string): Promise<Item[]> {
  const [zip, dir] = within(path);
  if (opened?.zip !== zip || Date.now() - opened.at > 20_000) opened = { zip, at: Date.now(), list: unlocked<Inner[]>("pack_list", { path: zip }) };
  const all = await opened.list.catch((e) => ((opened = null), Promise.reject(e)));
  const pre = dir ? `${dir}\\` : "";
  const out = new Map<string, Item>();
  const when = (t: string) => Date.parse(t.includes("T") || !t.includes(":") ? t : `${t.split(" ").slice(0, 2).join(" ")} ${new Date().getFullYear()} ${t.split(" ")[2]}`) || 0;
  for (const e of all) {
    if (!e.name.startsWith(pre)) continue;
    const rest = e.name.slice(pre.length);
    const cut = rest.indexOf("\\");
    const name = cut < 0 ? rest : rest.slice(0, cut);
    const isDir = cut >= 0 || e.dir;
    const was = out.get(name);
    if (was) (was.size += e.size), (was.time = Math.max(was.time, when(e.time)));
    else out.set(name, { name, path: `${ZIP}${zip}|${pre}${name}`, size: e.size, time: when(e.time), flags: isDir ? 1 : 0, dir: isDir });
  }
  return [...out.values()];
}
/** Unpacks items to a temporary place and returns where they are. */
export function take(list: Item[]) {
  if (list.reduce((n, i) => n + i.size, 0) > 60e6) toast("Unpacking");
  return unlocked<string[]>("pack_take", { path: within(list[0].path)[0], names: list.map((i) => within(i.path)[1]) });
}
export async function unpacked(i: Item): Promise<Item> {
  return isZip(i.path) ? { ...i, path: (await take([i]))[0] } : i;
}
export async function extract(list: Item[], ask_ = false) {
  const zip = within(list[0].path)[0];
  const dest = ask_ ? await choose({ directory: true, defaultPath: parent(zip) }) : parent(zip);
  if (dest) await unlocked("pack_extract", { path: zip, names: list.map((i) => within(i.path)[1]), dest });
}

/* Comparing */

/** Where an item lies, as short as the list allows. */
export function place(p: Pane, i: Item) {
  const dir = real(parent(i.path)) ? parent(i.path) : "";
  if (!p.path.startsWith(CMP) || p.finding) return dir;
  const [a, b] = sides(p.path);
  const n = [a, b].findIndex((s) => i.path.toLowerCase().startsWith(join(s, "").toLowerCase()));
  return n < 0 ? dir : `${called(p.path)[n]}${dir.slice([a, b][n].replace(/\\$/, "").length)}`;
}

type Kind = "onlyA" | "onlyB" | "newerA" | "newerB" | "differs";
interface Diff { rel: string; kind: Kind; dir: boolean; a: [number, string] | null; b: [number, string] | null; time: number }
interface Compared { diffs: Diff[]; same: number; leftOut: string[]; binA: boolean; binB: boolean }
export const compared = new WeakMap<Pane, Compared>();
const sides = (p: string) => p.slice(CMP.length).split("|") as [string, string];
/** Short names for both sides, or whole paths when the names are the same. */
const called = (p: string) => {
  const [a, b] = sides(p);
  return title(a) === title(b) ? [a, b] : [title(a), title(b)];
};

async function compare(path: string, p: Pane): Promise<Item[]> {
  const [a, b] = sides(path);
  const c = await invoke<Compared>("compare", { a, b });
  const [na, nb] = called(path);
  const order: Kind[] = ["newerA", "onlyA", "newerB", "onlyB", "differs"];
  const head: Record<Kind, string> = { newerA: `Newer in ${na}`, onlyA: `Only in ${na}`, newerB: `Newer in ${nb}`, onlyB: `Only in ${nb}`, differs: "Different, with the same date" };
  compared.set(p, c);
  prefs.syncs = [[a, b], ...prefs.syncs.filter((s: string[]) => s.join("|") !== `${a}|${b}`)].slice(0, 6);
  save();
  return order.flatMap((k) =>
    c.diffs.filter((d) => d.kind === k).map((d) => {
      const right = k === "newerB" || k === "onlyB";
      return { name: base(d.rel), path: join(right ? b : a, d.rel), size: (right ? d.b : d.a)![0], time: d.time, flags: d.dir ? 1 : 0, dir: d.dir, set: head[k] };
    }),
  );
}
async function sync(p: Pane, mode: "update" | "mirror" | "both") {
  const c = compared.get(p)!;
  const [a, b] = sides(p.path);
  const [na, nb] = called(p.path);
  const n = (...k: Kind[]) => c.diffs.filter((d) => k.includes(d.kind)).length;
  const what = {
    update: [n("onlyA"), n("newerA"), 0, 0, 0],
    mirror: [n("onlyA"), n("newerA", "newerB", "differs"), n("onlyB"), 0, 0],
    both: [n("onlyA"), n("newerA"), 0, n("onlyB"), n("newerB")],
  }[mode];
  const [add, swap, drop, addA, swapA] = what;
  if (!what.some(Boolean)) return toast(mode === "update" ? `${nb} already has everything new` : "Nothing needs to change");
  const parts = [
    add && `${nItems(add)} added to ${nb}`, swap && `${nItems(swap)} replaced in ${nb}`, drop && `${nItems(drop)} removed from ${nb}`,
    addA && `${nItems(addA)} added to ${na}`, swapA && `${nItems(swapA)} replaced in ${na}`,
  ].filter(Boolean);
  const gone = ((swap || drop) && !c.binB) || (swapA && !c.binA);
  const kept = swap || drop || swapA ? (gone ? " This drive has no Recycle Bin, so replaced and removed files can't be brought back." : " Replaced and removed files go to the Recycle Bin.") : "";
  const older = mode === "mirror" && n("newerB") ? ` ${nItems(n("newerB"))} in ${nb} ${n("newerB") === 1 ? "is" : "are"} newer and will be replaced by the older version.` : "";
  const skip = mode === "both" && n("differs") ? ` ${nItems(n("differs"))} with the same date but different contents will be left alone.` : "";
  const head = mode === "update" ? `Update ${nb}?` : mode === "mirror" ? `Make ${nb} the same as ${na}?` : `Sync ${na} and ${nb} both ways?`;
  if (await confirm(head, `${parts.join(", ")}.${older}${skip}${kept}`, mode === "update" ? "Update" : mode === "mirror" ? "Make the same" : "Sync", !!(gone || drop || older))) {
    await call("sync_run", { a, b, mode, diffs: c.diffs });
  }
}
/** Asks for two folders, then shows how they differ. */
export function compareWith(a = "", b = "") {
  dialog<string>((box, done) => {
    const ok = button("Compare", "btn primary", () => done(`${CMP}${x.value}|${y.value}`));
    const row = el("div", "row");
    const field = (label: string, v: string) => {
      const l = el("label", "", label);
      const i = folderField(v, check);
      l.append(i);
      return [l, i.querySelector("input")!] as const;
    };
    const [l1, x] = field("First folder", a);
    const [l2, y] = field("Second folder", b);
    function check() {
      setTimeout(() => (ok.disabled = !x.value || !y.value || /[|]/.test(x.value + y.value)));
    }
    check();
    const recent = (prefs.syncs as [string, string][]).map(([p, q]) => button(`${p}  and  ${q}`, "hit", () => done(`${CMP}${p}|${q}`)));
    row.append(button("Cancel", "btn", () => done(null)), ok);
    box.classList.add("wide");
    box.append(el("h2", "", "Compare two folders"), el("p", "", "Nothing is changed until you choose to update one of them."), l1, l2, ...(recent.length ? [el("div", "label", "Compared before"), ...recent] : []), row);
    return a ? (b ? ok : y) : x;
  }).then((p) => void (p && newTab(p)));
}
function folderField(v: string, changed: () => unknown) {
  const w = el("span", "pickrow");
  const i = el("input") as HTMLInputElement;
  i.value = v;
  i.spellcheck = false;
  i.placeholder = "C:\\";
  i.oninput = changed;
  w.append(i, button("Browse", "btn", async () => {
    const d = await choose({ directory: true, defaultPath: i.value || undefined });
    if (d) (i.value = d), changed();
  }));
  return w;
}

/* Notes above a report */

export function banner(p: Pane): HTMLElement | null {
  const b = el("div", "banner");
  const row = el("div", "row");
  const say = (t: string) => b.append(el("span", "dim", t), row);
  if (p.path.startsWith(CMP) && compared.has(p)) {
    const c = compared.get(p)!;
    const [, nb] = called(p.path);
    const [a, z] = sides(p.path);
    say(`${num.format(c.diffs.length)} ${c.diffs.length === 1 ? "difference" : "differences"}, ${num.format(c.same)} the same${c.leftOut.length ? `, ${num.format(c.leftOut.length)} links or unreadable folders left out` : ""}`);
    if (c.leftOut.length) (b.firstElementChild as HTMLElement).title = c.leftOut.slice(0, 40).join("\n");
    const x = (t: string, tip: string, run: () => unknown, off = !c.diffs.length) => {
      const y = button(t, "btn", run);
      y.disabled = off;
      y.title = tip;
      return y;
    };
    row.append(
      x("Swap", "Exchange the two sides", () => p.go(`${CMP}${z}|${a}`), false),
      x("Both ways", "Each side gets what is new in the other", () => sync(p, "both")),
      x("Make the same", `${nb} becomes an exact copy. What it has extra is removed`, () => sync(p, "mirror")),
      x(`Update ${nb.length > 24 ? "second" : nb}`, "Copies new and newer files. Removes nothing", () => sync(p, "update")),
    );
    return b;
  }
  if (!p.all.length) return null;
  if (p.path.startsWith(EMPTY)) {
    say("Some programs expect their empty folders, so look before you delete");
    row.append(button("Select all", "btn", () => p.choose(p.view.map((i) => i.path))));
    return b;
  }
  if (p.path.startsWith(GREW)) return grewBanner(p, say, row), b;
  if (p.path.startsWith(MADE)) return madeBanner(p, say, row), b;
  if (p.path === TEMP) {
    say(`${size(p.all.reduce((n, i) => n + i.size, 0))} left behind by programs, untouched for two days`);
    row.append(button("Delete all for good", "btn", async () => {
      const paths = p.all.map((i) => i.path);
      if (await confirm(`Delete ${nItems(paths.length)} permanently?`, "This can't be undone. Sending them to the Recycle Bin would not free any space.", "Delete", true)) call("delete", { paths, permanent: true });
    }));
    return b;
  }
  if (isZip(p.path)) {
    say("Looking inside an archive. Nothing is unpacked until you open or copy it");
    row.append(button("Extract all", "btn", () => unlocked("archive", { paths: [within(p.path)[0]], extract: true })));
    return b;
  }
  return null;
}

/* Disk map */

interface Block { name: string; size: number; files: number; dir: boolean; parts: Block[] }
type Box = [x: number, y: number, w: number, h: number];
/** Divides a rectangle so that every block stays close to square. */
function tiles(sizes: number[], [x, y, w, h]: Box): Box[] {
  const out: Box[] = [];
  const all = sizes.reduce((a, b) => a + b, 0);
  const k = (w * h) / (all || 1);
  let i = 0;
  while (i < sizes.length) {
    const side = Math.min(w, h);
    let [n, sum, best] = [0, 0, Infinity];
    while (i + n < sizes.length) {
      const s = sum + sizes[i + n] * k;
      const deep = s / side;
      const worst = Math.max(deep / ((sizes[i + n] * k) / deep), (sizes[i] * k) / deep / deep);
      if (n && worst > best) break;
      [best, sum, n] = [worst, s, n + 1];
    }
    const deep = side ? sum / side : 0;
    let at = 0;
    for (let j = i; j < i + n; j++) {
      const len = deep ? (sizes[j] * k) / deep : 0;
      out.push(w >= h ? [x, y + at, deep, len] : [x + at, y, len, deep]);
      at += len;
    }
    if (w >= h) (x += deep), (w -= deep);
    else (y += deep), (h -= deep);
    i += n;
  }
  return out;
}
export function mapView(p: Pane) {
  const host = el("div", "map");
  host.tabIndex = -1;
  const path = p.path.slice(MAP.length);
  const note = el("div", "dim", "Measuring");
  const field = el("div", "field");
  host.append(note, field);
  invoke<Block[]>("disk_map", { path }).then((list) => {
    const all = list.reduce((n, b) => n + b.size, 0);
    note.textContent = list.length ? `${size(all)} in ${num.format(list.reduce((n, b) => n + b.files, 0))} files. Click a folder to look into it` : "This folder is empty";
    const block = (b: Block, at: string, [x, y, w, h]: Box, level: number, share: number) => {
      const d = button("", `block${b.dir ? "" : " file"}${level ? " inner" : ""}`, () => {
        if (b.dir) p.go(MAP + at);
        else if (b.name) newTab(parent(at)).then(() => pane().go(parent(at), "stay", b.name));
      });
      d.style.cssText = `left:${x}px;top:${y}px;width:${Math.max(0, w - 3)}px;height:${Math.max(0, h - 3)}px;--k:${Math.round(14 + 46 * share)}%`;
      const label = b.name || "Smaller items";
      d.title = `${label}\n${size(b.size)}, ${num.format(b.files)} ${b.files === 1 ? "file" : "files"}`;
      if (w <= 46 || h <= 22) d.style.padding = "0";
      if (w > 46 && h > 22) d.append(el("b", "cut", label));
      if (w > 46 && h > (level ? 40 : 22) && (!b.parts.length || h < 60)) d.append(el("span", "cut", size(b.size)));
      else if (w > 130 && h > 22) d.firstElementChild?.append(el("span", "", `  ${size(b.size)}`));
      d.oncontextmenu = (e) => {
        e.preventDefault();
        e.stopPropagation();
        if (b.name) menu(e.clientX, e.clientY, [["Open", "", () => (b.dir ? p.go(at) : call("open_path", { path: at }))], ["Show in folder", "", () => p.go(parent(at), "new", b.name)], null, ["Properties", "", () => call("properties", { paths: [at] })]]);
      };
      return d;
    };
    const draw = () => {
      const [w, h] = [field.clientWidth, field.clientHeight];
      if (!w || !h) return;
      const out: HTMLElement[] = [];
      const top = list[0]?.size || 1;
      tiles(list.map((b) => b.size), [0, 0, w, h]).forEach((r, i) => {
        const b = list[i];
        const at = join(path, b.name);
        out.push(block(b, at, r, 0, Math.sqrt(b.size / top)));
        if (!b.parts.length || r[2] < 70 || r[3] < 60) return;
        const most = b.parts[0].size || 1;
        tiles(b.parts.map((x) => x.size), [r[0] + 5, r[1] + 26, r[2] - 10, r[3] - 31]).forEach((q, j) => {
          if (q[2] > 5 && q[3] > 5) out.push(block(b.parts[j], join(at, b.parts[j].name), q, 1, Math.sqrt(b.parts[j].size / most)));
        });
      });
      field.replaceChildren(...out);
    };
    new ResizeObserver(draw).observe(field);
    draw();
  }, (e) => (note.textContent = String(e)));
  return host;
}

/* Tags */

const COLOURS: [string, string][] = [["red", "Red"], ["orange", "Orange"], ["yellow", "Yellow"], ["green", "Green"], ["blue", "Blue"], ["purple", "Purple"]];
const colourName = (c: string) => COLOURS.find((x) => x[0] === c)?.[1] ?? c;
let tagMap = new Map<string, string>();
export const tagOf = (p: string) => tagMap.get(p.toLowerCase());
export const usedTags = () => COLOURS.filter((c) => [...tagMap.values()].includes(c[0]));
export const dot = (c: string) => el("i", `dot ${c}`);
export async function loadTags() {
  const l = await invoke<[string, string][]>("tags");
  const was = JSON.stringify([...tagMap]);
  tagMap = new Map(l.map(([p, c]) => [p.toLowerCase(), c]));
  return JSON.stringify([...tagMap]) !== was;
}
export const hasTags = () => tagMap.size > 0;
export function tagEntries(list: Item[]): Entry[] {
  const paths = list.map((i) => i.path);
  const now = new Set(paths.map(tagOf));
  return [
    ...COLOURS.map(([c, t]): Entry => [t, "", () => call("tag", { paths, colour: c }), false, { dot: c, on: now.size === 1 && now.has(c) }]),
    null,
    ["No tag", "", () => call("tag", { paths, colour: null }), now.size === 1 && now.has(undefined)],
  ];
}

/* Shelf */

const shelf = (): string[] => JSON.parse(localStorage.getItem("shelf") ?? "[]");
function setShelf(l: string[]) {
  localStorage.setItem("shelf", JSON.stringify(l));
  drawShelf();
}
export function keep(paths: string[]) {
  const now = shelf();
  const add = paths.filter((p) => real(p) && !now.some((x) => x.toLowerCase() === p.toLowerCase()));
  if (add.length) setShelf([...now, ...add]);
  toast(add.length ? `${add.length === 1 ? base(add[0]) : nItems(add.length)} put on the shelf` : "Already on the shelf");
}
/** Drops what no longer exists, for example after it was moved away. */
export async function checkShelf() {
  const l = shelf();
  if (!l.length) return;
  const there = await invoke<boolean[]>("present", { paths: l });
  if (there.includes(false)) setShelf(shelf().filter((p) => !l.some((x, i) => x === p && !there[i])));
}
let hovering = false;
export function hoverShelf(on: boolean) {
  if (on !== hovering) (hovering = on), drawShelf();
}
export function drawShelf() {
  const l = shelf();
  const host = $("shelf");
  host.hidden = !l.length && !hovering;
  if (host.hidden) return host.replaceChildren();
  const chips = el("div", "chips");
  const dragged = (e: HTMLElement, paths: () => string[]) => {
    e.onpointerdown = (d) => {
      if (d.button || (d.target as HTMLElement).closest(".x")) return;
      const stop = () => (removeEventListener("pointermove", move), removeEventListener("pointerup", stop));
      const move = (m: PointerEvent) => {
        if (Math.hypot(m.clientX - d.clientX, m.clientY - d.clientY) < 6) return;
        stop();
        call("drag_out", { paths: paths() });
      };
      addEventListener("pointermove", move);
      addEventListener("pointerup", stop);
    };
  };
  for (const p of l) {
    const c = el("div", "kept");
    c.title = p;
    // Without a size, Windows' own small picture for the file is used either way.
    c.append(picture({ name: base(p), path: p, size: 0, time: 0, flags: 0, dir: !ext(base(p)) }, 20), el("span", "cut", base(p)));
    const x = button("", "x", () => setShelf(shelf().filter((q) => q !== p)));
    x.innerHTML = '<svg viewBox="0 0 16 16"><path d="m5 5 6 6M11 5l-6 6"/></svg>';
    x.setAttribute("aria-label", `Take ${base(p)} off the shelf`);
    c.append(x);
    c.ondblclick = () => pane().go(parent(p), "new", base(p));
    dragged(c, () => [p]);
    chips.append(c);
  }
  const name = el("b", "", l.length ? `Shelf, ${num.format(l.length)}` : "Drop here to keep on the shelf");
  if (l.length) (name.title = "Drag this to take everything"), name.classList.add("handle"), dragged(name, shelf);
  const put = (moving: boolean) => {
    const to = pane().path;
    if (!real(to)) return toast("Open the folder you want them in first");
    transfer(shelf(), to, moving);
  };
  const row = el("div", "row");
  if (l.length) row.append(button("Copy here", "btn flat", () => put(false)), button("Move here", "btn flat", () => put(true)), button("Clear", "btn flat", () => setShelf([])));
  host.replaceChildren(name, chips, row);
}
addEventListener("storage", (e) => e.key === "shelf" && drawShelf());

/* Pictures, video, PDF */

export async function readText(i: Item) {
  toast("Reading the picture");
  const t = await call<string>("read_text", { path: i.path });
  if (!t.trim()) return toast("No text found in this picture");
  await navigator.clipboard.writeText(t);
  toast(`Text copied: ${t.replace(/\s+/g, " ").slice(0, 60)}${t.length > 60 ? "…" : ""}`);
}
export const isVideo = (i: Item) => !i.dir && isFilm(i);
export const isPdf = (i: Item) => !i.dir && ext(i.name) === "pdf";

const select = (label: string, options: [string, string][]) => {
  const l = el("label", "", label);
  const s = choice(label, options);
  l.append(s);
  return [l, s] as const;
};
export function compress(list: Item[]) {
  dialog<number>((box, done) => {
    const [l, s] = select("Picture size", [["1080", "1080p, good on every screen"], ["720", "720p, for sending"], ["480", "480p, smallest"], ["1440", "1440p"], ["2160", "2160p (4K)"]]);
    const ok = button("Make smaller copies", "btn primary", () => done(Number(s.value)));
    const row = el("div", "row");
    row.append(button("Cancel", "btn", () => done(null)), ok);
    box.append(el("h2", "cut", list.length === 1 ? `Compress ${list[0].name}` : `Compress ${list.length} videos`), el("p", "", "New MP4 files are made next to the originals, which stay as they are. Videos that are already smaller keep their size."), l, row);
    return ok;
  }).then((height) => height && call("video_make", { paths: list.map((i) => i.path), span: null, height }));
}
export function mergePdf(list: Item[]) {
  const order = [...list];
  dialog<true>((box, done) => {
    const rows = el("div", "orders");
    const draw = () =>
      rows.replaceChildren(
        ...order.map((i, k) => {
          const r = el("div", "order");
          const go = (d: number, label: string, svg: string) => {
            const b = button("", "icon", () => (order.splice(k + d, 0, order.splice(k, 1)[0]), draw()));
            b.innerHTML = `<svg viewBox="0 0 16 16">${svg}</svg>`;
            b.setAttribute("aria-label", label);
            b.disabled = k + d < 0 || k + d >= order.length;
            return b;
          };
          r.append(el("span", "dim", String(k + 1)), el("span", "cut grow", i.name), go(-1, "Move up", '<path d="m4 10 4-4 4 4"/>'), go(1, "Move down", '<path d="m4 6 4 4 4-4"/>'));
          return r;
        }),
      );
    draw();
    const ok = button("Merge", "btn primary", () => done(true));
    const row = el("div", "row");
    row.append(button("Cancel", "btn", () => done(null)), ok);
    box.append(el("h2", "", `Merge ${list.length} PDF files`), el("p", "", "They are joined in this order into a new file. It has no password, even if one of these has."), rows, row);
    return ok;
  }).then(async (yes) => {
    if (!yes) return;
    toast("Merging");
    const p = pane();
    const name = await unlocked<string>("pdf_merge", { paths: order.map((i) => i.path) });
    toast(`${name} made`, ["Undo", () => undo()]);
    if (p.path === parent(order[0].path)) p.go(p.path, "stay", name);
  });
}
export async function splitPdf(i: Item) {
  const n = await unlocked<number>("pdf_pages", { path: i.path });
  if (n < 2) return toast("This PDF has only one page");
  const wanted = await dialog<string>((box, done) => {
    const l = el("label", "", "Pages to take out");
    const f = el("input") as HTMLInputElement;
    f.placeholder = `For example 1-3, 5 or ${n}`;
    f.spellcheck = false;
    f.onkeydown = (e) => void (e.key === "Enter" && f.value.trim() && done(f.value));
    l.append(f);
    const row = el("div", "row");
    row.append(button("Cancel", "btn", () => done(null)), button("Every page on its own", "btn", () => done(" ")), button("Take out pages", "btn primary", () => f.value.trim() && done(f.value)));
    box.append(el("h2", "cut", i.name), el("p", "", `${num.format(n)} pages. The original stays as it is. New files have no password.`), l, row);
    return f;
  });
  if (wanted === null) return;
  const p = pane();
  const name = await unlocked<string>("pdf_split", { path: i.path, wanted });
  if (wanted.trim()) toast(`${name} made`, ["Undo", () => undo()]);
  if (p.path === parent(i.path)) p.go(p.path, "stay", name);
}

/* Sorting rules */

interface Rule { name: string; kind: string; to: string }
const KINDS: [string, string][] = [["", "Any file"], ["image", "Pictures"], ["video", "Videos"], ["audio", "Music"], ["document", "Documents"], ["archive", "Archives"], ["app", "Programs"]];
export async function rules(folder: string) {
  const saved = (await invoke<{ path: string; auto: boolean; rules: Rule[] }[]>("rules_get")).find((s) => s.path.toLowerCase() === folder.toLowerCase());
  const list: Rule[] = saved?.rules.length ? saved.rules : [{ name: "", kind: "image", to: "" }];
  const good = () => list.filter((r) => r.to && (r.name.trim() || r.kind));
  dialog<"save" | "run">((box, done) => {
    box.classList.add("wide");
    const rows = el("div", "rules");
    const note = el("p");
    const auto = el("input") as HTMLInputElement;
    auto.type = "checkbox";
    auto.checked = saved?.auto ?? false;
    const run = button("Sort now", "btn", () => done("run"));
    let timer = 0;
    const check = () => {
      clearTimeout(timer);
      timer = setTimeout(async () => {
        const m = await invoke<[string, string][]>("rules_try", { path: folder, rules: good() });
        note.textContent = !good().length ? "Choose where the files should go" : m.length ? `${nItems(m.length)} would move now: ${m.slice(0, 3).map((x) => base(x[0])).join(", ")}${m.length > 3 ? " and more" : ""}` : "No file here fits these rules right now";
        run.disabled = !m.length;
      }, 150);
    };
    const draw = () => {
      rows.replaceChildren(
        ...list.map((r, k) => {
          const d = el("div", "rule");
          const s = choice("Kind of file", KINDS, r.kind);
          s.onchange = () => ((r.kind = s.value), check());
          const n = el("input") as HTMLInputElement;
          n.value = r.name;
          n.placeholder = "with any name";
          n.title = "Words in the name. Put commas between several";
          n.spellcheck = false;
          n.oninput = () => ((r.name = n.value), check());
          const to = folderField(r.to, () => ((r.to = to.querySelector("input")!.value.trim()), check()));
          to.querySelector("input")!.placeholder = "goes to this folder";
          const x = button("", "icon", () => (list.splice(k, 1), draw()));
          x.innerHTML = '<svg viewBox="0 0 16 16"><path d="m4 4 8 8M12 4l-8 8"/></svg>';
          x.setAttribute("aria-label", "Remove this rule");
          d.append(s, n, to, x);
          return d;
        }),
      );
      check();
    };
    draw();
    const l = el("label", "check");
    l.append(auto, document.createTextNode("Also sort new files as they arrive, while Glide is running"));
    const row = el("div", "row");
    row.append(button("Add rule", "btn", () => (list.push({ name: "", kind: "", to: "" }), draw())), el("span", "grow"), button("Cancel", "btn", () => done(null)), run, button("Save", "btn primary", () => done("save")));
    box.append(el("h2", "", `Sorting rules for ${title(folder)}`), el("p", "", "The first rule that fits decides. Folders are never moved."), rows, note, l, row);
    setTimeout(() => (box.dataset.auto = String(auto.checked)));
    auto.onchange = () => (wantAuto = auto.checked);
    wantAuto = auto.checked;
  }).then(async (what) => {
    if (!what) return;
    await call("rules_set", { set: { path: folder, auto: wantAuto, rules: good() } });
    if (what === "run") await call("rules_run", { path: folder, rules: good() });
    else toast(good().length ? "Rules saved" : "Rules removed");
  });
}
let wantAuto = false;

/* Where the tools are offered */

type Action = [string, string, () => unknown];
export const folderTools = (f: string): Action[] => [
  ["Similar photos", "", () => newTab(SIM + f)], ["Files gone from here", "", () => lost(f)], ["Disk map", "", () => newTab(MAP + f)], ["Empty folders", "", () => newTab(EMPTY + f)], ["Build folders of projects", "", () => newTab(MADE + f)], ["Compare with another folder", "", () => compareWith(f)], ["Sorting rules", "", () => rules(f)],
];
export const everywhere = (): Action[] => [["Compare two folders", "", () => compareWith()], ["Temporary files", "", () => newTab(TEMP)], ["Connect to a server (SSH)", "", connectServer]];
export const digStatus = (d: { found: number; searched: number; total: number; done: boolean; ms: number; full: boolean }) => [
  d.full ? `The newest ${num.format(d.found)} files with this text` : `${num.format(d.found)} ${d.found === 1 ? "file has" : "files have"} this text`,
  d.done ? `${num.format(d.searched)} files read in ${span(d.ms / 1000)}` : `Reading ${num.format(d.searched)} of ${num.format(d.total)}`,
];
export { ask };
