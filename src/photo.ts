/** Editing a photo. The picture itself is never touched: a state says what was
 *  done, in the picture's own pixels, and everything is drawn from that. So
 *  undo is instant, and light or crop can still be changed later. */
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { camera, withCamera } from "./exif";
import { button, el, toast } from "./jobs";
import { better, develop, isPlain, Lamp, PLAIN, sharpStep, type Light } from "./light";
import { leave, saveFile, stamp } from "./save";
import { ext, tool, type Extra, type Seen } from "./view";
import { BRUSHES, dab, type Brush, type Stroke } from "./retouch";
import { face, likeness, readWords, smoothOver, study, toLines, type Line, type Type } from "./words";

type Pt = [x: number, y: number];
interface Rect { x: number; y: number; w: number; h: number }
/** Changes to the pixels: something hidden, or a piece filled in by Remove. */
type Patch = { how: "patch"; pic: HTMLCanvasElement; x: number; y: number; /** The line of text that was here. */ line?: number };
type Fix = { how: "blur" | "pixels" | "solid"; area: Pt[] } | Patch;
interface Mark { id: number; kind: "pen" | "marker" | "shape" | "text"; pts: Pt[]; closed?: boolean; colour: string; width: number; text?: string; turn?: number; flip?: boolean; /** Text in place of a line of the picture, in letters like its own. */ type?: Pick<Type, "font" | "weight" | "italic" | "space" | "rtl">; line?: number }
interface State {
  turn: number; angle: number; flip: boolean;
  /** Measured from the middle of the picture, after turning. */
  crop: Rect;
  /** The crop was not drawn by hand, so it follows the straightening. */
  auto: boolean;
  light: Light; fixes: Fix[]; marks: Mark[];
}
type Tool = "crop" | "light" | "draw" | "words" | "hide" | "retouch" | "remove";

const FACE = '"Hanken Grotesk Variable", "Segoe UI", sans-serif';
const INKS = ["#b5472f", "#d9962b", "#2c5b60", "#3f6ea3", "#1d2b2d", "#ffffff"];
const SHAPES: [string, number][] = [["Free", 0], ["Original", -1], ["Square", 1], ["4:3", 4 / 3], ["3:2", 3 / 2], ["16:9", 16 / 9]];
const SLIDERS: [keyof Light, string, boolean?][] = [["light", "Light"], ["contrast", "Contrast"], ["high", "Bright parts"], ["shadow", "Dark parts"], ["warm", "Warmth"], ["colour", "Colour"], ["sharp", "Sharpness", true], ["edge", "Dark edges", true]];
const LOOKS: [string, Partial<Light>][] = [["None", {}], ["Vivid", { contrast: 0.22, colour: 0.35, shadow: 0.1 }], ["Soft", { contrast: -0.2, light: 0.1, colour: -0.12, warm: 0.12 }], ["Warm", { warm: 0.45, contrast: 0.08, colour: 0.08 }], ["Cool", { warm: -0.4, contrast: 0.1 }], ["Mono", { colour: -1, contrast: 0.18 }], ["Film", { colour: -0.25, contrast: -0.12, warm: 0.2, edge: 0.45, shadow: 0.2 }]];
const ICON: Record<Tool, [string, string]> = {
  crop: ["Crop", '<path d="M4.500 1.500v10h10M1.500 4.500h10v10"/>'],
  light: ["Light", '<circle cx="8" cy="8" r="2.800"/><path d="M8 1.500v1.700M8 12.800v1.700M1.500 8h1.700M12.800 8h1.700M3.400 3.400l1.200 1.200M11.400 11.400l1.200 1.200M3.400 12.600l1.200-1.200M11.400 4.600l1.200-1.200"/>'],
  draw: ["Draw", '<path d="m3 13 .8-3.200 7-7 2.400 2.400-7 7z"/>'],
  words: ["Edit text", '<path d="M2.500 5V2.500h8V5M6.500 2.500v10M4.800 12.500h3.400M12.500 6.500v7M11.200 6h2.600M11.200 14h2.600"/>'],
  hide: ["Hide", '<path d="M2.500 2.500h11v11h-11zM2.500 8h11M8 2.500v11"/>'],
  retouch: ["Retouch", '<path d="m3 9.500 6.500-6.500a2.500 2.500 0 0 1 3.500 3.500L6.500 13A2.500 2.500 0 0 1 3 9.500zM6.200 6.300l3.500 3.500M8 8h.01"/>'],
  remove: ["Remove", '<path d="m8.500 3 4.500 4.500-5.500 5.500H5L2.500 10.500zM5.500 6l4.500 4.500M8 13h5.500"/>'],
};
const rad = Math.PI / 180;
const clamp = (v: number, a: number, b: number) => Math.max(a, Math.min(b, v));
const canvas = (w: number, h: number) => Object.assign(document.createElement("canvas"), { width: Math.max(1, Math.round(w)), height: Math.max(1, Math.round(h)) });
const bounds = (p: Pt[]): Rect => {
  let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const [x, y] of p) (x0 = Math.min(x0, x)), (y0 = Math.min(y0, y)), (x1 = Math.max(x1, x)), (y1 = Math.max(y1, y));
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
};
const corners = (r: Rect): Pt[] => [[r.x, r.y], [r.x + r.w, r.y], [r.x + r.w, r.y + r.h], [r.x, r.y + r.h]];
const has = (b: Uint8Array, word: string, most: number) => new TextDecoder("latin1").decode(b.subarray(0, most)).includes(word);

/** Sets the letters of a text. Gives how far they stand below the middle of their line, as on a web page. */
function lettering(g: CanvasRenderingContext2D, m: Mark) {
  if (!m.type) return (g.font = `620 ${m.width}px ${FACE}`), (g.textBaseline = "middle"), 0;
  g.font = face(m.type, m.width);
  g.letterSpacing = `${m.type.space * m.width}px`;
  g.textBaseline = "alphabetic";
  g.textRendering = "optimizeLegibility"; // spaces as wide as while typing
  g.direction = m.type.rtl ? "rtl" : "ltr";
  g.textAlign = m.type.rtl ? "right" : "left";
  const b = g.measureText("x");
  return (b.fontBoundingBoxAscent - b.fontBoundingBoxDescent) / 2;
}

export async function open(i: Seen): Promise<{ pic: HTMLCanvasElement; bytes: Uint8Array | null }> {
  if (/^(heic|tiff?)$/.test(ext(i.name))) {
    const b = await invoke<ArrayBuffer>("photo_open", { path: i.path });
    const v = new DataView(b);
    const pic = canvas(v.getUint32(0, true), v.getUint32(4, true));
    pic.getContext("2d")!.putImageData(new ImageData(new Uint8ClampedArray(b, 8), pic.width, pic.height), 0, 0);
    return { pic, bytes: null };
  }
  const bytes = new Uint8Array(await (await fetch(`${convertFileSrc(i.path)}?t=${i.time}`)).arrayBuffer());
  const bmp = await createImageBitmap(new Blob([bytes]));
  const pic = canvas(bmp.width, bmp.height);
  const c = pic.getContext("2d");
  if (!c) throw "This picture is too large to edit";
  c.drawImage(bmp, 0, 0);
  bmp.close();
  return { pic, bytes };
}

