/** Built-in viewers. Each one draws into its own element, so a slow file that
 *  finishes after another was chosen never shows up in the wrong place. */
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { fileIcon, folderIcon } from "./icons";
import { button, el, num, size, toast } from "./jobs";
import { player, release as stop } from "./player";
import { trimmer } from "./trim";
import { lockedFile, lockedStage } from "./lock";
import { toLines, type Line, type Read } from "./words";

/** Takes a viewer away: stops what plays and lets go of what is open. */
export function release(host: ParentNode) {
  stop(host);
  host.querySelectorAll<HTMLElement>(".stagebox").forEach((b) => {
    const f = leaving.get(b);
    leaving.delete(b);
    f?.();
  });
}
/** Runs when the file shown was written again, instead of drawing it anew. */
export const onAgain = (box: HTMLElement, f: () => void) => again.set(box, f);
const again = new WeakMap<HTMLElement, () => void>();
export function stillHere(host: ParentNode) {
  const b = host.querySelector<HTMLElement>(".stagebox");
  const f = b && again.get(b);
  f?.();
  return !!f;
}
const leaving = new WeakMap<HTMLElement, () => void>();
export const onRelease = (box: HTMLElement, f: () => void) => leaving.set(box, f);

export interface Seen { name: string; path: string; size: number; time: number; dir: boolean; /** A .ts or .mts that holds video, not TypeScript. */ film?: boolean }
export interface Extra { meta?: string; tools?: HTMLElement[]; key?: (e: KeyboardEvent) => boolean; playing?: () => boolean; /** Closes a panel of its own. False when none is open. */ back?: () => boolean; /** Takes every key before the viewer does. */ own?: boolean; dirty?: () => boolean; save?: () => Promise<boolean> }

const set = (s: string) => new Set(s.split(" "));
export const ext = (n: string) => /\.([^. ]+)$/.exec(n)?.[1].toLowerCase() ?? "";
export const IMAGE = set("jpg jpeg jfif png gif webp bmp heic avif svg tif tiff ico");
export const PHOTO = set("jpg jpeg jfif png gif webp bmp heic avif tif tiff");
export const VIDEO = set("mp4 mkv mov avi webm wmv m4v mpg mpeg m2ts");
export const AUDIO = set("mp3 wav flac m4a aac ogg opus wma");
export const ARCHIVE = set("zip 7z rar tar gz tgz xz bz2 cab iso jar");
const OFFICE = set("docx docm xlsx xlsm xlsb pptx pptm");
const SHEET = set("xlsx xlsm xlsb xls ods");
const FONT = set("ttf otf woff woff2");
const MARK = set("md markdown mdown");
/** The browser can't draw these itself; Windows decodes them. */
const DECODED = set("heic tif tiff");

export const isFilm = (i: Pick<Seen, "name" | "film">) => VIDEO.has(ext(i.name)) || !!i.film;
export const isMedia = (i: Seen) => IMAGE.has(ext(i.name)) || isFilm(i);
/** Opened in Glide on double click. */
export const opensHere = (i: Seen) => isMedia(i) || AUDIO.has(ext(i.name)) || ext(i.name) === "pdf" || MARK.has(ext(i.name));

/** Few sizes, so a picture decoded once serves every view. */
export const bucket = (px: number) => (px <= 96 ? 96 : px <= 256 ? 256 : 512);
export const thumb = (p: string, s: number, time = 0, icon = false) =>
  `http://thumb.localhost/?s=${s}${icon ? "&i=1" : ""}&t=${time}&p=${encodeURIComponent(p)}`;

const peek = (path: string, max: number) => invoke<{ text: string | null }>("peek", { path, max }).then((p) => p.text);
const openOutside = (path: string) => invoke("open_path", { path }).catch((e) => toast(String(e)));
const say = (a: string, b = "") => {
  const d = el("div", "say");
  d.append(el("b", "", a), el("span", "dim", b));
  return d;
};
export function tool(label: string, svg: string, run: (b: HTMLButtonElement) => unknown) {
  const b = button("", "icon", () => run(b));
  b.innerHTML = `<svg viewBox="0 0 16 16">${svg}</svg>`;
  b.title = label;
  b.setAttribute("aria-label", label);
  return b;
}

