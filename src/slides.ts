/** A light PowerPoint renderer: text, pictures, fills and tables in their real
 *  places. Charts and effects are left to PowerPoint. */
import { convertFileSrc } from "@tauri-apps/api/core";
import JSZip from "jszip";
import { el } from "./jobs";
import type { Extra } from "./view";

const PX = 9525; // EMU per pixel
const kids = (e: Element | null | undefined, n: string) => [...(e?.children ?? [])].filter((c) => c.localName === n);
const kid = (e: Element | null | undefined, ...path: string[]): Element | undefined => path.reduce<Element | undefined>((x, n) => kids(x, n)[0], e ?? undefined);
const attr = (e: Element | undefined, n: string) => e?.getAttribute(n) ?? undefined;
const int = (e: Element | undefined, n: string) => Number(attr(e, n) ?? 0);

interface Part { path: string; doc: Element; rels: Map<string, string> }
interface Deck { zip: JSZip; colors: Map<string, string>; parts: Map<string, Promise<Part>>; pics: Map<string, Promise<string>> }

async function part(d: Deck, path: string): Promise<Part> {
  let p = d.parts.get(path);
  if (!p) {
    p = (async () => {
      const read = async (f: string) => new DOMParser().parseFromString((await d.zip.file(f)?.async("text")) ?? "<x/>", "application/xml").documentElement;
      const cut = path.lastIndexOf("/");
      const rel = await read(`${path.slice(0, cut)}/_rels/${path.slice(cut + 1)}.rels`);
      const rels = new Map(kids(rel, "Relationship").map((r) => {
        const t = r.getAttribute("Target")!;
        return [r.getAttribute("Id")!, t.startsWith("/") ? t.slice(1) : decodeURI(new URL(t, `http://x/${path}`).pathname.slice(1))];
      }));
      return { path, doc: await read(path), rels };
    })();
    d.parts.set(path, p);
  }
  return p;
}
const relOf = (p: Part, kind: string) => [...p.rels.values()].find((t) => t.includes(`/${kind}/`));

const ALIAS: Record<string, string> = { bg1: "lt1", tx1: "dk1", bg2: "lt2", tx2: "dk2" };
function color(d: Deck, fill: Element | undefined): string | undefined {
  const c = fill?.children[0];
  if (!c) return;
  let hex = c.localName === "srgbClr" ? attr(c, "val") : c.localName === "sysClr" ? attr(c, "lastClr") : c.localName === "schemeClr" ? d.colors.get(ALIAS[attr(c, "val")!] ?? attr(c, "val")!) : undefined;
  if (!hex) return;
  const mod = kid(c, "lumMod"), off = kid(c, "lumOff"), alpha = kid(c, "alpha");
  let css = `#${hex}`;
  // Brightness changes are approximated by mixing with black or white.
  if (off) css = `color-mix(in srgb, ${css} ${100 - int(off, "val") / 1000}%, white)`;
  else if (mod) css = `color-mix(in srgb, ${css} ${int(mod, "val") / 1000}%, black)`;
  return alpha ? `color-mix(in srgb, ${css} ${int(alpha, "val") / 1000}%, transparent)` : css;
}
function paint(d: Deck, pr: Element | undefined): string | undefined {
  const s = kid(pr, "solidFill");
  if (s) return color(d, s);
  const g = kid(pr, "gradFill");
  if (!g) return;
  const stops = kids(kid(g, "gsLst"), "gs").map((x) => `${color(d, x) ?? "transparent"} ${int(x, "pos") / 1000}%`);
  return stops.length > 1 ? `linear-gradient(${int(kid(g, "lin"), "ang") / 60000 + 90}deg, ${stops.join(", ")})` : undefined;
}
async function pic(d: Deck, p: Part, blip: Element | undefined) {
  const id = [...(blip?.attributes ?? [])].find((a) => a.localName === "embed")?.value;
  const path = id && p.rels.get(id);
  if (!path || !d.zip.file(path)) return;
  let u = d.pics.get(path);
  if (!u) {
    const type = /\.svg$/i.test(path) ? "image/svg+xml" : "";
    u = d.zip.file(path)!.async("blob").then((b) => URL.createObjectURL(type ? new Blob([b], { type }) : b));
    d.pics.set(path, u);
  }
  return u;
}

