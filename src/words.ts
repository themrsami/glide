/** Words in a picture that can be changed. Windows says what a line reads and
 *  where it is; here its colour, size and font are worked out from the pixels,
 *  and which pixels are letters, so only those have to go. */
import { invoke } from "@tauri-apps/api/core";

export interface Box { x: number; y: number; w: number; h: number }
export interface Line { id: number; text: string; r: Box; /** Up to 100, for Urdu only. */ sure?: number }
/** A word as Windows reads it, in parts of the picture's width and height. */
export interface Read { t: string; x: number; y: number; w: number; h: number }
export interface Type { font: string; weight: number; italic: boolean; rtl: boolean; size: number; /** Between letters, in parts of the size. */ space: number; /** Where the text starts: its right end when it runs that way. */ x: number; base: number }
export interface Study { /** Letters and their soft edges. */ mask: Uint8Array; /** Even enough to be filled in without looking for matching pieces. */ smooth: boolean; colour: string; ink: Box; cover: Uint8Array }

const FONTS = ["Segoe UI", "Arial", "Calibri", "Roboto", "Inter", "Verdana", "Tahoma", "Trebuchet MS", "Bahnschrift", "Times New Roman", "Georgia", "Cambria", "Consolas", "Courier New", "Impact", "Comic Sans MS"];
const URDU = ["Jameel Noori Nastaleeq", "Alvi Nastaleeq", "Urdu Typesetting", "Noto Nastaliq Urdu", "Urdu Naskh Asiatype", "Nafees Web Naskh", "Arabic Typesetting", "Traditional Arabic"];
const clampTo = (v: number, a: number, b: number) => Math.max(a, Math.min(b, v));
const there = new Map<string, boolean>();
/** A font this PC lacks would be drawn with another one, and win under the wrong name. */
function installed(f: string) {
  let yes = there.get(f);
  if (yes === undefined) {
    const g = area(1, 1).getContext("2d")!;
    const wide = (font: string) => ((g.font = `40px ${font}`), g.measureText("mwil@ آباد میں").width);
    yes = ["monospace", "serif"].some((o) => wide(`"${f}", ${o}`) !== wide(o));
    there.set(f, yes);
  }
  return yes;
}
const area = (w: number, h: number) => Object.assign(document.createElement("canvas"), { width: Math.max(1, Math.round(w)), height: Math.max(1, Math.round(h)) });

export const toLines = (l: Read[][], W: number, H: number): Line[] =>
  l.filter((x) => x.some((w) => w.t.trim())).map((x, id) => {
    const [x0, y0] = [Math.min(...x.map((w) => w.x)) * W, Math.min(...x.map((w) => w.y)) * H];
    const [x1, y1] = [Math.max(...x.map((w) => w.x + w.w)) * W, Math.max(...x.map((w) => w.y + w.h)) * H];
    return { id, text: x.map((w) => w.t).join(" "), r: { x: x0, y: y0, w: x1 - x0, h: y1 - y0 } };
  });

/** Reads what a canvas shows now. */
export async function readWords(pic: HTMLCanvasElement) {
  const k = Math.min(1, 4000 / Math.max(pic.width, pic.height));
  const c = area(pic.width * k, pic.height * k);
  const g = c.getContext("2d")!;
  g.fillStyle = "#fff";
  g.fillRect(0, 0, c.width, c.height);
  g.imageSmoothingQuality = "high";
  g.drawImage(pic, 0, 0, c.width, c.height);
  const b = await new Promise<Blob | null>((ok) => c.toBlob(ok, "image/jpeg", 0.95));
  if (!b) throw "This picture is too large to read";
  return invoke<Read[][]>("read_picture", new Uint8Array(await b.arrayBuffer()));
}

/** Only the white or only the black of a picture, as black on white: words on a photo can be read then. Null when there is too little or too much of it. */
export function clear(pic: HTMLCanvasElement, light: boolean) {
  const k = Math.min(1, 2400 / Math.max(pic.width, pic.height));
  const c = area(pic.width * k, pic.height * k);
  const g = c.getContext("2d", { willReadFrequently: true })!;
  g.imageSmoothingQuality = "high";
  g.drawImage(pic, 0, 0, c.width, c.height);
  const img = g.getImageData(0, 0, c.width, c.height);
  const d = img.data;
  let n = 0;
  for (let p = 0; p < d.length; p += 4) {
    const ink = d[p + 3] < 128 ? 0 : light ? (Math.min(d[p], d[p + 1], d[p + 2]) - 195) / 35 : (70 - Math.max(d[p], d[p + 1], d[p + 2])) / 35;
    if (ink > 0.5) n++;
    d[p] = d[p + 1] = d[p + 2] = 255 * (1 - Math.max(0, Math.min(1, ink)));
    d[p + 3] = 255;
  }
  if (n < c.width * c.height * 0.0004 || n > c.width * c.height * 0.35) return null;
  g.putImageData(img, 0, 0);
  return c;
}