/** Links in documents go to the browser, and only web and mail links. */
document.addEventListener("click", (e) => {
  const a = (e.target as HTMLElement).closest?.("a[href]");
  if (!a) return;
  e.preventDefault();
  const to = a.getAttribute("href")!;
  if (/^(https?:|mailto:)/i.test(to)) invoke("open_path", { path: to, verb: "" });
});

export async function render(host: HTMLElement, i: Seen, full: boolean): Promise<Extra> {
  const box = el("div", "stagebox");
  release(host);
  host.replaceChildren(box);
  const e = ext(i.name);
  try {
    if (i.dir) return await folder(box, i);
    // A drawing is text too. Other pictures go to the viewer.
    if (IMAGE.has(e) && e !== "svg") return picture(box, i, full);
    // Lists made by a search can't tell the two kinds of .ts apart.
    if (/^m?ts$/.test(e) && i.film === undefined) i = { ...i, film: await invoke<boolean>("is_film", { path: i.path }) };
    if (isFilm(i) || AUDIO.has(e)) return media(box, i, full);
    if (e === "pdf") return await (await import("./pdf")).pdf(box, i, full);
    // A protected document is shown from an open copy that goes away with Glide.
    if (OFFICE.has(e)) i = { ...i, path: await invoke<string>("readable", { path: i.path }) };
    if (e === "csv" || e === "tsv") return await csv(box, i);
    if (SHEET.has(e)) return await sheet(box, i);
    if (e === "docx") return await word(box, i);
    if (e === "pptx") return await (await import("./slides")).slides(box, i.path, full);
    if (ARCHIVE.has(e)) return await archive(box, i);
    if (FONT.has(e)) return await font(box, i);
    return (await (await import("./code")).code(box, i, full, (host, t) => markdown(host, i, t))) ?? (await text(box, i));
  } catch (x) {
    const path = lockedFile(x);
    if (path) return lockedStage(box, path, full), {};
    still(box, i, "This file can't be previewed", String((x as Error)?.message ?? x));
    return {};
  }
}

function still(box: HTMLElement, i: Seen, head: string, why = "") {
  const img = el("div", "still");
  img.innerHTML = i.dir ? folderIcon(i.name) : fileIcon(i.name, 96, i.film);
  const s = say(head, why);
  if (!i.dir) s.append(button("Open with its program", "btn", () => openOutside(i.path)));
  box.replaceChildren(img, s);
}

async function folder(box: HTMLElement, i: Seen): Promise<Extra> {
  const [s] = await invoke<([number, number] | null)[]>("folder_sizes", { paths: [i.path] });
  const l = await invoke<{ names: string[]; flags: number[] }>("list", { path: i.path });
  const list = el("div", "names");
  const order = l.names.map((n, k) => [n, l.flags[k] & 1] as const).sort((a, b) => b[1] - a[1]);
  list.append(...order.slice(0, 200).map(([n, d]) => el("div", d ? "cut strong" : "cut", n)));
  box.classList.add("fill");
  box.append(l.names.length ? list : say("This folder is empty"));
  return { meta: s ? `${size(s[0])} in ${num.format(s[1])} ${s[1] === 1 ? "file" : "files"}` : "" };
}

/* Photos */