const holder = (sp: Element) => kid(sp, "nvSpPr", "nvPr", "ph") ?? kid(sp, "nvPicPr", "nvPr", "ph");
function match(p: Part | undefined, ph: Element): Element | undefined {
  const all = kids(kid(p?.doc, "cSld", "spTree"), "sp").filter(holder);
  const type = attr(ph, "type") ?? "body";
  const same = (t: string) => (t === "ctrTitle" ? "title" : t === "subTitle" || t === "obj" ? "body" : t);
  return all.find((s) => attr(holder(s), "idx") && attr(holder(s), "idx") === attr(ph, "idx")) ?? all.find((s) => same(attr(holder(s), "type") ?? "body") === same(type));
}

type Box = { x: number; y: number; w: number; h: number };
async function shapes(d: Deck, p: Part, tree: Element | undefined, out: HTMLElement, up: Part[], own: boolean, map: (b: Box) => Box) {
  for (const s of tree?.children ?? []) {
    if (s.localName === "grpSp") {
      const x = kid(s, "grpSpPr", "xfrm");
      const [o, e, co, ce] = ["off", "ext", "chOff", "chExt"].map((n) => kid(x, n));
      const kx = int(ce, "cx") ? int(e, "cx") / int(ce, "cx") : 1, ky = int(ce, "cy") ? int(e, "cy") / int(ce, "cy") : 1;
      await shapes(d, p, s, out, up, own, (b) => map(x ? { x: int(o, "x") + (b.x - int(co, "x")) * kx, y: int(o, "y") + (b.y - int(co, "y")) * ky, w: b.w * kx, h: b.h * ky } : b));
      continue;
    }
    if (!["sp", "pic", "graphicFrame", "cxnSp"].includes(s.localName)) continue;
    const ph = holder(s);
    if (ph && !own) continue; // placeholders on layouts are only hints
    const pr = kid(s, "spPr");
    const like = ph ? up.map((u) => match(u, ph)).filter((x): x is Element => !!x) : [];
    const x = kid(pr, "xfrm") ?? kid(s, "xfrm") ?? like.map((l) => kid(l, "spPr", "xfrm")).find(Boolean);
    if (!x) continue;
    const b = map({ x: int(kid(x, "off"), "x"), y: int(kid(x, "off"), "y"), w: int(kid(x, "ext"), "cx"), h: int(kid(x, "ext"), "cy") });
    const e = el("div", "shape");
    const turn = int(x, "rot") / 60000;
    Object.assign(e.style, { left: `${b.x / PX}px`, top: `${b.y / PX}px`, width: `${b.w / PX}px`, height: `${b.h / PX}px`, rotate: turn ? `${turn}deg` : "" });
    out.append(e);
    const fill = paint(d, pr) ?? (kid(pr, "noFill") ? undefined : color(d, kid(s, "style", "fillRef")));
    if (fill && s.localName !== "cxnSp") e.style.background = fill;
    const ln = kid(pr, "ln");
    const lc = color(d, kid(ln, "solidFill")) ?? (s.localName === "cxnSp" ? color(d, kid(s, "style", "lnRef")) : undefined);
    if (lc) s.localName === "cxnSp" ? (e.style.borderTop = `${Math.max(1, int(ln, "w") / PX)}px solid ${lc}`) : (e.style.outline = `${Math.max(1, int(ln, "w") / PX)}px solid ${lc}`);
    const geo = attr(kid(pr, "prstGeom"), "prst");
    if (geo === "ellipse") e.style.borderRadius = "50%";
    if (geo === "roundRect") e.style.borderRadius = `${Math.min(b.w, b.h) / PX / 6}px`;
    const blip = kid(s, "blipFill", "blip") ?? kid(pr, "blipFill", "blip");
    if (blip) {
      const u = await pic(d, p, blip);
      const r = kid(s, "blipFill", "srcRect");
      if (u) {
        const img = new Image();
        const [l, t, rr, bb] = ["l", "t", "r", "b"].map((n) => int(r, n) / 1000);
        const [w, h] = [100 - l - rr, 100 - t - bb];
        img.src = u;
        img.style.cssText = `position:absolute;width:${1e4 / w}%;height:${1e4 / h}%;left:${(-l * 100) / w}%;top:${(-t * 100) / h}%`;
        e.style.overflow = "hidden";
        e.append(img);
      }
    }
    const tbl = kid(s, "graphic", "graphicData", "tbl");
    if (tbl) e.append(grid(d, tbl));
    else if (s.localName === "graphicFrame") e.classList.add("chart"), e.append(el("span", "", "Open in PowerPoint to see this chart"));
    const ink = color(d, kid(s, "style", "fontRef"));
    if (ink) e.style.color = ink;
    const body = kid(s, "txBody");
    if (body) e.append(words(d, body, like, up, attr(ph, "type") ?? (ph ? "body" : "")));
  }
}