/** The cut that parts small and large values best (Otsu). */
function halfway(hist: Uint32Array) {
  const total = hist.reduce((a, n) => a + n, 0);
  const sum = hist.reduce((a, n, v) => a + n * v, 0);
  let [n0, s0, best, cut] = [0, 0, 0, 0];
  hist.forEach((n, v) => {
    n0 += n;
    s0 += n * v;
    if (!n0 || n0 === total) return;
    const gap = n0 * (total - n0) * (s0 / n0 - (sum - s0) / (total - n0)) ** 2;
    if (gap > best) (best = gap), (cut = v);
  });
  return cut;
}
const median = (l: number[]) => l.sort((a, b) => a - b)[l.length >> 1];

/** Tells letters from what is behind them, inside `b`. Null when nothing stands out. */
export function study(img: ImageData, b: Box): Study | null {
  const { data: d, width: W, height: H } = img;
  const each = (f: (k: number, x: number, y: number) => void) => {
    for (let y = b.y; y < b.y + b.h; y++) for (let x = b.x; x < b.x + b.w; x++) f(y * W + x, x, y);
  };
  // What is behind the letters, from a thin rim around them: one colour, or one that changes evenly.
  let rim: number[] = [];
  for (let y = Math.max(0, b.y - 2); y < Math.min(H, b.y + b.h + 2); y++)
    for (let x = Math.max(0, b.x - 2); x < Math.min(W, b.x + b.w + 2); x++)
      if (x < b.x + 1 || y < b.y + 1 || x >= b.x + b.w - 1 || y >= b.y + b.h - 1) rim.push(y * W + x);
  const fit = (l: number[]) => {
    const mean = (f: (k: number) => number) => l.reduce((a, k) => a + f(k), 0) / l.length;
    const [cx, cy] = [mean((k) => k % W), mean((k) => Math.floor(k / W))];
    const [xx, yy] = [mean((k) => (k % W - cx) ** 2) || 1, mean((k) => (Math.floor(k / W) - cy) ** 2) || 1];
    const v = [0, 1, 2].map((c) => [mean((k) => d[k * 4 + c]), mean((k) => (k % W - cx) * d[k * 4 + c]) / xx, mean((k) => (Math.floor(k / W) - cy) * d[k * 4 + c]) / yy]);
    return (k: number, c: number) => v[c][0] + v[c][1] * (k % W - cx) + v[c][2] * (Math.floor(k / W) - cy);
  };
  let paper = fit(rim);
  const off = (k: number) => Math.hypot(d[k * 4] - paper(k, 0), d[k * 4 + 1] - paper(k, 1), d[k * 4 + 2] - paper(k, 2));
  // Once more without what doesn't belong, such as a letter that touches the rim.
  const uneven = median(rim.map(off));
  // Over a photo no single colour lies behind. White or black letters stand out by themselves there.
  let tone: ((k: number) => number) | null = null;
  if (uneven >= 8) {
    let most = b.w * b.h * 0.04;
    for (const t of [(k: number) => (Math.min(d[k * 4], d[k * 4 + 1], d[k * 4 + 2]) - 170) / 70, (k: number) => (85 - Math.max(d[k * 4], d[k * 4 + 1], d[k * 4 + 2])) / 60]) {
      let n = 0;
      each((k) => t(k) > 0.5 && n++);
      if (n > most && n < b.w * b.h * 0.6 && rim.filter((k) => t(k) > 0.5).length < rim.length * 0.05) (most = n), (tone = t);
    }
  }
  const most = Math.max(12, 2 * uneven);
  rim = rim.filter((k) => off(k) <= most);
  paper = fit(rim);

  const hist = new Uint32Array(600);
  each((k) => hist[Math.min(599, Math.floor(off(k)))]++);
  const cut = Math.max(24, halfway(hist));
  const stands: number[] = [];
  each((k) => (tone ? tone(k) > 0.5 : off(k) > cut) && stands.push(k));
  if (!stands.length) return null;
  // The colour most of it has is the ink. Spots that differ the other way are not letters.
  const bin = (k: number) => ((d[k * 4] >> 5) << 6) | ((d[k * 4 + 1] >> 5) << 3) | (d[k * 4 + 2] >> 5);
  const bins = new Uint32Array(512);
  stands.forEach((k) => bins[bin(k)]++);
  const top = bins.indexOf(Math.max(...bins));
  const main = stands.filter((k) => bin(k) === top);
  let tint = [0, 1, 2].map((c) => median(main.map((k) => d[k * 4 + c])));
  const share = (k: number) => {
    if (tone) return tone(k);
    let [a, n] = [0, 0];
    for (let c = 0; c < 3; c++) {
      const p = paper(k, c);
      a += (d[k * 4 + c] - p) * (tint[c] - p);
      n += (tint[c] - p) ** 2;
    }
    return n ? a / n : 0;
  };
  // The middle of the strokes has the full colour; the edges are mixed.
  const sure = stands.map((k) => [k, share(k)]).filter((x) => x[1] > 0.5).sort((p, q) => p[1] - q[1]);
  const heart = sure.slice(Math.floor(sure.length * 0.8), Math.max(1, Math.ceil(sure.length * 0.97))).map((x) => x[0]);
  if (heart.length) tint = [0, 1, 2].map((c) => median(heart.map((k) => d[k * 4 + c])));
  const colour = `#${tint.map((v) => v.toString(16).padStart(2, "0")).join("")}`;

  const [mask, r] = [new Uint8Array(W * H), clampTo(Math.round(b.h * 0.035), 2, 5)];
  const spread = (l: number[]) => {
    mask.fill(0);
    for (const k of l) {
      const [x, y] = [k % W, Math.floor(k / W)];
      for (let j = Math.max(0, y - r); j <= Math.min(H - 1, y + r); j++) mask.fill(1, j * W + Math.max(0, x - r), j * W + Math.min(W - 1, x + r) + 1);
    }
  };
  spread(stands);
  let [rough, n] = [0, 0];
  each((k, x) => {
    if (x + 1 >= W || mask[k] || mask[k + 1]) return;
    rough += Math.abs(d[k * 4] - d[k * 4 + 4]) + Math.abs(d[k * 4 + 1] - d[k * 4 + 5]) + Math.abs(d[k * 4 + 2] - d[k * 4 + 6]);
    n += 3;
  });
  const smooth = n > 0 && rough / n < 4 && uneven < 8;

  const raw = new Uint8Array(W * H);
  each((k) => share(k) > 0.5 && (raw[k] = 1));
  let [x0, y0, x1, y1] = [W, H, -1, -1];
  const inks: number[] = [];
  each((k, x, y) => {
    if (!raw[k]) return;
    let near = 0;
    for (let j = Math.max(0, y - 1); j <= Math.min(H - 1, y + 1); j++) for (let i = Math.max(0, x - 1); i <= Math.min(W - 1, x + 1); i++) near += raw[j * W + i];
    if (near < (smooth ? 2 : 5)) return; // a speck
    inks.push(k);
    (x0 = Math.min(x0, x)), (y0 = Math.min(y0, y)), (x1 = Math.max(x1, x)), (y1 = Math.max(y1, y));
  });
  if (!inks.length) return null;
  if (!smooth) spread(inks);
  const ink = { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1 };
  const cover = new Uint8Array(ink.w * ink.h);
  for (let y = 0; y < ink.h; y++) for (let x = 0; x < ink.w; x++) cover[y * ink.w + x] = Math.max(0, Math.min(1, share((y + y0) * W + x + x0))) * 255;
  return { mask, smooth, colour, ink, cover };
}