function picture(box: HTMLElement, i: Seen, full: boolean): Extra {
  const e = ext(i.name);
  const img = new Image();
  img.draggable = false;
  img.alt = i.name;
  const extra: Extra = {};
  // The thumbnail is usually ready, so something shows at once.
  img.src = thumb(i.path, 512, i.time);
  const real = new Image();
  real.src = DECODED.has(e) ? thumb(i.path, full ? 3840 : 1024, i.time) : `${convertFileSrc(i.path)}?t=${i.time}`;
  real.decode().then(
    () => {
      img.src = real.src;
      img.dataset.w = String(real.naturalWidth);
      const m = document.createTextNode(`${real.naturalWidth} × ${real.naturalHeight}`);
      box.dispatchEvent(new CustomEvent("meta", { detail: m.data, bubbles: true }));
      fit();
    },
    () => img.naturalWidth || still(box, i, "This picture can't be shown"),
  );
  box.append(img);
  let [zoom, x, y, turn] = [0, 0, 0, 0]; // zoom 0 means fitted
  const base = () => {
    const w = Number(img.dataset.w) || img.naturalWidth || 1;
    const h = (w * (img.naturalHeight || 1)) / (img.naturalWidth || 1);
    const [a, b] = turn % 180 ? [h, w] : [w, h];
    return { w, h, fit: Math.min(1, box.clientWidth / a, box.clientHeight / b) };
  };
  /** The lines of text, lying on the picture. */
  let layer: HTMLElement | null = null;
  const label = el("span", "dim zoom");
  function fit() {
    const b = base();
    const k = zoom || b.fit;
    for (const e of [img, layer]) e && Object.assign(e.style, { width: `${b.w}px`, height: `${b.h}px`, transform: `translate(-50%, -50%) translate(${x}px, ${y}px) rotate(${turn}deg) scale(${k})` });
    layer?.style.setProperty("--k", String(k));
    img.classList.toggle("crisp", k > 2);
    box.classList.toggle("grab", !!zoom);
    label.textContent = `${Math.round(k * 100 * devicePixelRatio)}%`;
  }
  box.classList.add("photo");
  img.onload = fit;
  new ResizeObserver(fit).observe(box);
  if (!full) return extra;

  const to = (k: number, cx = 0, cy = 0) => {
    const b = base();
    const was = zoom || b.fit;
    k = Math.max(b.fit, Math.min(16, k));
    if (k <= b.fit * 1.001) (zoom = 0), (x = y = 0);
    else {
      x = cx - ((cx - x) * k) / was;
      y = cy - ((cy - y) * k) / was;
      zoom = k;
    }
    fit();
  };
  const at = (e: MouseEvent) => {
    const r = box.getBoundingClientRect();
    return [e.clientX - r.left - r.width / 2, e.clientY - r.top - r.height / 2] as const;
  };
  box.addEventListener("wheel", (e) => (e.preventDefault(), to((zoom || base().fit) * Math.exp(-e.deltaY / 400), ...at(e))), { passive: false });
  box.ondblclick = (e) => (zoom ? to(0) : to(1 / devicePixelRatio > base().fit ? 1 / devicePixelRatio : 2, ...at(e)));
  box.onpointerdown = (d) => {
    if (d.button || !zoom) return;
    box.setPointerCapture(d.pointerId);
    const [x0, y0] = [x - d.clientX, y - d.clientY];
    box.onpointermove = (m) => ((x = x0 + m.clientX), (y = y0 + m.clientY), fit());
    box.onpointerup = () => (box.onpointermove = null);
  };
  // Words in the picture: marked on it to be changed there, and beside it to be read and picked out.
  let words: HTMLElement | null = null;
  const shut = () => (words ? (words.remove(), layer?.remove(), (words = layer = null), true) : false);
  const read = async () => {
    if (shut()) return;
    const w = (words = el("aside", "words-pane"));
    w.append(el("p", "dim", "Reading the picture"));
    box.after(w);
    const found = await invoke<Read[][]>("picture_words", { path: i.path }).catch((e) => (toast(String(e)), null));
    if (w !== words) return;
    let lines = toLines(found ?? [], 100, 100);
    let whole = false;
    const show = () => {
      layer?.remove();
      layer = el("div", "lines");
      layer.append(...lines.map(({ id, text, r }) => {
        const b = button("", "", () => edit({ lines, whole, pick: id }));
        b.title = `Change "${text}"`;
        b.setAttribute("aria-label", b.title);
        Object.assign(b.style, { left: `${r.x}%`, top: `${r.y}%`, width: `${r.w}%`, height: `${r.h}%` });
        b.onpointerdown = (d) => d.stopPropagation(); // a zoomed picture would take the click
        return b;
      }));
      box.append(layer);
      fit();
      const t = lines.map((l) => l.text).join("\r\n");
      const pre = el("pre", "", t.replace(/\r/g, ""));
      pre.dir = "auto";
      w.replaceChildren(el("p", "dim", "Click a line on the picture to change it"), pre, button("Copy all", "btn", () => navigator.clipboard.writeText(t).then(() => toast("Text copied"))));
    };
    if (lines.length) show();
    // Urdu takes a moment longer.
    const all = await Promise.all([import("./urdu"), import("./photo").then((p) => p.open(i))])
      .then(async ([u, { pic }]) => (await u.deeper(pic, 100, 100))(lines))
      .catch((e) => (console.error(e), lines));
    if (w !== words) return;
    whole = true;
    if (all === lines) return lines.length ? undefined : (shut(), toast("No text found in this picture"));
    lines = all;
    show();
  };
  extra.back = shut;
  let editing = false;
  const edit = async (start?: { lines: Line[]; whole: boolean; pick?: number }) => {
    if (editing) return;
    editing = true;
    shut();
    const host = el("div", "stagebox");
    const { editPhoto } = await import("./photo");
    box.replaceWith(host);
    host.append(img);
    img.className = "ph-wait";
    extra.tools!.forEach((t) => (t.hidden = true));
    const again = () => host.dispatchEvent(new CustomEvent("again", { bubbles: true }));
    await editPhoto(host, i, extra, again, start).catch((e) => (toast(typeof e === "string" ? e : "This picture can't be edited"), again()));
  };
  const spin = () => ((turn += 90), (zoom = x = y = 0), fit());
  extra.tools = [
    label,
    tool("Zoom out (-)", '<path d="M3.500 8h9"/>', () => to((zoom || base().fit) / 1.4)),
    tool("Zoom in (+)", '<path d="M8 3.500v9M3.500 8h9"/>', () => to((zoom || base().fit) * 1.4)),
    ...(PHOTO.has(e) ? [tool("Read or change the text in this picture (T)", '<path d="M2.500 5.500v-3h3M10.500 2.500h3v3M13.500 10.500v3h-3M5.500 13.500h-3v-3M5.500 5.500h5M8 5.500v5.500"/>', read)] : []),
    ...(PHOTO.has(e) ? [button("Edit", "btn", () => edit())] : []),
    tool("Rotate the view (R)", '<path d="M12.500 8.500A4.700 4.700 0 1 1 11 4.800M11.300 2.300v2.800H8.500"/>', spin),
  ];
  extra.key = (e) => {
    if (e.ctrlKey || e.altKey) return false;
    if (e.key === "+" || e.key === "=") to((zoom || base().fit) * 1.4);
    else if (e.key === "-") to((zoom || base().fit) / 1.4);
    else if (e.key === "0") to(0);
    else if (e.key === "1") to(1 / devicePixelRatio);
    else if (e.key.toLowerCase() === "r") spin();
    else if (e.key.toLowerCase() === "e" && PHOTO.has(ext(i.name))) edit();
    else if (e.key.toLowerCase() === "t" && PHOTO.has(ext(i.name))) read();
    else return false;
    return true;
  };
  return extra;
}