function grid(d: Deck, tbl: Element) {
  const t = el("table");
  for (const r of kids(tbl, "tr")) {
    const tr = el("tr");
    tr.style.height = `${int(r, "h") / PX}px`;
    for (const c of kids(r, "tc")) {
      if (attr(c, "hMerge") || attr(c, "vMerge")) continue;
      const td = el("td") as HTMLTableCellElement;
      td.colSpan = int(c, "gridSpan") || 1;
      td.rowSpan = int(c, "rowSpan") || 1;
      td.style.background = paint(d, kid(c, "tcPr")) ?? "";
      const b = kid(c, "txBody");
      if (b) td.append(words(d, b, [], [], "cell"));
      tr.append(td);
    }
    t.append(tr);
  }
  return t;
}

function words(d: Deck, body: Element, like: Element[], up: Part[], type: string) {
  const out = el("div", "words");
  const bp = [kid(body, "bodyPr"), ...like.map((l) => kid(l, "txBody", "bodyPr"))];
  const first = (n: string) => bp.map((b) => attr(b, n)).find(Boolean);
  const anchor = first("anchor");
  out.style.justifyContent = anchor === "ctr" ? "center" : anchor === "b" ? "flex-end" : "";
  if (type !== "cell") out.style.padding = `${Number(first("tIns") ?? 45720) / PX}px ${Number(first("rIns") ?? 91440) / PX}px ${Number(first("bIns") ?? 45720) / PX}px ${Number(first("lIns") ?? 91440) / PX}px`;
  const shrink = (int(kid(bp[0], "normAutofit"), "fontScale") || 100000) / 100000;
  const master = kid(up.at(-1)?.doc, "txStyles", /title/i.test(type) && type !== "subTitle" ? "titleStyle" : type && type !== "cell" ? "bodyStyle" : "otherStyle");
  for (const par of kids(body, "p")) {
    const pp = kid(par, "pPr");
    const lv = `lvl${int(pp, "lvl") + 1}pPr`;
    const chain = [pp, kid(body, "lstStyle", lv), ...like.map((l) => kid(l, "txBody", "lstStyle", lv)), type ? kid(master, lv) : undefined];
    const look = [...chain.slice(1).map((c) => kid(c, "defRPr"))];
    const row = el("p");
    const al = chain.map((c) => attr(c, "algn")).find(Boolean);
    row.style.textAlign = al === "ctr" ? "center" : al === "r" ? "right" : "";
    const dent = Number(chain.map((c) => attr(c, "marL")).find(Boolean) ?? 0) / PX;
    if (dent) row.style.paddingLeft = `${dent}px`;
    const style = (e: HTMLElement, r: Element | undefined) => {
      const all = [r, ...look];
      const get = (n: string) => all.map((x) => attr(x, n)).find((v) => v !== undefined);
      e.style.fontSize = `${((Number(get("sz") ?? 1800) / 100) * 96 * shrink) / 72}px`;
      if (get("b") === "1") e.style.fontWeight = "700";
      if (get("i") === "1") e.style.fontStyle = "italic";
      if ((get("u") ?? "none") !== "none") e.style.textDecoration = "underline";
      const c = all.map((x) => color(d, kid(x, "solidFill"))).find(Boolean);
      if (c) e.style.color = c;
      const f = all.map((x) => attr(kid(x, "latin"), "typeface")).find(Boolean);
      if (f && !f.startsWith("+")) e.style.fontFamily = `"${f.replace(/"/g, "")}", sans-serif`;
    };
    const runs = [...par.children].filter((r) => ["r", "br", "fld"].includes(r.localName));
    const mark = chain.map((c) => (kid(c, "buNone") ? "" : attr(kid(c, "buChar"), "char") ?? (kid(c, "buAutoNum") ? "#" : undefined))).find((x) => x !== undefined);
    if (mark && runs.length) {
      const m = el("span", "mark", mark === "#" ? `${kids(body, "p").indexOf(par) + 1}.` : /[\uE000-\uF8FF]/.test(mark) ? "•" : mark);
      style(m, kid(runs[0], "rPr"));
      row.append(m);
    }
    for (const r of runs) {
      if (r.localName === "br") {
        row.append(document.createElement("br"));
        continue;
      }
      const s = el("span", "", kid(r, "t")?.textContent ?? "");
      style(s, kid(r, "rPr"));
      row.append(s);
    }
    if (!runs.length) style(row, kid(par, "endParaRPr")), row.append(document.createElement("br"));
    out.append(row);
  }
  return out;
}

