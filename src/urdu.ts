/** Urdu in pictures. Windows can't read it, so Tesseract does, on this PC. */
import type { PSM, Worker } from "tesseract.js";
import { clear, readWords, study, toLines, type Box, type Line } from "./words";

const home = new URL("ocr", location.href).href;
let reader: Promise<Worker> | null = null;
let last: Promise<unknown> = Promise.resolve();
let rest = 0;
const start = async () => {
  const { createWorker } = await import("tesseract.js");
  return createWorker("urd", 1, { workerPath: `${home}/worker.js`, corePath: `${home}/core.js`, langPath: home, workerBlobURL: false, gzip: false, cacheMethod: "none" });
};
const shared = (a: Box, b: Box) => {
  const w = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
  const h = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y);
  return w > 0 && h > 0 ? (w * h) / Math.min(a.w * a.h, b.w * b.h) : 0;
};
/** Other writing and patterns come out as digits, marks and single letters. */
function isUrdu(t: string, sure: number, least: number) {
  const letters = t.match(/[\u0621-\u064a\u066e-\u06d3]/g)?.length ?? 0;
  const words = t.split(" ").filter((w) => /[\u0621-\u064a\u066e-\u06d3]/.test(w)).length;
  // Nobody writes digits inside a word.
  if (/[\u0621-\u064a\u066e-\u06d3][\d\u0660-\u0669\u06f0-\u06f9]|[\d\u0660-\u0669\u06f0-\u06f9][\u0621-\u064a\u066e-\u06d3]/.test(t)) return false;
  return letters > 2 && (sure >= 80 || (sure >= least && letters / t.replace(/ /g, "").length > 0.7 && letters / words > 2.2));
}
export interface Found extends Line { sure: number }
/** Whether two readings have most letters in common, in the same order. */
function alike(a: string, b: string) {
  let row = new Array<number>(b.length + 1).fill(0);
  for (const c of a) {
    const next = [0];
    for (let j = 1; j <= b.length; j++) next[j] = c === b[j - 1] ? row[j - 1] + 1 : Math.max(row[j], next[j - 1]);
    row = next;
  }
  return row[b.length] > Math.max(a.length, b.length) * 0.6;
}
/** Letters on an even background, not a pattern taken for letters. */
function plain(pic: HTMLCanvasElement, r: Box, W: number, H: number) {
  const [kx, ky, d] = [pic.width / W, pic.height / H, 4];
  const [x, y] = [Math.max(0, Math.floor(r.x * kx) - d), Math.max(0, Math.floor(r.y * ky) - d)];
  const [w, h] = [Math.min(pic.width, Math.ceil((r.x + r.w) * kx) + d) - x, Math.min(pic.height, Math.ceil((r.y + r.h) * ky) + d) - y];
  return w > 8 && h > 8 && !!study(pic.getContext("2d")!.getImageData(x, y, w, h), { x: 2, y: 2, w: w - 4, h: h - 4 })?.smooth;
}

