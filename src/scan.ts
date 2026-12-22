/** Text of scanned pages. Windows reads the picture, and the words go where
 *  the text of any other page would be, so selecting, copying and searching just work. */
import { invoke } from "@tauri-apps/api/core";
import * as lib from "pdfjs-dist";

interface Seen { t: string; x: number; y: number; w: number; h: number }
interface Item { str: string; dir: string; width: number; height: number; transform: number[]; fontName: string; hasEOL: boolean }
export interface Word { page: number; text: string; from: [number, number]; to: [number, number]; size: number }
type Content = { items: Item[]; styles: Record<string, object>; lang: null };

const home = new URL("pdf/", location.href).href;
/** Where the library finds its fonts, letter tables and decoders. */
export const ASSETS = { cMapUrl: `${home}cmaps/`, cMapPacked: true, standardFontDataUrl: `${home}standard_fonts/`, wasmUrl: `${home}wasm/`, iccUrl: `${home}iccs/` };

const STYLE = { scan: { ascent: 0.8, descent: -0.2, vertical: false, fontFamily: "sans-serif" } };
const PICTURES = new Set([lib.OPS.paintImageXObject, lib.OPS.paintInlineImageXObject, lib.OPS.paintImageMaskXObject]);

export function scans(doc: lib.PDFDocumentProxy, gone: () => boolean, told: (page: number, left: number) => void) {
  const pages = new Map<number, Promise<lib.PDFPageProxy>>();
  const read = new Map<number, Promise<Item[]>>();
  const scanned = new Set<number>();
  /** Two at a time, the page asked for last goes first. */
  const queue: (() => Promise<void>)[] = [];
  let busy = 0;
  const pump = () => {
    while (busy < 2 && queue.length) {
      busy++;
      queue.pop()!().finally(() => (busy--, pump()));
    }
  };

  async function words(p: lib.PDFPageProxy): Promise<Item[]> {
    const one = p.getViewport({ scale: 1 });
    const v = p.getViewport({ scale: Math.min(230 / 72, 4000 / Math.max(one.width, one.height)) });
    const c = document.createElement("canvas");
    c.width = v.width;
    c.height = v.height;
    await p.render({ canvas: c, viewport: v }).promise;
    const png = new Uint8Array(await (await new Promise<Blob>((ok, no) => c.toBlob((b) => (b ? ok(b) : no()), "image/jpeg", 0.95))).arrayBuffer());
    c.width = 0;
    const lines = await invoke<Seen[][]>("read_picture", png);
    const out: Item[] = [];
    // Windows sometimes splits a line at a wide space. Its pieces are joined again.
    const rows: Seen[][] = [];
    for (const l of lines.filter((x) => x.length).sort((a, b) => a[0].y - b[0].y)) {
      const [t, b] = [Math.min(...l.map((w) => w.y)), Math.max(...l.map((w) => w.y + w.h))];
      const row = rows.slice(-6).find((r) => {
        const [rt, rb] = [Math.min(...r.map((w) => w.y)), Math.max(...r.map((w) => w.y + w.h))];
        const [x0, x1, l0, l1] = [r[0].x, r[r.length - 1].x + r[r.length - 1].w, l[0].x, l[l.length - 1].x + l[l.length - 1].w];
        const gap = Math.max(l0 - x1, x0 - l1) * v.width;
        return Math.min(b, rb) - Math.max(t, rt) > Math.min(b - t, rb - rt) * 0.6 && gap > -4 && gap < (rb - rt) * v.height * 1.6;
      });
      if (row) row.push(...l), row.sort((p, q) => p.x - q.x);
      else rows.push([...l]);
    }
    for (const line of rows) {
      const top = Math.min(...line.map((w) => w.y));
      const end = Math.max(...line.map((w) => w.y + w.h));
      const deep = /[gjpqy,;()]/.test(line.map((w) => w.t).join(""));
      const tall = (end - top) * v.height;
      const size = tall * (deep ? 1.02 : 1.28);
      const base = end * v.height - (deep ? tall * 0.21 : 0);
      line.forEach((w, k) => {
        const next = line[k + 1];
        const x1 = next && next.x > w.x ? next.x : w.x + w.w;
        const a = v.convertToPdfPoint(w.x * v.width, base);
        const b = v.convertToPdfPoint(x1 * v.width, base);
        const up = v.convertToPdfPoint(w.x * v.width, base - size);
        out.push({
          str: w.t + (next ? " " : ""), dir: "ltr", width: Math.hypot(b[0] - a[0], b[1] - a[1]), height: size / v.scale,
          transform: [(up[1] - a[1]), -(up[0] - a[0]), up[0] - a[0], up[1] - a[1], a[0], a[1]], fontName: "scan", hasEOL: !next,
        });
      });
    }
    return out;
  }
  const look = (n: number, p: lib.PDFPageProxy) => {
    let r = read.get(n);
    if (!r) {
      r = new Promise<Item[]>((ok) => {
        queue.push(async () => {
          let l: Item[] = [];
          if (!gone()) l = await words(p).catch(() => []);
          if (l.length) scanned.add(n);
          ok(l);
          if (!gone()) told(n, queue.length + busy - 1);
        });
        pump();
      });
      read.set(n, r);
    }
    return r;
  };
  /** A page without text, or a picture with only the stamp of the scanner app. */
  const isScan = async (p: lib.PDFPageProxy, text: string) => {
    const t = text.replace(/\s/g, "");
    if (!t) return true;
    if (t.length > 120) return false;
    const ops = await p.getOperatorList().catch(() => null);
    return !!ops?.fnArray.some((f) => PICTURES.has(f));
  };

  const get = doc.getPage.bind(doc);
  doc.getPage = (n: number) => {
    let r = pages.get(n);
    if (!r) {
      r = get(n).then((p) => {
        const stream = p.streamTextContent.bind(p);
        p.streamTextContent = (o) => {
          const from = stream(o).getReader();
          return new ReadableStream<Content>({
            async start(to) {
              try {
                let text = "";
                for (;;) {
                  const { done, value } = await from.read();
                  if (done) break;
                  text += (value.items as Item[]).map((x) => x.str ?? "").join("");
                  to.enqueue(value);
                }
                if (await isScan(p, text)) {
                  const own = text.replace(/\s/g, "");
                  const items = (await look(n, p)).filter((x) => !own || !own.includes(x.str.trim()));
                  to.enqueue({ items, styles: STYLE, lang: null });
                }
                to.close();
              } catch (e) {
                try {
                  to.error(e);
                } catch { /* nobody is reading any more */ }
              }
            },
            cancel: (why) => from.cancel(why),
          });
        };
        p.getTextContent = async (o) => {
          const from = p.streamTextContent(o).getReader();
          const all: Content = { items: [], styles: {}, lang: null };
          for (;;) {
            const { done, value } = await from.read();
            if (done) return all as never;
            all.items.push(...(value.items as Item[]));
            Object.assign(all.styles, value.styles);
          }
        };
        return p;
      });
      pages.set(n, r);
    }
    return r;
  };

  return {
    scanned,
    async text(n: number) {
      const c = await (await doc.getPage(n)).getTextContent();
      return (c.items as Item[]).map((x) => (x.str ?? "") + (x.hasEOL ? "\n" : "")).join("").trim();
    },
    /** Every word of the scanned pages, for writing them into the file. */
    async all(step: (n: number) => void) {
      const out: Word[] = [];
      for (let n = 1; n <= doc.numPages && !gone(); n++) {
        step(n);
        await (await doc.getPage(n)).getTextContent();
        for (const x of (await read.get(n)) ?? []) {
          const size = Math.hypot(x.transform[2], x.transform[3]) || 1;
          const [a, b] = [x.transform[0] / size, x.transform[1] / size];
          const [ex, ey] = [x.transform[4], x.transform[5]];
          out.push({ page: n, text: x.str + (x.hasEOL ? " " : ""), from: [ex, ey], to: [ex + a * x.width, ey + b * x.width], size });
        }
      }
      return out;
    },
  };
}