/* Video and sound */

const toVtt = (s: string) => `WEBVTT\n\n${s.replace(/\r/g, "").replace(/(\d\d:\d\d:\d\d),(\d{3})/g, "$1.$2")}`;

function media(box: HTMLElement, i: Seen, full: boolean): Extra {
  const film = isFilm(i);
  const p = player({ src: convertFileSrc(i.path), film, art: thumb(i.path, 512, i.time), spot: `at:${i.path}`, compact: !full });
  const v = p.media;
  const bad = () => still(box, i, film ? "This video format isn't supported here" : "This sound format isn't supported here", "Its own program may be able to play it");
  v.onerror = () => box.isConnected && bad();
  v.addEventListener("loadedmetadata", () => {
    // Sound without a picture means Windows lacks the decoder for it.
    if (film && !v.videoWidth) return bad();
    if (film) box.dispatchEvent(new CustomEvent("meta", { detail: `${v.videoWidth} × ${v.videoHeight}`, bubbles: true }));
  });
  box.classList.toggle("film", film);
  box.append(p.root);
  if (film) subtitles(v, i);
  if (!film || !full) return { key: p.key, playing: p.playing };
  const t = trimmer(p, i.path);
  return { key: (e) => t.key(e) || p.key(e), playing: p.playing, back: t.close, tools: [tool("Trim or compress (X)", '<circle cx="4.500" cy="12" r="1.800"/><circle cx="11.500" cy="12" r="1.800"/><path d="m5.500 10.400 5-7.900M10.500 10.400l-5-7.900"/>', t.toggle)] };
}
async function subtitles(v: HTMLVideoElement, i: Seen) {
  const stem = i.path.replace(/\.[^.\\]+$/, "");
  for (const e of [".srt", ".vtt"]) {
    const t = await peek(stem + e, 4 << 20).catch(() => null);
    if (!t) continue;
    const track = document.createElement("track");
    Object.assign(track, { kind: "subtitles", label: "Subtitles", default: true, src: URL.createObjectURL(new Blob([e === ".srt" ? toVtt(t) : t], { type: "text/vtt" })) });
    return v.append(track);
  }
}