/** Fills `box` with the editor. `x` is the viewer's link to what it shows; `shut` goes back to the plain view. `start` opens it at the text, with what was read already. */
export async function editPhoto(box: HTMLElement, i: Seen, x: Extra, shut: () => void, start?: { /** Places in parts of a hundred. */ lines: Line[]; /** Urdu was looked for too. */ whole: boolean; pick?: number }, /** A page of a document in place of a picture file. */ page?: { name: string; pic: HTMLCanvasElement; store: (jpeg: Uint8Array, copy: boolean) => Promise<string> }) {
  const known = page ? 0 : await stamp(i.path);
  const { pic: source, bytes } = page ? { pic: page.pic, bytes: null } : await open(i);
  if (!box.isConnected) return;
  const [W, H] = [source.width, source.height];
  const lamp = new Lamp();
  const e = page ? "jpg" : ext(i.name);
  const moving = !!bytes && ((e === "webp" && has(bytes, "ANIM", 200)) || (e === "png" && has(bytes, "acTL", 4000)));
  /** Written as what it was; other kinds become a new file beside it. */
  const same = !moving && /^(jpe?g|jfif|png|webp)$/.test(e);
  const kind = /^(jpe?g|jfif|heic|avif)$/.test(e) ? "jpeg" : same && e === "webp" ? "webp" : "png";
  const unit = Math.max(W, H) / 1000; // sizes that look the same on any photo

  const whole = (): Rect => ({ x: -W / 2, y: -H / 2, w: W, h: H });
  let s: State = { turn: 0, angle: 0, flip: false, crop: whole(), auto: true, light: { ...PLAIN }, fixes: [], marks: [] };
  let steps: State[] = [s];
  let at = 0;
  let stored = s;
  let mode: Tool = "crop";
  let ids = 0;

  /* Where things are */

  const theta = (q = s) => (q.turn * 90 + q.angle) * rad;
  /** From the picture's own pixels to the turned picture, and back. */
  const out = ([px, py]: Pt, q = s): Pt => {
    const [a, b] = [(px - W / 2) * (q.flip ? -1 : 1), py - H / 2];
    const [c, d] = [Math.cos(theta(q)), Math.sin(theta(q))];
    return [a * c - b * d, a * d + b * c];
  };
  const back = ([px, py]: Pt, q = s): Pt => {
    const [c, d] = [Math.cos(theta(q)), Math.sin(theta(q))];
    return [(px * c + py * d) * (q.flip ? -1 : 1) + W / 2, py * c - px * d + H / 2];
  };
  const inside = (r: Rect, q = s) => corners(r).every((p) => {
    const [a, b] = back(p, q);
    return a > -0.6 && b > -0.6 && a < W + 0.6 && b < H + 0.6;
  });
  const all = (q = s) => bounds(([[0, 0], [W, 0], [W, H], [0, H]] as Pt[]).map((p) => out(p, q)));
  /** The largest part of a crop, around its middle, that holds no empty corner. */
  function fitted(r: Rect, q: State): Rect {
    const [cx, cy] = [r.x + r.w / 2, r.y + r.h / 2];
    let best = r;
    for (const m of [1, 0.6, 0.3, 0]) {
      const sized = (k: number): Rect => ({ x: cx * m - (r.w * k) / 2, y: cy * m - (r.h * k) / 2, w: r.w * k, h: r.h * k });
      if (inside(sized(1), q)) return sized(1);
      let [a, b] = [0, 1];
      for (let n = 0; n < 24; n++) inside(sized((a + b) / 2), q) ? (a = (a + b) / 2) : (b = (a + b) / 2);
      best = sized(a);
      if (a > 0.35) break;
    }
    return best;
  }

  /* The stage */

  box.replaceChildren();
  box.className = "stagebox photo-edit";
  const bar = el("div", "pdf-bar");
  const options = el("div", "pdf-options ph-options");
  const body = el("div", "ph-body");
  const main = el("div", "ph-main");
  main.tabIndex = -1;
  const view = canvas(1, 1);
  const c = view.getContext("2d")!;
  const ring = el("i", "ph-ring");
  const busy = el("div", "ph-busy");
  busy.setAttribute("role", "status");
  busy.hidden = ring.hidden = true;
  const panel = el("aside", "ph-panel");
  main.append(view, ring, busy);
  body.append(main, panel);
  box.append(bar, options, body);
  let working = false;
  const work = (word: string) => ((working = !!word), (busy.hidden = !word), word && (busy.textContent = word));

  let [zoom, panX, panY] = [1, 0, 0];
  /** How the turned picture lies on the screen. */
  const lay = () => {
    const r = mode === "crop" ? all() : s.crop;
    const [w, h] = [main.clientWidth, main.clientHeight];
    const rim = mode === "crop" ? 34 : 14;
    const k = Math.max(0.001, Math.min((w - 2 * rim) / r.w, (h - 2 * rim) / r.h, Math.max(1, 220 / Math.max(r.w, r.h)))) * zoom;
    return { k, x: w / 2 + panX - (r.x + r.w / 2) * k, y: h / 2 + panY - (r.y + r.h / 2) * k };
  };
  /** The whole picture, or a page as wide as the window, from its top. */
  const home = () => {
    [zoom, panX, panY] = [1, 0, 0];
    if (!page || mode === "crop") return;
    const { k } = lay();
    zoom = clamp(Math.min(main.clientWidth - 28, 1000) / s.crop.w / k, 1, 4);
    if (zoom > 1) panY = spare();
  };
  /** How far the picture goes on above and below what is seen. */
  const spare = () => Math.max(0, (s.crop.h * lay().k) / 2 - main.clientHeight / 2 + 14);
  const toView = (p: Pt): Pt => {
    const l = lay();
    return [(p[0] - l.x) / l.k, (p[1] - l.y) / l.k];
  };
  const spot = (m: MouseEvent): Pt => {
    const r = view.getBoundingClientRect();
    return [m.clientX - r.left, m.clientY - r.top];
  };
  /** The mouse in the picture's own pixels. */
  const under = (m: MouseEvent) => back(toView(spot(m)));

  /* Pixels: the photo with everything hidden or removed */

  const pix = canvas(W, H);
  const pc = pix.getContext("2d")!;
  let done: Fix[] | null = null;
  /** The version the graphics card holds, and the light it was last drawn with. */
  let small: HTMLCanvasElement | null = null;
  let shone: Light | null = null;
  function pixels() {
    if (done === s.fixes) return pix;
    const more = done && done.length <= s.fixes.length && done.every((f, k) => f === s.fixes[k]);
    if (!more) {
      pc.clearRect(0, 0, W, H);
      pc.drawImage(source, 0, 0);
    }
    for (const f of s.fixes.slice(more ? done!.length : 0)) apply(f);
    done = s.fixes;
    small = null;
    return pix;
  }
  function apply(f: Fix) {
    if (f.how === "patch") return void (pc.clearRect(f.x, f.y, f.pic.width, f.pic.height), pc.drawImage(f.pic, f.x, f.y));
    const r = bounds(f.area);
    const [x0, y0] = [clamp(Math.floor(r.x), 0, W), clamp(Math.floor(r.y), 0, H)];
    const [w, h] = [clamp(Math.ceil(r.x + r.w), 0, W) - x0, clamp(Math.ceil(r.y + r.h), 0, H) - y0];
    if (w < 1 || h < 1) return;
    pc.save();
    pc.beginPath();
    f.area.forEach((p, k) => (k ? pc.lineTo(...p) : pc.moveTo(...p)));
    pc.clip();
    if (f.how === "solid") (pc.fillStyle = "#10181a"), pc.fillRect(x0, y0, w, h);
    else {
      // So few blocks that nothing can be read out of them again.
      const cell = Math.max(Math.min(w, h) / (f.how === "pixels" ? 6 : 5), 10 * unit, 6);
      let t = canvas(w / cell, h / cell);
      let tc = t.getContext("2d")!;
      tc.imageSmoothingQuality = "high";
      tc.drawImage(pix, x0, y0, w, h, 0, 0, t.width, t.height);
      while (f.how === "blur" && (t.width < w / 2 || t.height < h / 2)) {
        const n = canvas(Math.min(w, t.width * 2), Math.min(h, t.height * 2));
        tc = n.getContext("2d")!;
        tc.imageSmoothingQuality = "high";
        tc.drawImage(t, 0, 0, n.width, n.height);
        t = n;
      }
      pc.imageSmoothingEnabled = f.how === "blur";
      pc.imageSmoothingQuality = "high";
      pc.drawImage(t, x0, y0, w, h);
    }
    pc.restore();
  }
  function lit() {
    const p = pixels();
    if (isPlain(s.light)) return p;
    if (!small) {
      const k = Math.min(1, lamp.max / Math.max(W, H));
      small = p;
      if (k < 1) {
        small = canvas(W * k, H * k);
        const t = small.getContext("2d")!;
        t.imageSmoothingQuality = "high";
        t.drawImage(p, 0, 0, small.width, small.height);
      }
      lamp.load(small);
      shone = null;
    }
    if (shone !== s.light) lamp.draw((shone = s.light), Math.max(1, (sharpStep(W, H) * small.width) / W));
    return lamp.canvas;
  }
  lamp.lost = () => ((small = null), draw());

  /* Drawing */

  function inkTo(g: CanvasRenderingContext2D, m: Mark) {
    g.save();
    g.strokeStyle = g.fillStyle = m.colour;
    g.lineWidth = m.width;
    g.lineCap = g.lineJoin = "round";
    if (m.kind === "marker") (g.globalCompositeOperation = "multiply"), (g.globalAlpha = 0.75);
    if (m.kind === "text") {
      g.translate(...m.pts[0]);
      if (m.flip) g.scale(-1, 1);
      g.rotate(-(m.turn ?? 0));
      const low = lettering(g, m);
      m.text!.split("\n").forEach((t, k) => g.fillText(t, 0, (k + 0.5) * m.width * 1.25 + low));
    } else {
      g.beginPath();
      g.moveTo(...m.pts[0]);
      if (m.kind === "shape" || m.pts.length < 3) m.pts.slice(1).forEach((p) => g.lineTo(...p));
      else {
        for (let k = 1; k < m.pts.length - 1; k++) g.quadraticCurveTo(...m.pts[k], (m.pts[k][0] + m.pts[k + 1][0]) / 2, (m.pts[k][1] + m.pts[k + 1][1]) / 2);
        g.lineTo(...m.pts.at(-1)!);
      }
      if (m.pts.length === 1) g.lineTo(m.pts[0][0] + 0.01, m.pts[0][1]);
      if (m.closed) g.closePath();
      g.stroke();
    }
    g.restore();
  }
  /** Corners of a mark in the turned picture. */
  function reach(m: Mark): Pt[] {
    if (m.kind !== "text") {
      const r = bounds(m.pts.map((p) => out(p)));
      const d = m.width * 0.6;
      return corners({ x: r.x - d, y: r.y - d, w: r.w + 2 * d, h: r.h + 2 * d });
    }
    c.save();
    lettering(c, m);
    const l = m.text!.split("\n");
    const [w, h] = [Math.max(...l.map((t) => c.measureText(t).width)), l.length * m.width * 1.25];
    c.restore();
    const a = m.turn ?? 0;
    return corners({ x: m.type?.rtl ? -w : 0, y: 0, w, h }).map(([px, py]) => {
      const [qx, qy] = [px * Math.cos(a) + py * Math.sin(a), py * Math.cos(a) - px * Math.sin(a)];
      return out([m.pts[0][0] + (m.flip ? -qx : qx), m.pts[0][1] + qy]);
    });
  }
  let live: Mark | null = null;
  let picked = 0;
  let typing = 0;
  let pending: Rect | null = null;
  let brush: Pt[] = [];
  let before = false;
  let frame = 0;
  const draw = () => (frame ||= requestAnimationFrame(paint));
  function paint() {
    frame = 0;
    const d = devicePixelRatio;
    const [w, h] = [main.clientWidth, main.clientHeight];
    if (view.width !== Math.round(w * d) || view.height !== Math.round(h * d)) (view.width = Math.round(w * d)), (view.height = Math.round(h * d));
    const l = lay();
    c.setTransform(d, 0, 0, d, 0, 0);
    c.clearRect(0, 0, w, h);
    c.save();
    if (mode !== "crop") c.beginPath(), c.rect(l.x + s.crop.x * l.k, l.y + s.crop.y * l.k, s.crop.w * l.k, s.crop.h * l.k), c.clip();
    c.translate(l.x, l.y);
    c.scale(l.k, l.k);
    c.rotate(theta());
    if (s.flip) c.scale(-1, 1);
    c.translate(-W / 2, -H / 2);
    c.imageSmoothingEnabled = l.k * d < 3;
    c.imageSmoothingQuality = "high";
    c.drawImage(before ? source : lit(), 0, 0, W, H);
    if (!before) {
      const p = stroke && dab(pixels(), stroke, Math.min(1, l.k * d));
      if (p) c.drawImage(shine(p), p.x, p.y, p.w, p.h);
      for (const m of s.marks) if (m.id !== typing) inkTo(c, m);
      if (live) inkTo(c, live);
      if (brush.length) (c.globalAlpha = 0.5), inkTo(c, { id: 0, kind: "pen", pts: brush, colour: "#b5472f", width: girth() });
    }
    c.restore();
    c.save();
    if (mode === "crop") frameOn(l);
    c.lineWidth = 1.5;
    if (mode === "words" && !before) for (const q of free()) {
      const d = q.r.h * 0.12;
      c.beginPath();
      corners({ x: q.r.x - d, y: q.r.y - d, w: q.r.w + 2 * d, h: q.r.h + 2 * d }).map((p) => out(p)).forEach((p, k) => (k ? c.lineTo(l.x + p[0] * l.k, l.y + p[1] * l.k) : c.moveTo(l.x + p[0] * l.k, l.y + p[1] * l.k)));
      c.closePath();
      c.fillStyle = c.strokeStyle = "#2f93a3";
      c.globalAlpha = q.id === over ? 0.3 : 0.12;
      c.fill();
      c.globalAlpha = q.id === over ? 1 : 0.55;
      c.stroke();
      c.globalAlpha = 1;
    }
    if (mode === "retouch" && kind_ === "clone" && aim && !before) {
      const p = out(shift ? [here[0] - shift[0], here[1] - shift[1]] : aim);
      const [x, y] = [l.x + p[0] * l.k, l.y + p[1] * l.k];
      c.strokeStyle = "#fff";
      c.shadowColor = "#000";
      c.shadowBlur = 3;
      c.beginPath();
      c.moveTo(x - 9, y), c.lineTo(x + 9, y), c.moveTo(x, y - 9), c.lineTo(x, y + 9);
      c.stroke();
    }
    if (pending) {
      c.setLineDash([5, 4]);
      c.strokeStyle = "#fff";
      c.shadowColor = "#000a";
      c.shadowBlur = 3;
      c.strokeRect(l.x + pending.x * l.k, l.y + pending.y * l.k, pending.w * l.k, pending.h * l.k);
    }
    const m = (mode === "draw" || mode === "words") && s.marks.find((q) => q.id === picked && q.id !== typing);
    if (m) {
      c.setLineDash([5, 4]);
      c.strokeStyle = getComputedStyle(main).color;
      c.beginPath();
      reach(m).forEach((p, k) => (k ? c.lineTo(l.x + p[0] * l.k, l.y + p[1] * l.k) : c.moveTo(l.x + p[0] * l.k, l.y + p[1] * l.k)));
      c.closePath();
      c.stroke();
    }
    c.restore();
  }
  function frameOn(l: { k: number; x: number; y: number }) {
    const r = { x: l.x + s.crop.x * l.k, y: l.y + s.crop.y * l.k, w: s.crop.w * l.k, h: s.crop.h * l.k };
    c.fillStyle = getComputedStyle(main).backgroundColor;
    c.globalAlpha = 0.72;
    c.beginPath();
    c.rect(0, 0, main.clientWidth, main.clientHeight);
    c.rect(r.x, r.y, r.w, r.h);
    c.fill("evenodd");
    c.globalAlpha = 1;
    if (grab || started) {
      c.strokeStyle = "#ffffffb0";
      c.lineWidth = 1;
      c.beginPath();
      for (const k of [1 / 3, 2 / 3]) c.moveTo(r.x + r.w * k, r.y), c.lineTo(r.x + r.w * k, r.y + r.h), c.moveTo(r.x, r.y + r.h * k), c.lineTo(r.x + r.w, r.y + r.h * k);
      c.stroke();
    }
    c.shadowColor = "#0008";
    if (grab) {
      c.font = `600 13px ${FACE}`;
      c.textAlign = "center";
      c.fillStyle = "#fff";
      c.shadowBlur = 5;
      c.fillText(`${Math.round(s.crop.w)} × ${Math.round(s.crop.h)}`, r.x + r.w / 2, r.y + r.h - 14);
    }
    c.shadowBlur = 4;
    c.strokeStyle = "#fff";
    c.lineWidth = 1.5;
    c.strokeRect(r.x, r.y, r.w, r.h);
    c.lineWidth = 4;
    c.lineCap = "round";
    const n = Math.min(20, r.w / 3, r.h / 3);
    c.beginPath();
    for (const a of [0, 1]) {
      for (const b of [0, 1]) {
        const [px, py] = [r.x + a * r.w, r.y + b * r.h];
        c.moveTo(px + (a ? -n : n), py), c.lineTo(px, py), c.lineTo(px, py + (b ? -n : n));
      }
      c.moveTo(r.x + r.w / 2 - n / 2, r.y + a * r.h), c.lineTo(r.x + r.w / 2 + n / 2, r.y + a * r.h);
      c.moveTo(r.x + a * r.w, r.y + r.h / 2 - n / 2), c.lineTo(r.x + a * r.w, r.y + r.h / 2 + n / 2);
    }
    c.stroke();
  }

  /* Steps */

  const dirty = () => steps[at] !== stored;
  let told = false;
  const tellDirty = (on: boolean) => on !== told && box.dispatchEvent(new CustomEvent("dirty", { detail: (told = on), bubbles: true }));
  function tell() {
    undo.disabled = !at;
    redo.disabled = at === steps.length - 1;
    save.disabled = copy.disabled = !dirty();
    save.classList.toggle("primary", dirty());
    tellDirty(dirty());
    sized.textContent = `${Math.round(s.crop.w)} × ${Math.round(s.crop.h)}`;
  }
  /** What is on the screen becomes a step. */
  function keep() {
    if (s === steps[at]) return;
    steps = [...steps.slice(0, at + 1), s];
    at++;
    tell();
  }
  const set = (p: Partial<State>, step = true) => {
    s = { ...s, ...p };
    if (step) keep();
    draw();
  };
  function go(d: number) {
    finish();
    if (working || !steps[at + d]) return;
    s = steps[(at += d)];
    picked = 0;
    tell();
    show();
  }

  /* Crop */

  let shape = 0;
  let wide = W >= H;
  const ratio = () => (!shape ? 0 : shape < 0 ? (s.turn % 2 ? H / W : W / H) : wide ? shape : 1 / shape);
  function shaped(r: Rect, k: number): Rect {
    const [w, h] = r.w / r.h > k ? [r.h * k, r.h] : [r.w, r.w / k];
    return { x: r.x + (r.w - w) / 2, y: r.y + (r.h - h) / 2, w, h };
  }
  const base = (q: State) => (q.turn % 2 ? { x: -H / 2, y: -W / 2, w: H, h: W } : whole());
  function quarter(d: 1 | -1) {
    const r = s.crop;
    wide = !wide;
    [zoom, panX, panY] = [1, 0, 0];
    set({ turn: (s.turn + d + 4) % 4, crop: d > 0 ? { x: -(r.y + r.h), y: r.x, w: r.h, h: r.w } : { x: r.y, y: -(r.x + r.w), w: r.h, h: r.w } });
    show();
  }
  const mirror = () => (set({ flip: !s.flip, turn: (4 - s.turn) % 4, angle: -s.angle || 0, crop: { ...s.crop, x: -(s.crop.x + s.crop.w) } }), show());
  const reshape = () => ratio() && set({ crop: fitted(shaped(base(s), ratio()), s), auto: true });
  /** The state from before the slider was touched. */
  let started: State | null = null;
  function straighten(a: number) {
    started ??= s;
    const q = { ...started, angle: a };
    const k = ratio();
    s = { ...q, crop: fitted(started.auto ? (k ? shaped(base(q), k) : base(q)) : started.crop, q) };
    draw();
    tell();
  }
  /** Which side or corner is held: -1, 0 or 1 each way. 9 moves the whole frame. */
  let grab: Pt | null = null;
  const part = (p: Pt): Pt | null => {
    const l = lay();
    const r = { x: l.x + s.crop.x * l.k, y: l.y + s.crop.y * l.k, w: s.crop.w * l.k, h: s.crop.h * l.k };
    const near = (v: number, a: number, n: number) => (Math.abs(v - a) < 16 ? -1 : Math.abs(v - a - n) < 16 ? 1 : 0);
    if (p[0] < r.x - 16 || p[1] < r.y - 16 || p[0] > r.x + r.w + 16 || p[1] > r.y + r.h + 16) return null;
    const g: Pt = [near(p[0], r.x, r.w), near(p[1], r.y, r.h)];
    return g[0] || g[1] ? g : [9, 9];
  };
  /** Goes as far as the picture reaches. */
  const asFar = (to: (t: number) => Rect) => {
    if (inside(to(1))) return to(1);
    let [a, b] = [0, 1];
    for (let n = 0; n < 16; n++) inside(to((a + b) / 2)) ? (a = (a + b) / 2) : (b = (a + b) / 2);
    return to(a);
  };
  function pull(from: Rect, g: Pt, dx: number, dy: number): Rect {
    if (g[0] === 9) {
      // Along the edge it can still slide.
      const r = asFar((t) => ({ ...from, x: from.x + dx * t }));
      return asFar((t) => ({ ...r, y: from.y + dy * t }));
    }
    const k = ratio();
    const least = Math.min(16, from.w, from.h);
    return asFar((t) => {
      let w = Math.max(least, from.w + g[0] * dx * t);
      let h = Math.max(least, from.h + g[1] * dy * t);
      if (k) g[1] && (!g[0] || Math.abs(dy) * k > Math.abs(dx)) ? (w = h * k) : (h = w / k);
      return {
        x: g[0] < 0 ? from.x + from.w - w : g[0] > 0 ? from.x : from.x + (from.w - w) / 2,
        y: g[1] < 0 ? from.y + from.h - h : g[1] > 0 ? from.y : from.y + (from.h - h) / 2, w, h,
      };
    });
  }

  /* Marks */

  let pen: "move" | "pen" | "marker" | "line" | "arrow" | "box" | "oval" | "text" = "pen";
  let colour = INKS[0];
  let how: "blur" | "pixels" | "solid" = "blur";
  const size = { draw: 5, text: 45, remove: 40, retouch: 30 };
  let kind_: Brush = "heal";
  let strength = 50;
  let stroke: Stroke | null = null;
  /** Where Clone takes from, and how far from there it paints once it has begun. */
  let aim: Pt | null = null;
  let shift: Pt | null = null;
  let here: Pt = [0, 0];
  const brushing = () => mode === "remove" || mode === "retouch";
  /** The brush in the picture's own pixels. */
  const girth = () => (mode === "retouch" ? size.retouch : size.remove) * unit;
  let glow: Lamp | null = null;
  /** A piece being painted, in the light of the rest. */
  const shine = (p: NonNullable<ReturnType<typeof dab>>) => {
    if (isPlain(s.light)) return p.pic;
    (glow ??= new Lamp()).load(p.pic);
    return glow.draw(s.light, Math.max(1, (sharpStep(W, H) * p.pic.width) / p.w), [p.x / W, p.y / H, p.w / W, p.h / H]);
  };
  const chosen = () => s.marks.find((m) => m.id === picked);
  const hit = (m: MouseEvent) => {
    const p = toView(spot(m));
    const slack = 8 / lay().k;
    return [...s.marks].reverse().find((q) => {
      const b = bounds(reach(q));
      return p[0] > b.x - slack && p[1] > b.y - slack && p[0] < b.x + b.w + slack && p[1] < b.y + b.h + slack;
    });
  };
  function form(a: Pt, b: Pt, even: boolean): Mark {
    let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    const round = pen === "box" || pen === "oval";
    if (even && round) {
      const n = Math.max(Math.abs(dx), Math.abs(dy));
      [dx, dy] = [dx < 0 ? -n : n, dy < 0 ? -n : n];
    } else if (even) {
      const t = Math.round(Math.atan2(dy, dx) / (15 * rad)) * 15 * rad;
      const n = Math.hypot(dx, dy);
      [dx, dy] = [n * Math.cos(t), n * Math.sin(t)];
    }
    const to: Pt = [a[0] + dx, a[1] + dy];
    const width = size.draw * unit;
    let pts: Pt[] = [a, to];
    if (pen === "box") pts = corners(bounds([a, to]));
    if (pen === "oval") pts = Array.from({ length: 72 }, (_, k): Pt => [a[0] + (dx / 2) * (1 + Math.cos(k * 5 * rad)), a[1] + (dy / 2) * (1 + Math.sin(k * 5 * rad))]);
    if (pen === "arrow") {
      const t = Math.atan2(dy, dx);
      const n = Math.min(width * 4.5, Math.hypot(dx, dy) * 0.6);
      const wing = (d: number): Pt => [to[0] - n * Math.cos(t + d), to[1] - n * Math.sin(t + d)];
      pts = [a, to, wing(0.5), to, wing(-0.5)];
    }
    return { id: ++ids, kind: "shape", pts: pts.map((p) => back(p)), closed: round, colour, width };
  }
  /** Text is typed right on the photo. */
  let field: HTMLTextAreaElement | null = null;
  let replace = () => {};
  let shutText = () => {};
  function finish() {
    if (!field) return;
    const f = shutText;
    shutText = () => {};
    f();
  }
  function write(m: Mark, fresh: boolean) {
    finish();
    typing = picked = m.id;
    if (fresh) s = { ...s, marks: [...s.marks, m] };
    const f = (field = document.createElement("textarea"));
    f.className = "ph-text";
    f.value = m.text!;
    f.rows = 1;
    f.spellcheck = false;
    f.setAttribute("aria-label", "Text on the photo");
    replace = () => {
      const now = chosen() ?? m;
      const l = lay();
      const p = out(now.pts[0]);
      Object.assign(f.style, { left: `${l.x + p[0] * l.k}px`, top: `${l.y + p[1] * l.k}px`, fontSize: `${now.width * l.k}px`, color: now.colour, rotate: `${theta() - (m.turn ?? 0)}rad`, width: "0", height: "0" });
      if (now.type) Object.assign(f.style, { fontFamily: now.type.font, fontWeight: String(now.type.weight), fontStyle: now.type.italic ? "italic" : "normal", letterSpacing: `${now.type.space}em`, ...(now.type.rtl && { direction: "rtl", translate: "-100% 0", transformOrigin: "100% 0" }) });
      f.style.width = `${Math.max(40, f.scrollWidth + now.width * l.k * 0.4)}px`;
      f.style.height = `${f.scrollHeight}px`;
    };
    f.oninput = replace;
    f.onkeydown = (k) => {
      k.stopPropagation();
      if (k.key === "Escape" || (k.key === "Enter" && !k.shiftKey)) k.preventDefault(), finish(), show(), main.focus();
    };
    shutText = () => {
      field = null;
      typing = 0;
      const now = { ...(s.marks.find((q) => q.id === m.id) ?? m), text: f.value.trimEnd() };
      f.remove();
      const own = fresh && m.line !== undefined; // a line of the picture, taken out for this
      if (own && now.text === m.text && now.colour === m.colour && now.width === m.width && now.type === m.type) (s = steps[at]), (picked = 0);
      else if (!now.text.trim()) fresh && !own ? ((s = steps[at]), (picked = 0)) : set({ marks: s.marks.filter((q) => q.id !== m.id) });
      else if (fresh || now.text !== m.text || now.colour !== m.colour || now.width !== m.width || now.type !== m.type) set({ marks: s.marks.map((q) => (q.id === m.id ? now : q)) });
      draw();
    };
    main.append(f);
    replace();
    options_();
    draw();
    f.focus();
  }
  function alter(p: Partial<Mark>, step: boolean) {
    if (!chosen()) return;
    s = { ...s, marks: s.marks.map((q) => (q.id === picked ? { ...q, ...p } : q)) };
    if (field) replace();
    else if (step) keep();
    draw();
  }
  function drop() {
    if (!chosen()) return;
    const id = picked;
    picked = 0;
    set({ marks: s.marks.filter((m) => m.id !== id) });
    options_();
  }

  /* Remove */

  /** Fills what `ink` paints from its surroundings. */
  async function gap(near: Rect, ink: (g: CanvasRenderingContext2D) => void, how = "photo_erase"): Promise<Patch | null> {
    // Enough around it to find matching pieces, and not more than is quick.
    const rim = clamp(Math.max(near.w, near.h) * 0.9, 90, 900);
    const [x0, y0] = [clamp(Math.floor(near.x - rim), 0, W), clamp(Math.floor(near.y - rim), 0, H)];
    const [fw, fh] = [clamp(Math.ceil(near.x + near.w + rim), 0, W) - x0, clamp(Math.ceil(near.y + near.h + rim), 0, H) - y0];
    if (fw < 8 || fh < 8) return null;
    const k = Math.min(1, 2600 / Math.max(fw, fh));
    const t = canvas(fw * k, fh * k);
    const tc = t.getContext("2d", { willReadFrequently: true })!;
    const [w, h] = [t.width, t.height];
    const stroke = () => {
      tc.setTransform(w / fw, 0, 0, h / fh, 0, 0);
      tc.translate(-x0, -y0);
      ink(tc);
      tc.setTransform(1, 0, 0, 1, 0, 0);
    };
    stroke();
    const mark = tc.getImageData(0, 0, w, h).data;
    tc.clearRect(0, 0, w, h);
    tc.drawImage(pixels(), x0, y0, fw, fh, 0, 0, w, h);
    const data = new Uint8Array(8 + w * h * 5);
    const head = new DataView(data.buffer);
    head.setUint32(0, w, true);
    head.setUint32(4, h, true);
    data.set(tc.getImageData(0, 0, w, h).data, 8);
    for (let n = 0, to = 8 + w * h * 4; n < w * h; n++) data[to + n] = mark[n * 4 + 3] > 8 ? 1 : 0;
    const r = await invoke<ArrayBuffer>(how, data);
    tc.putImageData(new ImageData(new Uint8ClampedArray(r), w, h), 0, 0);
    // Only the painted part is new; the rest keeps its own pixels.
    tc.globalCompositeOperation = "destination-in";
    stroke();
    const pic = canvas(fw, fh);
    const fc = pic.getContext("2d")!;
    fc.drawImage(pixels(), x0, y0, fw, fh, 0, 0, fw, fh);
    fc.imageSmoothingQuality = "high";
    fc.drawImage(t, 0, 0, fw, fh);
    return { how: "patch", pic, x: x0, y: y0 };
  }
  async function erase(pts: Pt[], how?: string) {
    const width = girth();
    const b = bounds(pts);
    work(how ? "Healing" : "Filling in");
    try {
      const f = await gap({ x: b.x - width / 2 - 2, y: b.y - width / 2 - 2, w: b.w + width + 4, h: b.h + width + 4 }, (g) => inkTo(g, { id: 0, kind: "pen", pts, colour: "#000", width }), how);
      if (f && box.isConnected) set({ fixes: [...s.fixes, f] });
    } catch (x) {
      toast(String(x));
    } finally {
      work("");
    }
  }

  /* Text of the picture */

  let lines: Line[] | null = start?.lines.map((l) => ({ ...l, r: { x: (l.r.x * W) / 100, y: (l.r.y * H) / 100, w: (l.r.w * W) / 100, h: (l.r.h * H) / 100 } })) ?? null;
  let searched = !!start?.whole;
  let over = -1;
  /** The lines still as they were. */
  const free = () => (lines ?? []).filter((l) => !s.fixes.some((f) => f.how === "patch" && f.line === l.id));
  const lineAt = ([x, y]: Pt) => free().find(({ r }) => x > r.x - r.h * 0.12 && y > r.y - r.h * 0.12 && x < r.x + r.w + r.h * 0.12 && y < r.y + r.h * 1.12);
  async function look() {
    if (lines || working) return;
    work("Reading the text");
    try {
      const l = toLines(await readWords(pixels()), W, H);
      if (!box.isConnected) return;
      lines = l;
    } catch (e) {
      toast(String(e));
    } finally {
      work("");
      if (box.isConnected && !field) show();
    }
    void more();
  }
  /** Urdu takes a moment longer, and comes in while the rest can be used. */
  async function more() {
    if (searched) return;
    try {
      const u = await import("./urdu");
      const add = await u.deeper(source, W, H);
      if (searched || !box.isConnected) return;
      // Lines changed meanwhile stay as they are.
      const [open, taken] = [free(), (lines ?? []).filter((x) => !free().includes(x))];
      lines = [...taken, ...add(open, (r) => !taken.some((t) => r.y < t.r.y + t.r.h && t.r.y < r.y + r.h && r.x < t.r.x + t.r.w && t.r.x < r.x + r.w))];
    } catch (e) {
      console.error(e);
    }
    searched = true;
    if (mode === "words" && !field && !working) show();
  }
  /** Takes a line out of the picture and lets it be typed anew in its place. */
  async function change(l: Line, along = 1) {
    if (working) return;
    finish();
    work("Getting the text ready");
    let m: Mark;
    try {
      await new Promise((ok) => setTimeout(ok, 20)); // lets the word appear
      const cut = (d: number): Rect => {
        const [x, y] = [clamp(Math.floor(l.r.x - d), 0, W), clamp(Math.floor(l.r.y - d), 0, H)];
        return { x, y, w: clamp(Math.ceil(l.r.x + l.r.w + d), 0, W) - x, h: clamp(Math.ceil(l.r.y + l.r.h + d), 0, H) - y };
      };
      const [far, near] = [cut(Math.max(5, l.r.h * 0.3)), cut(Math.max(1, l.r.h * 0.1))];
      const img = pixels().getContext("2d")!.getImageData(far.x, far.y, far.w, far.h);
      const q = study(img, { ...near, x: near.x - far.x, y: near.y - far.y });
      if (!q) throw "This text can't be told apart from the picture";
      const { size: width, x, base, ...type } = likeness(l.text, q, (l.sure ?? 100) < 80);
      let fix: Patch | null = null;
      if (!q.smooth) {
        const mask = canvas(far.w, far.h);
        const px = new ImageData(far.w, far.h);
        q.mask.forEach((v, k) => v && (px.data[k * 4 + 3] = 255));
        mask.getContext("2d")!.putImageData(px, 0, 0);
        fix = await gap(l.r, (g) => g.drawImage(mask, far.x, far.y), "photo_heal").catch((e) => (console.error(e), null));
      }
      if (!fix) {
        smoothOver(img, q.mask);
        const pic = canvas(far.w, far.h);
        pic.getContext("2d")!.putImageData(img, 0, 0);
        fix = { how: "patch", pic, x: far.x, y: far.y };
      }
      if (!box.isConnected) return;
      m = { id: ++ids, kind: "text", pts: [], colour: q.colour, width, text: l.text, type, line: l.id };
      c.save();
      m.pts = [[far.x + x, far.y + base - lettering(c, m) - width * 0.625]];
      c.restore();
      s = { ...s, fixes: [...s.fixes, { ...fix, line: l.id }] };
    } catch (e) {
      return toast(String(e));
    } finally {
      work("");
    }
    write(m, true);
    const n = Math.round(clamp(m.type!.rtl ? 1 - along : along, 0, 1) * l.text.length);
    field!.setSelectionRange(n, n);
  }

  /* The mouse */

  const CURSORS: Record<string, string> = { "-1,-1": "nwse-resize", "1,1": "nwse-resize", "1,-1": "nesw-resize", "-1,1": "nesw-resize", "0,-1": "ns-resize", "0,1": "ns-resize", "-1,0": "ew-resize", "1,0": "ew-resize", "9,9": "move" };
  function hover(m: MouseEvent) {
    const p = spot(m);
    ring.hidden = !brushing() || working;
    const d = girth() * lay().k;
    here = under(m);
    if (aim) draw();
    Object.assign(ring.style, { width: `${d}px`, height: `${d}px`, left: `${p[0] - d / 2}px`, top: `${p[1] - d / 2}px` });
    if (mode === "words") {
      const id = working ? -1 : (lineAt(under(m))?.id ?? -1);
      if (id !== over) (over = id), draw();
    }
    view.style.cursor = working ? "progress" : mode === "words" ? (over >= 0 || hit(m)?.kind === "text" ? "text" : zoom > 1 ? "grab" : "default") : mode === "crop" ? (CURSORS[String(part(p))] ?? "default") : mode === "light" ? (zoom > 1 ? "grab" : "default") : brushing() ? "none" : mode !== "draw" ? "crosshair" : pen === "text" ? "text" : pen === "move" ? (hit(m) ? "move" : "default") : "crosshair";
  }
  view.onpointerleave = () => (ring.hidden = true);
  view.onpointerdown = (d) => {
    if (working) return;
    const typed = !!field;
    finish();
    if (typed) show();
    main.focus();
    const p0 = spot(d);
    const start = toView(p0);
    let moved = (_: PointerEvent) => {};
    let up = () => {};
    if (mode === "words" && !d.button) {
      const at = under(d);
      const l = lineAt(at);
      const m = l ? undefined : hit(d);
      if (l || m?.kind === "text") {
        d.preventDefault();
        over = -1;
        return l ? void change(l, (at[0] - l.r.x) / l.r.w) : write(m!, false);
      }
      picked = 0;
      options_();
    }
    if (d.button || mode === "light" || mode === "words") {
      const [a, b] = [panX - d.clientX, panY - d.clientY];
      if (zoom > 1) moved = (m) => ((panX = a + m.clientX), (panY = b + m.clientY));
    } else if (mode === "crop") {
      const g = part(p0);
      if (!g) return;
      grab = g;
      const [from, k] = [s.crop, lay().k];
      moved = (m) => {
        const p = spot(m);
        s = { ...s, crop: pull(from, g, (p[0] - p0[0]) / k, (p[1] - p0[1]) / k), auto: false };
        tell();
      };
      up = () => ((grab = null), keep());
    } else if (mode === "hide") {
      moved = (m) => (pending = bounds([start, toView(spot(m))]));
      up = () => {
        const r = pending;
        pending = null;
        if (r && r.w * lay().k > 4 && r.h * lay().k > 4) set({ fixes: [...s.fixes, { how, area: corners(r).map((p) => back(p)) }] });
      };
    } else if (mode === "remove") {
      brush = [under(d)];
      moved = (m) => m.getCoalescedEvents().forEach((q) => brush.push(under(q)));
      // The paint stays visible until the gap is filled.
      up = () => void erase(brush).then(() => ((brush = []), draw()));
    } else if (mode === "retouch" && kind_ === "heal") {
      brush = [under(d)];
      moved = (m) => m.getCoalescedEvents().forEach((q) => brush.push(under(q)));
      up = () => void erase(brush, "photo_spot").then(() => ((brush = []), draw()));
    } else if (mode === "retouch") {
      const p = under(d);
      if (kind_ === "clone") {
        if (d.altKey || !aim) return (aim = p), (shift = null), options_(), draw();
        shift ??= [p[0] - aim[0], p[1] - aim[1]];
      }
      const q = (stroke = { kind: kind_, pts: [p], width: girth(), strength: strength / 100, shift: shift ?? [0, 0] } as Stroke);
      moved = (m) => m.getCoalescedEvents().forEach((n) => q.pts.push(under(n)));
      up = () => {
        stroke = null;
        const f = dab(pixels(), q);
        if (f) set({ fixes: [...s.fixes, { how: "patch", pic: f.pic, x: f.x, y: f.y }] });
      };
    } else if (pen === "text") {
      if (typed) return;
      d.preventDefault();
      const m = hit(d);
      const w = size.text * unit;
      return m?.kind === "text" ? write(m, false) : write({ id: ++ids, kind: "text", pts: [back([start[0], start[1] - w * 0.6])], colour, width: w, text: "", turn: theta(), flip: s.flip }, true);
    } else if (pen === "move") {
      const m = hit(d);
      picked = m?.id ?? 0;
      options_();
      const a = under(d);
      if (m) {
        moved = (n) => {
          const b = under(n);
          s = { ...s, marks: s.marks.map((q) => (q.id === m.id ? { ...q, pts: m.pts.map((p): Pt => [p[0] + b[0] - a[0], p[1] + b[1] - a[1]]) } : q)) };
        };
        up = keep;
      }
    } else if (pen === "pen" || pen === "marker") {
      const l = (live = { id: ++ids, kind: pen, pts: [under(d)], colour, width: size.draw * unit * (pen === "marker" ? 4 : 1) } as Mark);
      moved = (m) => m.getCoalescedEvents().forEach((q) => l.pts.push(under(q)));
      up = () => ((live = null), set({ marks: [...s.marks, l] }));
    } else {
      moved = (m) => (live = form(start, toView(spot(m)), m.shiftKey));
      up = () => {
        const l = live;
        live = null;
        if (l) set({ marks: [...s.marks, l] });
      };
    }
    view.setPointerCapture(d.pointerId);
    draw();
    view.onpointermove = (m) => (moved(m), hover(m), draw());
    view.onpointerup = view.onpointercancel = () => {
      view.onpointermove = hover;
      view.onpointerup = view.onpointercancel = null;
      up();
      draw();
    };
  };
  view.onpointermove = hover;
  view.ondblclick = (d) => {
    const m = mode === "draw" && pen === "move" && hit(d);
    if (m && m.kind === "text") write(m, false);
  };
  main.addEventListener("wheel", (w) => {
    w.preventDefault();
    if (page && mode !== "crop" && !w.ctrlKey) {
      if (w.shiftKey) panX -= w.deltaY;
      else panY = clamp(panY - w.deltaY, -spare(), spare());
      hover(w);
      draw();
      if (field) replace();
      return;
    }
    const p = spot(w);
    const on = toView(p);
    zoom = clamp(zoom * Math.exp(-w.deltaY / 400), 1, 24);
    if (zoom === 1) panX = panY = 0;
    else {
      const l = lay();
      panX += p[0] - (l.x + on[0] * l.k);
      panY += p[1] - (l.y + on[1] * l.k);
    }
    hover(w);
    draw();
    if (field) replace();
  }, { passive: false });
  main.oncontextmenu = (m) => m.preventDefault();

  /* Buttons */

  const slider = (label: string, min: number, max: number, v: number, live: (v: number) => void, end: () => void, zero?: number, said = (n: number) => String(Math.round(n))) => {
    const l = el("label", "ph-slide");
    const n = el("output", "dim", said(v));
    const r = Object.assign(document.createElement("input"), { type: "range", min: String(min), max: String(max), step: String((max - min) / 400), value: String(v) });
    r.setAttribute("aria-label", label);
    const to = (q: number) => ((r.value = String(q)), (n.textContent = said(q)), live(q));
    // Easy to stop exactly in the middle.
    r.oninput = () => to(zero !== undefined && Math.abs(Number(r.value) - zero) < (max - min) / 90 ? zero : Number(r.value));
    r.onchange = end;
    if (zero !== undefined) (l.title = "Double-click to reset"), (l.ondblclick = () => (to(zero), end()));
    l.append(el("span", "", label), n, r);
    return l;
  };
  const chips = (label: string, l: [string, string][], now: string, pick: (v: string) => void) => {
    const g = el("div", "ph-chips");
    g.setAttribute("aria-label", label);
    g.setAttribute("role", "radiogroup");
    g.append(...l.map(([t, v]) => {
      const b = button(t, "", () => pick(v));
      b.setAttribute("role", "radio");
      b.setAttribute("aria-checked", String(v === now));
      return b;
    }));
    return g;
  };
  const dots = () => INKS.map((v) => {
    const b = button("", `swatch${v === (chosen()?.colour ?? colour) ? " on" : ""}`, () => ((colour = v), alter({ colour: v }, true), options_(), field?.focus()));
    b.style.background = v;
    b.setAttribute("aria-label", `Colour ${v}`);
    return b;
  });
  const hint = (t: string) => el("span", "dim", t);
  function options_() {
    panel.hidden = mode !== "light";
    options.hidden = mode === "light";
    if (mode === "crop")
      options.replaceChildren(
        chips("Shape", SHAPES.map(([t, v]) => [t, String(v)]), String(shape), (v) => {
          shape = Number(v);
          wide = s.crop.w >= s.crop.h;
          reshape();
          options_();
        }),
        ...(shape > 0 && shape !== 1 ? [button(wide ? "Make it upright" : "Make it wide", "btn", () => ((wide = !wide), reshape(), options_()))] : []),
        el("i", "sep"),
        tool("Turn left", '<path d="M3.500 8.500A4.700 4.700 0 1 0 5 4.800M4.700 2.300v2.800h2.800"/>', () => quarter(-1)),
        tool("Turn right (R)", '<path d="M12.500 8.500A4.700 4.700 0 1 1 11 4.800M11.300 2.300v2.800H8.500"/>', () => quarter(1)),
        tool("Mirror", '<path d="M8 2v12M6 4.500 2 11.500h4zM10 4.500l4 7h-4z"/>', mirror),
        slider("Straighten", -45, 45, s.angle, straighten, () => ((started = null), keep(), draw()), 0, (n) => `${n.toFixed(1)}°`),
        button("Reset", "btn", () => ((shape = 0), (wide = W >= H), set({ turn: 0, angle: 0, flip: false, crop: whole(), auto: true }), show())));
    if (mode === "draw") {
      const m = chosen();
      const resize = (l: string, a: number, b: number, v: number, f: (v: number) => void) => slider(l, a, b, v, f, () => !field && keep());
      options.replaceChildren(
        chips("Tool", [["Pen", "pen"], ["Marker", "marker"], ["Line", "line"], ["Arrow", "arrow"], ["Box", "box"], ["Oval", "oval"], ["Text", "text"], ["Move", "move"]], pen, (v) => (finish(), (pen = v as typeof pen), (picked = 0), show())),
        ...dots(),
        (m?.kind ?? pen) === "text"
          ? resize("Size", 12, 200, (m?.width ?? size.text * unit) / unit, (v) => ((size.text = v), alter({ width: v * unit }, false)))
          : resize("Width", 1, 30, size.draw, (v) => ((size.draw = v), alter({ width: v * unit * (m?.kind === "marker" ? 4 : 1) }, false))),
        ...(m && !field ? [button("Delete", "btn", drop)] : []),
        hint(pen === "move" ? "Drag a mark. Double-click text to change it" : pen === "text" ? "Click on the photo and type" : pen === "pen" || pen === "marker" ? "" : "Shift keeps it even"));
    }
    if (mode === "words") {
      const m = chosen();
      const type = m?.type;
      options.replaceChildren(
        ...(m?.kind === "text" ? [
          ...dots(),
          slider("Size", 2, 200, m.width / unit, (v) => alter({ width: v * unit }, false), () => !field && keep()),
          ...(type ? [chips("Weight", [["Normal", "400"], ["Bold", "700"]], type.weight < 600 ? "400" : "700", (v) => (alter({ type: { ...type, weight: Number(v) } }, true), options_(), field?.focus()))] : []),
          ...(field ? [] : [button("Delete", "btn", drop)]),
        ] : []),
        hint(field ? "Enter keeps it, Shift+Enter starts a new line. Empty it to take the text away" : !lines?.length ? (searched ? "No text found in this picture" : "Looking for text") : "Click a line and type"));
    }
    if (mode === "hide") options.replaceChildren(chips("How", [["Blur", "blur"], ["Pixels", "pixels"], ["Black", "solid"]], how, (v) => ((how = v as typeof how), options_())), hint(how === "solid" ? "Draw a box over it" : "Draw a box over it. For passwords and numbers, Black is the safest"));
    if (mode === "remove") options.replaceChildren(slider("Brush", 5, 200, size.remove, (v) => (size.remove = v), () => {}), hint("Paint over what should go. Paint again where something is left"));
    if (mode === "retouch")
      options.replaceChildren(
        chips("Brush", BRUSHES.map(([t, v]) => [t, v]), kind_, (v) => ((kind_ = v as Brush), (aim = shift = null), show())),
        slider("Size", 3, 200, size.retouch, (v) => (size.retouch = v), () => {}),
        ...(/^(heal|clone|eye)$/.test(kind_) ? [] : [slider("Strength", 5, 100, strength, (v) => (strength = v), () => {})]),
        hint(kind_ === "clone" ? (aim ? "Now paint. Alt+click takes from another place" : "Click the place to take from") : BRUSHES.find((b) => b[1] === kind_)![2]));
    if (mode === "light") {
      const fresh = (l: Light) => (set({ light: l }), options_());
      const rows = el("div", "ph-rows");
      rows.append(...SLIDERS.map(([k, t, up]) => slider(t, up ? 0 : -100, 100, s.light[k] * 100, (v) => set({ light: { ...s.light, [k]: v / 100 } }, false), keep, 0)));
      const looks = chips("Looks", LOOKS.map(([n, l]) => [n, JSON.stringify({ ...PLAIN, ...l })]), JSON.stringify(s.light), (l) => fresh(JSON.parse(l)));
      panel.replaceChildren(button("Improve by itself", "btn primary", () => fresh(better(pixels()))), looks, rows, button("Reset", "btn", () => fresh({ ...PLAIN })));
    }
  }
  const tabs = new Map<Tool, HTMLButtonElement>();
  function show() {
    tabs.forEach((b, k) => (b.classList.toggle("on", k === mode), b.setAttribute("aria-pressed", String(k === mode))));
    options_();
    ring.hidden = true;
    draw();
  }
  function use(m: Tool) {
    finish();
    const was = mode;
    mode = m;
    picked = 0;
    over = -1;
    aim = shift = null;
    // On a page of a document the next tool goes on at the same place.
    if (!page || m === "crop" || was === "crop") home();
    show();
    main.focus();
    if (m === "words") void look();
  }
  const left = el("div", "row");
  for (const k of Object.keys(ICON) as Tool[]) {
    const b = button("", "ph-tab", () => use(k));
    b.innerHTML = `<svg viewBox="0 0 16 16">${ICON[k][1]}</svg>`;
    b.append(el("span", "", (b.title = ICON[k][0])));
    tabs.set(k, b);
    left.append(b);
  }
  const undo = tool("Undo (Ctrl+Z)", '<path d="M3 6.500h6.500a3.500 3.500 0 0 1 0 7H6M5.800 3.500 2.800 6.500l3 3"/>', () => go(-1));
  const redo = tool("Redo (Ctrl+Y)", '<path d="M13 6.500H6.500a3.500 3.500 0 0 0 0 7H10M10.200 3.500l3 3-3 3"/>', () => go(1));
  const eye = tool("Hold to see it as it was", '<path d="M1.800 8S4 3.800 8 3.800 14.200 8 14.200 8 12 12.200 8 12.200 1.800 8 1.800 8z"/><circle cx="8" cy="8" r="1.800"/>', () => {});
  eye.onpointerdown = () => ((before = true), draw());
  eye.onpointerup = eye.onpointerleave = () => before && ((before = false), draw());
  const sized = el("span", "dim num");
  const copy = button("Save a copy", "btn", () => store(true));
  const save = button("Save", "btn", () => store(false));
  if (!same) save.title = `Makes a new ${kind === "jpeg" ? "JPG" : "PNG"} beside it`;
  const right = el("div", "row");
  right.append(sized, eye, undo, redo, ...(same ? [copy] : []), save, button("Done", "btn", () => quit()));
  bar.append(left, right);

  /* Saving */

  async function result(): Promise<Uint8Array> {
    const p = isPlain(s.light) ? pixels() : develop(lamp, pixels(), s.light);
    small = null; // the graphics card holds another picture now
    const o = canvas(s.crop.w, s.crop.h);
    const g = o.getContext("2d");
    if (!g) throw "This picture is too large to save";
    if (kind === "jpeg") (g.fillStyle = "#fff"), g.fillRect(0, 0, o.width, o.height);
    g.translate(-s.crop.x, -s.crop.y);
    if (!s.angle) g.setTransform(1, 0, 0, 1, Math.round(-s.crop.x * 2) / 2, Math.round(-s.crop.y * 2) / 2);
    // Quarter turns must be exact, or every pixel would be smoothed a little.
    const q = [[1, 0], [0, 1], [-1, 0], [0, -1]][s.turn];
    if (s.angle) g.rotate(theta());
    else g.transform(q[0], q[1], -q[1], q[0], 0, 0);
    if (s.flip) g.scale(-1, 1);
    g.translate(-W / 2, -H / 2);
    g.imageSmoothingQuality = "high";
    g.imageSmoothingEnabled = !!s.angle;
    g.drawImage(p, 0, 0);
    for (const m of s.marks) inkTo(g, m);
    const b = await new Promise<Blob | null>((ok) => o.toBlob(ok, `image/${kind}`, 0.95));
    if (!b || b.type !== `image/${kind}`) throw "This picture is too large to save";
    const data = new Uint8Array(await b.arrayBuffer());
    return kind === "jpeg" && bytes ? withCamera(data, camera(bytes)) : data;
  }
  async function store(other: boolean) {
    finish();
    if (working) return false;
    work("Saving");
    try {
      await new Promise((ok) => setTimeout(ok, 30)); // lets the word appear
      const r = page ? { name: await page.store(await result(), other), time: 0 } : await saveFile(i.path, await result(), { time: known, copy: other, keep: true, ext: same ? "" : kind === "jpeg" ? "jpg" : "png" });
      if (!r) return false;
      stored = steps[at];
      tell();
      const over = same && !other;
      toast(over ? `${r.name} saved. The old one is in the Recycle Bin` : `${r.name} made`);
      if (over) {
        if (!page) i.time = r.time / 1000;
        shut();
      }
      return true;
    } catch (x) {
      toast(String(x));
      return false;
    } finally {
      work("");
      draw();
    }
  }
  async function quit() {
    finish();
    if (working || !(await leave(page?.name ?? i.name, { dirty, save: () => store(false) }))) return;
    if (!box.isConnected) return;
    tellDirty(false);
    shut();
  }
  x.own = true;
  x.dirty = () => (finish(), dirty());
  x.save = () => store(false);
  x.back = () => {
    if (field) finish(), show();
    else if (picked) (picked = 0), show();
    else quit();
    return true;
  };
  x.key = (k) => {
    const l = k.key.toLowerCase();
    if (l === "f11" || (k.ctrlKey && l === "w")) return false;
    if (k.ctrlKey && l === "z") go(k.shiftKey ? 1 : -1);
    else if (k.ctrlKey && l === "y") go(1);
    else if (k.ctrlKey && l === "s") dirty() && store(k.shiftKey && same);
    else if (!k.ctrlKey && l === "r" && mode === "crop") quarter(1);
    else if (!k.ctrlKey && l === "t") use("words");
    else if (!k.ctrlKey && l === "h") use("retouch");
    else if (l === "delete" || l === "backspace") drop();
    else if ((l === "[" || l === "]") && brushing()) {
      const n = mode === "retouch" ? "retouch" : "remove";
      (size[n] = clamp(size[n] * (l === "[" ? 0.85 : 1.18), n === "retouch" ? 3 : 5, 200)), options_();
    }
    return true;
  };
  const seen = new ResizeObserver(() => (box.isConnected ? (draw(), field && replace()) : seen.disconnect()));
  seen.observe(main);
  if (start) mode = "words";
  tell();
  show();
  main.focus();
  const first = lines?.find((l) => l.id === start?.pick);
  if (first) void change(first);
  if (start) void more();
  if (page) use("words");
}