/** The Urdu lines of a picture, with places for a picture of `W` by `H`. */
export function urdu(pic: HTMLCanvasElement, W: number, H: number): Promise<Found[]> {
  const run = last.then(() => read(pic, W, H));
  last = run.catch(() => {});
  return run;
}
async function read(pic: HTMLCanvasElement, W: number, H: number) {
  clearTimeout(rest);
  const w = await (reader ??= start());
  const all: (Found & { way: number })[] = [];
  const fit = Math.min(1, 2400 / Math.max(pic.width, pic.height));
  const clean = [true, false].flatMap((l) => clear(pic, l) ?? []);
  const ways: [HTMLCanvasElement, number, string][] = [[pic, fit, "3"], [pic, fit, "6"], [pic, fit * 0.6, "6"], ...clean.flatMap((c): [HTMLCanvasElement, number, string][] => [[c, 1, "3"], [c, 1, "6"]])];
  try {
    // No single way finds every line, so what is surest of all is taken.
    for (const [n, [from, k, way]] of ways.entries()) {
      const c = Object.assign(document.createElement("canvas"), { width: Math.max(1, Math.round(from.width * k)), height: Math.max(1, Math.round(from.height * k)) });
      const g = c.getContext("2d")!;
      g.fillStyle = "#fff";
      g.fillRect(0, 0, c.width, c.height);
      g.imageSmoothingQuality = "high";
      g.drawImage(from, 0, 0, c.width, c.height);
      await w.setParameters({ tessedit_pageseg_mode: way as PSM });
      const { data } = await w.recognize(c, {}, { blocks: true, text: false });
      for (const l of (data.blocks ?? []).flatMap((b) => b.paragraphs.flatMap((p) => p.lines))) {
        const text = l.text.replace(/[\u200c-\u200f\u202a-\u202e\u2066-\u2069]/g, "").replace(/\s+/g, " ").trim();
        const [x, y] = [W / c.width, H / c.height];
        if (isUrdu(text, l.confidence, from === pic ? 35 : 20)) all.push({ way: n, id: 0, text, sure: l.confidence, r: { x: l.bbox.x0 * x, y: l.bbox.y0 * y, w: (l.bbox.x1 - l.bbox.x0) * x, h: (l.bbox.y1 - l.bbox.y0) * y } });
      }
    }
  } finally {
    // It takes a fair amount of memory, so it doesn't stay for long.
    rest = setTimeout(() => (reader?.then((r) => r.terminate()), (reader = null)), 60_000);
  }
  const out: Found[] = [];
  for (const l of all.sort((a, b) => b.sure - a.sure)) {
    if (out.some((o) => shared(o.r, l.r) > 0.3)) continue;
    // In a photo or a pattern, a doubtful line has to be read the same way twice.
    if (l.sure < 80 && !all.some((o) => o.way !== l.way && shared(o.r, l.r) > 0.5 && alike(o.text, l.text)) && (l.sure < 35 || !plain(pic, l.r, W, H))) continue;
    out.push({ id: 100_000 + out.length, text: l.text, sure: l.sure, r: l.r });
  }
  return out;
}

/** Whether what Windows read makes sense. From Urdu it makes loose capitals and marks. */
const sound = (t: string) => {
  const w = t.split(" ");
  return /[\u0600-\u06ff]/.test(t) || w.filter((x) => /^[("']?([\p{L}]?[\p{Ll}]{2,}|\p{Lu}{3,}|[$€£]?\d[\d:.,/%-]*)[)"'.,:;!?]*$/u.test(x)).length >= w.length / 2;
};
/** Real words in Latin letters, which Windows reads better. */
const latin = (t: string) => sound(t) && /(^|\s)\p{Lu}?\p{Ll}{3,}/u.test(t);
/** Both readings as one, in the order they stand on the picture. The same list when there is no Urdu. */
export function merge(lines: Line[], more: Found[]): Line[] {
  const add = more.filter((u) => !lines.some((l) => shared(l.r, u.r) > 0.3 && (u.sure >= 80 ? latin(l.text) : sound(l.text))));
  if (!add.length) return lines;
  return [...lines.filter((l) => !add.some((u) => shared(l.r, u.r) > 0.3)), ...add].sort((a, b) => a.r.y - b.r.y);
}

const letters = (t: string) => t.match(/[\p{L}\d]/gu)?.length ?? 0;
/** Lines Windows missed, or read only in part, because a photo is behind them. The same list when there are none. */
function better(lines: Line[], more: Line[]) {
  for (const m of more) {
    if (letters(m.text) < 3 || !sound(m.text)) continue;
    const old = lines.filter((l) => shared(l.r, m.r) > 0.3);
    if (old.length ? letters(m.text) <= old.reduce((n, l) => n + letters(l.text), 0) : !latin(m.text)) continue;
    lines = [...lines.filter((l) => !old.includes(l)), m].sort((a, b) => a.r.y - b.r.y);
  }
  return lines;
}
async function onPhotos(pic: HTMLCanvasElement, W: number, H: number) {
  const out: Line[] = [];
  for (const light of [true, false]) {
    const c = clear(pic, light);
    if (c) out.push(...toLines(await readWords(c), W, H).map((l) => ({ ...l, id: l.id + (light ? 50_000 : 60_000) })));
  }
  return out;
}
/** Looks again for what is harder to read. Gives what adds it to the lines known by then, where `may` lets it. */
export async function deeper(pic: HTMLCanvasElement, W: number, H: number) {
  const none = (e: unknown) => (console.error(e), []);
  const [photo, other] = await Promise.all([onPhotos(pic, W, H).catch(none), urdu(pic, W, H).catch(none)]);
  return (lines: Line[], may: (r: Box) => boolean = () => true) => merge(better(lines, photo.filter((l) => may(l.r))), other.filter((l) => may(l.r)));
}