/** Fills the marked pixels from the nearest ones on all four sides. */
export function smoothOver(img: ImageData, mask: Uint8Array) {
  const { data: d, width: W, height: H } = img;
  const sums = new Float32Array(W * H * 4);
  const share = new Float32Array(W * H);
  const sweep = (from: number, step: number, len: number) => {
    let last = -1;
    for (let i = 0, k = from, far = 0; i < len; i++, k += step) {
      if (!mask[k]) (last = k), (far = 0);
      else if (last >= 0) {
        const g = 1 / ++far ** 2;
        share[k] += g;
        for (let c = 0; c < 4; c++) sums[k * 4 + c] += d[last * 4 + c] * g;
      }
    }
  };
  for (let y = 0; y < H; y++) sweep(y * W, 1, W), sweep(y * W + W - 1, -1, W);
  for (let x = 0; x < W; x++) sweep(x, W, H), sweep((H - 1) * W + x, -W, H);
  for (let k = 0; k < W * H; k++) if (mask[k] && share[k]) for (let c = 0; c < 4; c++) d[k * 4 + c] = Math.round(sums[k * 4 + c] / share[k]);
}

export const face = (t: Pick<Type, "font" | "weight" | "italic">, px: number) => `${t.italic ? "italic " : ""}${t.weight} ${px}px ${t.font}`;

/** Letters written from right to left. */
const RTL = /[\u0590-\u08ff\ufb1d-\ufefc]/;
/** Where the words of a line are: its widest gaps lie between them. */
function spans({ ink, cover }: Study, words: number): [number, number][] {
  const gaps: [number, number][] = [];
  for (let x = 0, from = -1; x < ink.w; x++) {
    let empty = true;
    for (let y = 0; y < ink.h && empty; y++) empty = cover[y * ink.w + x] < 90;
    if (empty && from < 0) from = x;
    if (!empty && from >= 0) gaps.push([from, x]), (from = -1);
  }
  if (gaps.length < words - 1) return [];
  const cuts = gaps.sort((a, b) => b[1] - b[0] - (a[1] - a[0])).slice(0, words - 1).sort((a, b) => a[0] - b[0]);
  return Array.from({ length: words }, (_, k) => [k ? cuts[k - 1][1] : 0, k < words - 1 ? cuts[k][0] : ink.w]);
}