export async function slides(box: HTMLElement, path: string, full: boolean): Promise<Extra> {
  const zip = await JSZip.loadAsync(await (await fetch(convertFileSrc(path))).arrayBuffer());
  const d: Deck = { zip, colors: new Map(), parts: new Map(), pics: new Map() };
  const main = await part(d, "ppt/presentation.xml");
  const sz = kid(main.doc, "sldSz");
  const [w, h] = [int(sz, "cx") / PX || 960, int(sz, "cy") / PX || 540];
  const theme = [...main.rels.values()].find((t) => t.includes("/theme/")) ?? "ppt/theme/theme1.xml";
  for (const c of kid((await part(d, theme)).doc, "themeElements", "clrScheme")?.children ?? []) {
    const v = c.children[0];
    d.colors.set(c.localName, attr(v, "lastClr") ?? attr(v, "val") ?? "000000");
  }
  const ids = kids(kid(main.doc, "sldIdLst"), "sldId").map((s) => main.rels.get([...s.attributes].find((a) => a.localName === "id" && a.prefix)?.value ?? ""));
  const list = el("div", "deck");
  const draw = async (host: HTMLElement, f: string) => {
    const s = await part(d, f);
    const lay = relOf(s, "slideLayouts"), layout = lay ? await part(d, lay) : undefined;
    const mas = layout && relOf(layout, "slideMasters"), master = mas ? await part(d, mas) : undefined;
    const page = el("div", "slide-page");
    page.style.cssText = `width:${w}px;height:${h}px`;
    const chain = [s, layout, master].filter((x): x is Part => !!x);
    for (const c of chain) {
      const bg = kid(c.doc, "cSld", "bg");
      if (!bg) continue;
      const u = await pic(d, c, kid(bg, "bgPr", "blipFill", "blip"));
      page.style.background = u ? `center / cover url(${u})` : paint(d, kid(bg, "bgPr")) ?? color(d, kid(bg, "bgRef")) ?? "#fff";
      break;
    }
    page.style.color = `#${d.colors.get("dk1") ?? "000000"}`;
    const same = (b: Box) => b;
    if (attr(s.doc, "showMasterSp") !== "0") {
      if (master && attr(layout?.doc, "showMasterSp") !== "0") await shapes(d, master, kid(master.doc, "cSld", "spTree"), page, [], false, same);
      if (layout) await shapes(d, layout, kid(layout.doc, "cSld", "spTree"), page, [], false, same);
    }
    await shapes(d, s, kid(s.doc, "cSld", "spTree"), page, chain.slice(1), true, same);
    host.replaceChildren(page);
    fit();
  };
  // Slides are built as they come into view, so long decks open at once.
  const seen = new IntersectionObserver((es) => {
    for (const e of es) {
      if (!e.isIntersecting) continue;
      seen.unobserve(e.target);
      const t = e.target as HTMLElement;
      draw(t, t.dataset.f!).catch(() => t.replaceChildren(el("span", "dim", "This slide can't be shown")));
    }
  }, { root: list, rootMargin: "600px" });
  for (const f of ids) {
    if (!f) continue;
    const s = el("div", "slide");
    s.style.aspectRatio = `${w} / ${h}`;
    s.dataset.f = f;
    list.append(s);
    seen.observe(s);
  }
  const fit = () => list.style.setProperty("--k", String((list.querySelector<HTMLElement>(".slide")?.clientWidth ?? w) / w));
  new ResizeObserver(fit).observe(list);
  box.classList.add("fill");
  box.append(list);
  if (full) list.tabIndex = 0;
  return { meta: `${ids.length} ${ids.length === 1 ? "slide" : "slides"}` };
}
