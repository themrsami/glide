/** Brushes that change a photo only where they are painted. Healing is not here:
 *  it needs the surroundings and is done in Rust (heal.rs). */
type Pt = [x: number, y: number];
export type Brush = "heal" | "clone" | "lighten" | "darken" | "blur" | "colour" | "grey" | "eye";
export interface Stroke { kind: Brush; pts: Pt[]; width: number; /** 0 to 1. */ strength: number; /** For clone: how far the copy lies from where it is taken. */ shift: Pt }
export const BRUSHES: [string, Brush, string][] = [
  ["Heal", "heal", "Paint over a spot, a scratch or a wire"],
  ["Clone", "clone", ""],
  ["Lighten", "lighten", "Paint again to make it stronger"],
  ["Darken", "darken", "Paint again to make it stronger"],
  ["Blur", "blur", "For passwords and numbers use Hide"],
  ["Colour", "colour", "Brings out the colours"],
  ["Grey", "grey", "Takes the colours away"],
  ["Red eye", "eye", "Click on a red pupil"],
];
function paper(w: number, h: number) {
  const pic = Object.assign(document.createElement("canvas"), { width: Math.max(1, Math.round(w)), height: Math.max(1, Math.round(h)) });
  return { pic, g: pic.getContext("2d")! };
}
/** The piece of the picture around a stroke, as it is afterwards. `k` below 1 makes it smaller, to show it while painting. */
export function dab(from: HTMLCanvasElement, q: Stroke, k = 1) {
  const soft = q.kind === "blur" ? q.width * (0.03 + 0.09 * q.strength) : 0;
  const rim = q.width * 0.7 + soft * 3 + 2;
  let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
  for (const [x, y] of q.pts) (x0 = Math.min(x0, x)), (y0 = Math.min(y0, y)), (x1 = Math.max(x1, x)), (y1 = Math.max(y1, y));
  (x0 = Math.max(0, Math.floor(x0 - rim))), (y0 = Math.max(0, Math.floor(y0 - rim)));
  const [w, h] = [Math.min(from.width, Math.ceil(x1 + rim)) - x0, Math.min(from.height, Math.ceil(y1 + rim)) - y0];
  if (w < 1 || h < 1) return null;
  const { pic, g } = paper(w * k, h * k);
  const [sx, sy] = [pic.width / w, pic.height / h];
  const place = (c: CanvasRenderingContext2D) => c.setTransform(sx, 0, 0, sy, -x0 * sx, -y0 * sy);
  place(g);
  g.drawImage(from, 0, 0);
  g.setTransform(1, 0, 0, 1, 0, 0);
  /* The same piece with the change everywhere */
  const { pic: over, g: o } = paper(pic.width, pic.height);
  if (q.kind === "clone") place(o), o.drawImage(from, ...q.shift);
  else {
    if (q.kind === "blur") o.filter = `blur(${soft * sx}px)`;
    if (q.kind === "colour") o.filter = `saturate(${1 + 1.5 * q.strength})`;
    if (q.kind === "grey") o.filter = `saturate(${1 - q.strength})`;
    o.drawImage(pic, 0, 0);
    o.filter = "none";
    if (q.kind === "lighten" || q.kind === "darken") {
      // Black stays black and white stays white, so nothing turns milky.
      o.globalCompositeOperation = "soft-light";
      o.globalAlpha = q.strength;
      o.fillStyle = q.kind === "lighten" ? "#fff" : "#000";
      o.fillRect(0, 0, over.width, over.height);
      o.globalAlpha = 1;
      o.globalCompositeOperation = "destination-in";
      o.drawImage(pic, 0, 0);
    }
    if (q.kind === "eye") {
      const d = o.getImageData(0, 0, over.width, over.height);
      for (let n = 0; n < d.data.length; n += 4) {
        const [r, a, b] = [d.data[n], d.data[n + 1], d.data[n + 2]];
        const much = Math.max(0, Math.min(1, (r / Math.max(a, b, 1) - 1.3) / 0.4));
        d.data[n] = r + ((a + b) / 2 - r) * much;
      }
      o.putImageData(d, 0, 0);
    }
  }
  /* Only under the brush, with a soft rim */
  const { pic: mask, g: m } = paper(pic.width, pic.height);
  m.filter = `blur(${q.width * 0.09 * sx}px)`;
  place(m);
  m.lineWidth = q.width * 0.8;
  m.lineCap = m.lineJoin = "round";
  m.beginPath();
  m.moveTo(...q.pts[0]);
  for (const p of q.pts.slice(1)) m.lineTo(...p);
  if (q.pts.length === 1) m.lineTo(q.pts[0][0] + 0.01, q.pts[0][1]);
  m.stroke();
  o.setTransform(1, 0, 0, 1, 0, 0);
  o.globalCompositeOperation = "destination-in";
  o.drawImage(mask, 0, 0);
  g.drawImage(over, 0, 0);
  return { pic, x: x0, y: y0, w, h };
}