/* Documents */

/** Wraps long text once it is cheap to do so; code colouring only when small. */
async function coloured(t: string, lang: string) {
  const pre = el("pre", "code");
  if (t.length > 200_000) {
    pre.textContent = t;
    return pre;
  }
  const { default: hl } = await import("highlight.js/lib/common");
  const l = hl.getLanguage(lang) ? lang : "";
  if (l) pre.innerHTML = hl.highlight(t, { language: l, ignoreIllegals: true }).value;
  else pre.textContent = t;
  return pre;
}
const LANG: Record<string, string> = { txt: "", log: "", csv: "", mjs: "js", cjs: "js", vue: "html", svelte: "html", ps1: "powershell", bat: "dos", cmd: "dos", toml: "ini", conf: "ini", h: "cpp", hpp: "cpp", htm: "html", jsonc: "json" };

async function text(box: HTMLElement, i: Seen): Promise<Extra> {
  const t = await peek(i.path, 1 << 20);
  if (t === null) {
    still(box, i, "No preview for this type of file");
    return {};
  }
  box.classList.add("fill");
  const e = ext(i.name);
  let shown = t;
  if (e === "json") {
    try {
      shown = JSON.stringify(JSON.parse(t), null, 2);
    } catch {}
  }
  box.append(t ? await coloured(shown, LANG[e] ?? e) : say("This file is empty"));
  return { meta: i.size > 1 << 20 ? "first 1 MB shown" : `${num.format(t.split("\n").length)} lines`, tools: [button("Copy text", "btn flat", () => navigator.clipboard.writeText(t).then(() => toast("Text copied")))] };
}