/** The font and size that draw the same words most like they are. `loose` when the words may be misread. */
export function likeness(text: string, s: Study, loose = false): Type {
  const { ink, cover } = s;
  const rtl = RTL.test(text);
  const q = Math.min(1, 56 / ink.h, 1400 / ink.w);
  const c = area(ink.w * q + 4, ink.h * q + 4);
  const g = c.getContext("2d", { willReadFrequently: true })!;
  g.direction = rtl ? "rtl" : "ltr";
  g.textAlign = "left";
  g.textRendering = "optimizeLegibility";
  const was = area(ink.w, ink.h);
  const px = new ImageData(ink.w, ink.h);
  cover.forEach((v, k) => (px.data[k * 4 + 3] = v));
  was.getContext("2d")!.putImageData(px, 0, 0);
  g.imageSmoothingQuality = "high";
  g.drawImage(was, 2, 2, ink.w * q, ink.h * q);
  const want = g.getImageData(0, 0, c.width, c.height).data;
  // Word by word, so spaces of another width don't push everything aside.
  let words = text.split(" ").filter(Boolean);
  let where = rtl ? [] : spans(s, words.length);
  if (!where.length) (words = [text]), (where = [[0, ink.w]]);

  function look(font: string, weight: number, italic: boolean) {
    const t = { font, weight, italic, rtl };
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.clearRect(0, 0, c.width, c.height);
    g.font = face(t, 100);
    const m = g.measureText(text);
    const [up, down, left] = [m.actualBoundingBoxAscent, m.actualBoundingBoxDescent, m.actualBoundingBoxLeft];
    const tall = (100 * ink.h) / Math.max(1, up + down);
    const broad = (100 * ink.w) / Math.max(1, left + m.actualBoundingBoxRight);
    // Height is only known to a pixel, so the width may correct it that far.
    const give = 0.01 + 0.8 / ink.h;
    const size = loose ? Math.sqrt(tall * broad) : tall * Math.max(1 - give, Math.min(1 + give, broad / tall));
    const base = ink.y + (ink.h + ((up - down) * size) / 100) / 2;
    let pulled = 0;
    g.font = face(t, size);
    words.forEach((w, k) => {
      const b = g.measureText(w);
      const wide = (where[k][1] - where[k][0]) / Math.max(1, b.actualBoundingBoxLeft + b.actualBoundingBoxRight);
      pulled += (Math.abs(Math.log(wide)) * (where[k][1] - where[k][0])) / ink.w;
      g.setTransform(q * wide, 0, 0, q, 2 + (where[k][0] + b.actualBoundingBoxLeft * wide) * q, 2 + (base - ink.y) * q);
      g.fillText(w, 0, 0);
    });
    const got = g.getImageData(0, 0, c.width, c.height).data;
    let [miss, all] = [0, 1];
    for (let k = 3; k < want.length; k += 4) (miss += Math.abs(want[k] - got[k])), (all += Math.max(want[k], got[k]));
    const spare = (ink.w - ((left + m.actualBoundingBoxRight) * size) / 100) / Math.max(1, [...text].length - 1) / size;
    const x = rtl ? ink.x + ink.w - ((m.actualBoundingBoxRight - m.width) * size) / 100 : ink.x + (left * size) / 100;
    // Joined letters can't be spaced out.
    return { t: { ...t, size, space: rtl ? 0 : Math.max(-0.08, Math.min(0.25, spare)), x, base }, score: miss / all + pulled * 0.4 + (italic ? 0.02 : 0) };
  }
  const stack = (f: string) => `"${f}", "Segoe UI", sans-serif`;
  // Only Nastaliq is read this badly, and shapes of other words say nothing about the font.
  if (rtl && loose) return look(stack(URDU.slice(0, 4).find(installed) ?? "Segoe UI"), 400, false).t;
  const upright = ["Segoe UI", ...(rtl ? [...URDU, "Arial", "Tahoma", "Times New Roman"] : FONTS.slice(1)).filter(installed)].flatMap((f) => [400, 600, 700, 300].map((w) => look(stack(f), w, false))).sort((a, b) => a.score - b.score);
  const leaning = rtl ? [] : upright.slice(0, 4).map(({ t }) => look(t.font, t.weight, true));
  return [...upright.slice(0, 1), ...leaning].sort((a, b) => a.score - b.score)[0].t;
}