/** Resolves a relative address such as ../img/a.png against a folder. */
function beside(dir: string, rel: string) {
  const out = dir.split("\\");
  for (const part of decodeURIComponent(rel.split(/[?#]/)[0]).split(/[\\/]/)) {
    if (part === "..") out.length > 1 && out.pop();
    else if (part && part !== ".") out.push(part);
  }
  return out.join("\\");
}
async function markdown(box: HTMLElement, i: Seen, t: string) {
  const [{ marked }, { default: purify }] = await Promise.all([import("marked"), import("dompurify")]);
  const page = el("article", "paper");
  // Raw HTML in the file is cleaned, and its ids are kept apart from Glide's own.
  page.innerHTML = purify.sanitize(await marked.parse(t), { FORBID_TAGS: ["style", "form"], FORBID_ATTR: ["style", "class"], SANITIZE_NAMED_PROPS: true });
  const dir = i.path.slice(0, i.path.lastIndexOf("\\"));
  for (const img of page.querySelectorAll("img")) {
    const s = img.getAttribute("src") ?? "";
    if (/^(https?:|data:)/i.test(s)) continue;
    img.src = convertFileSrc(beside(dir, s));
  }
  const { default: hl } = await import("highlight.js/lib/common");
  const blocks = marked.lexer(t).filter((x) => x.type === "code") as { lang?: string }[];
  page.querySelectorAll<HTMLElement>("pre > code").forEach((c, k) => {
    const l = blocks[k]?.lang?.split(/\s/)[0] ?? "";
    if (l && hl.getLanguage(l)) c.innerHTML = hl.highlight(c.textContent ?? "", { language: l, ignoreIllegals: true }).value;
  });
  box.append(page);
}

async function word(box: HTMLElement, i: Seen): Promise<Extra> {
  const [{ renderAsync }, data] = await Promise.all([import("docx-preview"), fetch(`${convertFileSrc(i.path)}?t=${i.time}`).then((r) => r.blob())]);
  const page = el("div", "docx-host");
  await renderAsync(data, page, page, { inWrapper: true, renderAltChunks: false, useBase64URL: true });
  box.classList.add("fill");
  box.append(page);
  const fit = () => {
    const w = page.querySelector<HTMLElement>("section.docx")?.offsetWidth ?? 800;
    page.style.zoom = String(Math.min(1, (box.clientWidth - 24) / w));
  };
  new ResizeObserver(fit).observe(box);
  return {};
}

async function font(box: HTMLElement, i: Seen): Promise<Extra> {
  const f = await new FontFace("Seen", `url("${convertFileSrc(i.path)}")`).load();
  document.fonts.forEach((x) => x.family === "Seen" && document.fonts.delete(x));
  document.fonts.add(f);
  const p = el("div", "specimen");
  p.append(el("div", "huge", "Ag"), el("div", "", "ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz 0123456789 &?!@%"), ...[32, 22, 16].map((s) => Object.assign(el("div", "", "The quick brown fox jumps over the lazy dog"), { style: `font-size:${s}px` })));
  box.classList.add("fill");
  box.append(p);
  return {};
}

async function archive(box: HTMLElement, i: Seen): Promise<Extra> {
  const [names, more] = await invoke<[string[], boolean]>("archive_list", { path: i.path });
  const list = el("div", "names");
  list.append(...names.slice(0, 2000).map((n) => el("div", /[\\/]$/.test(n) ? "cut strong" : "cut", n)));
  box.classList.add("fill");
  box.append(list);
  return { meta: `${more ? "more than " : ""}${num.format(names.length)} items inside` };
}

/* Tables */

function parse(t: string): string[][] {
  const head = t.slice(0, 5000).split("\n", 5).join("\n");
  const sep = [",", ";", "\t", "|"].map((c) => [c, head.split(c).length] as const).sort((a, b) => b[1] - a[1])[0][0];
  const rows: string[][] = [];
  let [row, cell, quoted]: [string[], string, boolean] = [[], "", false];
  for (let k = 0; k < t.length; k++) {
    // Lines without quotes, which is most of them, need no care.
    if (!cell && !row.length && !quoted) {
      let end = t.indexOf("\n", k);
      if (end < 0) end = t.length;
      const l = t.slice(k, end);
      if (!l.includes('"')) {
        rows.push((l.endsWith("\r") ? l.slice(0, -1) : l).split(sep));
        k = end;
        continue;
      }
    }
    const c = t[k];
    if (quoted) {
      if (c !== '"') {
        let end = t.indexOf('"', k);
        if (end < 0) end = t.length;
        cell += t.slice(k, end);
        k = end - 1;
      }
      else if (t[k + 1] === '"') (cell += c), k++;
      else quoted = false;
    } else if (c === '"' && !cell) quoted = true;
    else if (c === sep) row.push(cell), (cell = "");
    else if (c === "\n") row.push(cell.replace(/\r$/, "")), rows.push(row), (row = []), (cell = "");
    else {
      const from = k;
      while (k + 1 < t.length && t[k + 1] !== sep && t[k + 1] !== "\n") k++;
      cell += t.slice(from, k + 1);
    }
  }
  if (cell || row.length) row.push(cell), rows.push(row);
  return rows;
}
async function csv(box: HTMLElement, i: Seen): Promise<Extra> {
  const rows = parse((await peek(i.path, 8 << 20)) ?? "");
  const t = table(box, rows);
  return { meta: i.size > 8 << 20 ? `first ${num.format(rows.length)} rows` : `${num.format(rows.length)} rows`, tools: [t] };
}
async function sheet(box: HTMLElement, i: Seen): Promise<Extra> {
  const load = (index: number) => invoke<{ names: string[]; rows: string[][]; total: number }>("sheet", { path: i.path, index });
  const first = await load(0);
  const body = el("div", "sheetbody");
  const bar = el("div", "sheets");
  const find = el("span");
  const show = (s: typeof first, k: number) => {
    body.replaceChildren();
    find.replaceChildren(table(body, s.rows));
    [...bar.children].forEach((b, n) => b.classList.toggle("on", n === k));
  };
  bar.append(...first.names.map((n, k) => button(n, "sheet-tab", async () => show(await load(k), k))));
  box.classList.add("fill", "column");
  box.append(body, bar);
  bar.hidden = first.names.length < 2;
  show(first, 0);
  return { meta: first.total > first.rows.length ? `first ${num.format(first.rows.length)} of ${num.format(first.total)} rows` : `${num.format(first.total)} rows`, tools: [find] };
}
const column = (n: number): string => (n < 26 ? "" : column(Math.floor(n / 26) - 1)) + String.fromCharCode(65 + (n % 26));

/** Draws only the rows on screen. Returns a filter box. */
function table(box: HTMLElement, all: string[][]) {
  const H = 27;
  const wide = all.slice(0, 200).reduce((n, r) => Math.max(n, r.length), 1);
  const widths = Array.from({ length: wide }, (_, c) => Math.max(64, Math.min(320, 22 + 7.3 * all.slice(0, 120).reduce((n, r) => Math.max(n, r[c]?.length ?? 0), 0))));
  const cols = `54px ${widths.map((w) => `${w}px`).join(" ")}`;
  const across = 54 + widths.reduce((a, b) => a + b, 0);
  let rows = all.map((r, n) => [n, r] as const);
  const scroll = el("div", "table");
  scroll.tabIndex = 0;
  const head = el("div", "tr th");
  const space = el("div");
  space.style.cssText = `position:relative;width:${across}px`;
  head.style.cssText = `grid-template-columns:${cols};width:${across}px`;
  head.append(el("span"), ...widths.map((_, c) => el("span", "", column(c))));
  scroll.append(head, space);
  const numeric = /^-?[\d,. ]+%?$/;
  const draw = () => {
    const a = Math.max(0, Math.floor(scroll.scrollTop / H) - 6);
    const b = Math.min(rows.length, a + Math.ceil(scroll.clientHeight / H) + 14);
    space.style.height = `${rows.length * H}px`;
    space.replaceChildren(
      ...rows.slice(a, b).map(([n, r], k) => {
        const t = el("div", "tr");
        t.style.cssText = `grid-template-columns:${cols};top:${(a + k) * H}px;width:${across}px`;
        t.append(el("span", "n", String(n + 1)), ...widths.map((_, c) => Object.assign(el("span", numeric.test(r[c] ?? "") ? "cut r" : "cut", r[c] ?? ""), { title: (r[c]?.length ?? 0) > 30 ? r[c] : "" })));
        return t;
      }),
    );
  };
  scroll.onscroll = draw;
  new ResizeObserver(draw).observe(scroll);
  box.classList.add("fill");
  box.append(scroll);
  const f = el("input", "filter") as HTMLInputElement;
  f.placeholder = "Filter rows";
  f.spellcheck = false;
  f.oninput = () => {
    const q = f.value.toLowerCase();
    rows = all.map((r, n) => [n, r] as const).filter(([n, r]) => !q || n === 0 || r.some((c) => c.toLowerCase().includes(q)));
    scroll.scrollTop = 0;
    draw();
  };
  return f;
}
