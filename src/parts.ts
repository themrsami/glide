/** Changing what is on the pages of a PDF: take out any text, picture or drawing, and watermarks. */
import { invoke } from "@tauri-apps/api/core";
import * as lib from "pdfjs-dist";
import { button, el, num, toast } from "./jobs";
import { ASSETS } from "./scan";
import type { Seen } from "./view";

type At = number[][];
interface Part { kind: "text" | "picture" | "drawing"; text: string; rect: [number, number, number, number]; at: At; key: string; font: string }
interface Cut { page: number; at: At; notes: boolean; dx?: number; dy?: number; text?: string }
interface Found { text: string; kind: "text" | "picture" | "drawing" | "note"; pages: number; sure: boolean; first: number; cuts: Cut[] }

/** Draws one page without the things that were taken out. */
function sheet(path: string) {
  const host = el("div", "part-page");
  const c = document.createElement("canvas");
  const over = el("div", "part-over");
  host.append(c, over);
  let turn = 0;
  let view: lib.PageViewport | null = null;
  return {
    host,
    over,
    view: () => view,
    async draw(page: number, cuts: Cut[], room: HTMLElement) {
      const my = ++turn;
      const mine = cuts.filter((x) => x.page === page);
      const data = await invoke<ArrayBuffer>("page_show", { path, page, cuts: mine });
      if (my !== turn) return false;
      const task = lib.getDocument({ data: new Uint8Array(data), ...ASSETS });
      try {
        const p = await (await task.promise).getPage(1);
        const one = p.getViewport({ scale: 1 });
        const scale = Math.min((room.clientWidth - 24) / one.width, Math.max((room.clientHeight - 24) / one.height, Math.min(1.1, (room.clientWidth - 24) / one.width)));
        const next = document.createElement("canvas");
        const big = p.getViewport({ scale: scale * devicePixelRatio });
        next.width = big.width;
        next.height = big.height;
        await p.render({ canvas: next, viewport: big }).promise;
        if (my !== turn) return false;
        view = p.getViewport({ scale });
        // Swapped only once it is drawn, so nothing flickers.
        c.width = next.width;
        c.height = next.height;
        c.getContext("2d")!.drawImage(next, 0, 0);
        host.style.width = `${view.width}px`;
        host.style.height = `${view.height}px`;
        return true;
      } finally {
        task.destroy();
      }
    },
    stop: () => (turn++, invoke("page_done")),
  };
}

function dialog(title: string, ok: (v: boolean) => void, stop: () => void) {
  const veil = el("div", "veil");
  const box = el("div", "dialog full");
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-modal", "true");
  const done = (v: boolean) => (veil.remove(), stop(), ok(v));
  box.append(el("h2", "cut", title));
  veil.append(box);
  document.body.append(veil);
  return { veil, box, done };
}
const save = async (i: Seen, cuts: Cut[], copy: boolean) => {
  const name = await invoke<string>("page_cut", { path: i.path, cuts, copy });
  toast(copy ? `${name} made` : "Saved. The old version is in the Recycle Bin");
};
const NAMES = { text: "Text", picture: "Picture", drawing: "Drawing", note: "Note over the page" };

/** True when the file was changed. */
export function editPage(doc: lib.PDFDocumentProxy, i: Seen, first: number) {
  return new Promise<boolean>((ok) => {
    const s = sheet(i.path);
    const { veil, box, done } = dialog(i.name, ok, s.stop);
    const steps: Cut[][] = [];
    let page = first;
    let parts: Part[] = [];
    let chosen = new Set<Part>();
    const room = el("div", "part-room");
    room.tabIndex = -1;
    room.append(s.host);
    const note = el("p", "push");
    note.setAttribute("role", "status");
    const cuts = () => steps.flat();
    const tell = () => {
      const n = chosen.size;
      const p = n === 1 ? [...chosen][0] : null;
      note.textContent = p ? `${NAMES[p.kind]}${p.text ? `: ${p.text.length > 60 ? `${p.text.slice(0, 60)}...` : p.text}` : ""}. Drag it to move it${p.kind === "text" ? ", double-click to change the words" : ""}` : n ? `${num.format(n)} things selected. Drag them, or move with the arrow keys` : parts.length ? "Click something to delete, move or change it. Drag a box around several things." : "Nothing on this page can be changed.";
      out.disabled = every.disabled = !n;
      words.disabled = !(p && p.kind === "text");
      back.disabled = keep.disabled = copy.disabled = !steps.length;
      where.textContent = `${num.format(page)} of ${num.format(doc.numPages)}`;
      prev.disabled = page === 1;
      next.disabled = page === doc.numPages;
      for (const b of s.over.querySelectorAll<HTMLElement>(".part")) b.classList.toggle("on", [...chosen].some((c) => c === map.get(b)));
    };
    const map = new Map<HTMLElement, Part>();
    const boxes = () => {
      const v = s.view();
      if (!v) return;
      // Moved and changed things stay; only what was deleted is gone.
      const gone = new Set(cuts().filter((c) => c.page === page && !c.dx && !c.dy).flatMap((c) => (c.text === undefined ? c.at : c.at.slice(1)).map(String)));
      map.clear();
      const list = parts.filter((p) => !p.at.every((a) => gone.has(String(a)))).map((p) => {
        const [x0, y0] = v.convertToViewportPoint(p.rect[0], p.rect[1]);
        const [x1, y1] = v.convertToViewportPoint(p.rect[2], p.rect[3]);
        return { p, x: Math.min(x0, x1), y: Math.min(y0, y1), w: Math.abs(x1 - x0), h: Math.abs(y1 - y0) };
      });
      // Small things lie over large ones, so each can be reached.
      list.sort((a, b) => b.w * b.h - a.w * a.h);
      s.over.replaceChildren(...list.map(({ p, x, y, w, h }) => {
        const b = el("button", "part");
        b.setAttribute("aria-label", `${NAMES[p.kind]} ${p.text}`);
        Object.assign(b.style, { left: `${x}px`, top: `${y}px`, width: `${w}px`, height: `${h}px` });
        map.set(b, p);
        return b;
      }));
      chosen = new Set([...chosen].filter((p) => list.some((x) => x.p === p)));
    };
    let fine = true;
    const draw = async (fresh = false) => {
      fine = true;
      try {
        if (fresh) {
          chosen.clear();
          s.over.replaceChildren();
          const at = page;
          const got = await invoke<Part[]>("page_parts", { path: i.path, page });
          if (at !== page) return;
          parts = got;
        }
        if (await s.draw(page, cuts(), room)) boxes();
      } catch (e) {
        fine = false;
        toast(String((e as Error)?.message ?? e));
      }
      tell();
      return fine;
    };
    /** A change that the page may refuse: then it is taken back. */
    const step = async (c: Cut[], back: () => void) => {
      steps.push(c);
      if (!(await draw())) steps.pop(), back(), await draw();
    };
    const shift = (list: Part[], dx: number, dy: number) => {
      if (!list.length || (!dx && !dy)) return;
      const move = (k: number) => list.forEach((p) => (p.rect = [p.rect[0] + dx * k, p.rect[1] + dy * k, p.rect[2] + dx * k, p.rect[3] + dy * k]));
      move(1);
      step([{ page, at: list.flatMap((p) => p.at), notes: false, dx, dy }], () => move(-1));
    };
    /** The page's points for a distance on screen. */
    const points = (x: number, y: number) => {
      const v = s.view()!;
      const [a, b] = v.convertToPdfPoint(0, 0);
      const [c, d] = v.convertToPdfPoint(x, y);
      return [c - a, d - b];
    };
    const family = (f: string) => {
      const l = f.toLowerCase();
      const name = f.replace(/[,-].*$/, "").replace(/(MT|PS|Std|Pro)$/, "").replace(/([a-z])([A-Z])/g, "$1 $2");
      const kind = /mono|courier|consol|code/.test(l) ? "monospace" : /times|serif|roman|georgia|garamond|cambria|book|minion|palatino/.test(l) && !/sans/.test(l) ? "serif" : "sans-serif";
      return { family: `"${name}", ${kind === "serif" ? '"Times New Roman"' : kind === "monospace" ? "Consolas" : "Arial"}, ${kind}`, weight: /bold|black|heavy|semibold|demi/.test(l) ? "700" : "400", style: /italic|oblique/.test(l) ? "italic" : "normal" };
    };
    /** Changes the words of a line in place, in a font like the one it has. */
    const rewrite = (p: Part) => {
      const b = [...map].find(([, x]) => x === p)?.[0];
      if (!b) return;
      const f = el("textarea", "part-text") as HTMLTextAreaElement;
      f.value = p.text;
      f.spellcheck = false;
      const h = b.offsetHeight;
      const look = family(p.font);
      Object.assign(f.style, { left: b.style.left, top: b.style.top, minWidth: b.style.width, height: `${h + 4}px`, fontSize: `${h / 1.1}px`, lineHeight: `${h}px`, fontFamily: look.family, fontWeight: look.weight, fontStyle: look.style });
      const fit = () => (f.style.width = "0", (f.style.width = `${f.scrollWidth + 8}px`));
      f.oninput = () => ((f.value = f.value.replace(/[\r\n]+/g, " ")), fit());
      let over = false;
      const end = (keep: boolean) => {
        if (over) return;
        over = true;
        f.remove();
        room.focus();
        const t = f.value.trim();
        if (!keep || !t || t === p.text) return;
        const [was, wide] = [p.text, p.rect[2]];
        p.text = t;
        // Near enough until the page is read again: letters are about as wide as before.
        p.rect[2] = p.rect[0] + ((wide - p.rect[0]) * t.length) / Math.max(1, was.length);
        step([{ page, at: p.at, notes: false, text: t }], () => ((p.text = was), (p.rect[2] = wide)));
      };
      f.onkeydown = (e) => {
        e.stopPropagation();
        if (e.key === "Enter") e.preventDefault(), end(true);
        if (e.key === "Escape") end(false);
      };
      f.onblur = () => end(true);
      s.over.append(f);
      fit();
      f.focus();
      f.select();
    };
    s.over.ondblclick = (e) => {
      const p = map.get(e.target as HTMLElement);
      if (p?.kind === "text") (chosen = new Set([p])), tell(), rewrite(p);
    };
    s.over.onpointerdown = (d) => {
      if (d.button || (d.target as HTMLElement).tagName === "TEXTAREA") return;
      room.focus();
      const hit = map.get(d.target as HTMLElement);
      // Dragging what is selected moves it.
      if (hit && !d.ctrlKey && !d.shiftKey) {
        if (!chosen.has(hit)) (chosen = new Set([hit])), tell();
        const els = [...map].filter(([, p]) => chosen.has(p)).map(([e]) => e);
        let moving = false;
        const move = (m: PointerEvent) => {
          const [x, y] = [m.clientX - d.clientX, m.clientY - d.clientY];
          if (!moving && Math.hypot(x, y) < 4) return;
          moving = true;
          els.forEach((e) => (e.style.transform = `translate(${x}px, ${y}px)`));
          s.over.classList.add("moving");
        };
        const up = (u: PointerEvent) => {
          removeEventListener("pointermove", move);
          removeEventListener("pointerup", up);
          s.over.classList.remove("moving");
          if (!moving) return;
          const [dx, dy] = points(u.clientX - d.clientX, u.clientY - d.clientY);
          shift([...chosen], dx, dy);
          boxes();
          tell();
        };
        addEventListener("pointermove", move);
        addEventListener("pointerup", up);
        return;
      }
      const was = new Set(d.ctrlKey || d.shiftKey ? chosen : []);
      const o = s.over.getBoundingClientRect();
      const band = el("div", "band");
      const move = (m: PointerEvent) => {
        if (!band.isConnected && Math.hypot(m.clientX - d.clientX, m.clientY - d.clientY) < 5) return;
        const [l, t, r, b] = [Math.min(m.clientX, d.clientX), Math.min(m.clientY, d.clientY), Math.max(m.clientX, d.clientX), Math.max(m.clientY, d.clientY)];
        Object.assign(band.style, { left: `${l - o.left}px`, top: `${t - o.top}px`, width: `${r - l}px`, height: `${b - t}px` });
        if (!band.isConnected) s.over.append(band);
        chosen = new Set(was);
        // Only what lies wholly inside, so the background isn't caught.
        for (const [e, p] of map) {
          const q = e.getBoundingClientRect();
          if (q.left >= l - 2 && q.right <= r + 2 && q.top >= t - 2 && q.bottom <= b + 2) chosen.add(p);
        }
        tell();
      };
      const up = () => {
        removeEventListener("pointermove", move);
        removeEventListener("pointerup", up);
        if (band.isConnected) return band.remove();
        chosen = was;
        if (hit) chosen.has(hit) ? chosen.delete(hit) : chosen.add(hit);
        tell();
      };
      addEventListener("pointermove", move);
      addEventListener("pointerup", up);
    };
    const remove = () => {
      if (!chosen.size) return;
      steps.push([{ page, at: [...chosen].flatMap((p) => p.at), notes: false }]);
      chosen.clear();
      boxes();
      draw();
    };
    const everywhere = async () => {
      note.textContent = "Looking on every page";
      every.disabled = true;
      try {
        const l = await invoke<Cut[]>("page_same", { path: i.path, page, at: [...chosen].flatMap((p) => p.at) });
        steps.push(l);
        chosen.clear();
        toast(`Removed on ${num.format(l.length)} ${l.length === 1 ? "page" : "pages"}`);
        boxes();
        await draw();
      } catch (e) {
        toast(String(e));
        tell();
      }
    };
    const undo = () => {
      if (steps.pop()) draw();
    };
    const go = (d: number) => {
      const n = Math.max(1, Math.min(doc.numPages, page + d));
      if (n !== page) (page = n), draw(true);
    };
    const finish = async (asCopy: boolean) => {
      note.textContent = "Saving";
      try {
        await save(i, cuts(), asCopy);
        done(!asCopy);
      } catch (e) {
        toast(String(e));
        tell();
      }
    };
    const out = button("Delete", "btn", remove);
    const words = button("Change text", "btn", () => chosen.size === 1 && rewrite([...chosen][0]));
    const every = button("Delete on every page", "btn", everywhere);
    every.title = "Removes the same thing wherever it is in the same place";
    const back = button("Undo", "btn", undo);
    const prev = button("Previous", "btn", () => go(-1));
    const next = button("Next", "btn", () => go(1));
    const where = el("span", "dim");
    where.style.alignSelf = "center";
    const tools = el("div", "row part-tools");
    tools.append(out, words, every, back, el("span", "grow"), prev, where, next);
    const copy = button("Save as copy", "btn", () => finish(true));
    const keep = button("Save", "btn primary", () => finish(false));
    const row = el("div", "row");
    row.append(note, button("Cancel", "btn", () => done(false)), copy, keep);
    box.append(tools, room, row);
    veil.onkeydown = (e) => {
      e.stopPropagation();
      if (e.key === "Escape") chosen.size ? (chosen.clear(), tell()) : done(false);
      if (e.key === "Delete" || e.key === "Backspace") remove();
      const arrow = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1] }[e.key];
      if (arrow && chosen.size) e.preventDefault(), shift([...chosen], arrow[0] * (e.shiftKey ? 10 : 1), arrow[1] * (e.shiftKey ? 10 : 1)), boxes();
      if ((e.key === "Enter" || e.key === "F2") && chosen.size === 1 && [...chosen][0].kind === "text") e.preventDefault(), rewrite([...chosen][0]);
      if (e.ctrlKey && e.key === "z") undo();
      if (e.ctrlKey && e.key === "a") e.preventDefault(), (chosen = new Set(map.values())), tell();
      if (e.key === "PageDown") e.preventDefault(), go(1);
      if (e.key === "PageUp") e.preventDefault(), go(-1);
    };
    tell();
    room.focus();
    draw(true);
  });
}

/** Finds watermarks and takes out the ones that are ticked. */
export async function removeMarks(i: Seen) {
  toast("Looking for watermarks");
  const found = await invoke<Found[]>("page_marks", { path: i.path });
  if (!found.length) {
    toast("No watermark found. If you see one, it may be part of a scanned picture. Edit page can take out single things");
    return false;
  }
  return new Promise<boolean>((ok) => {
    const s = sheet(i.path);
    const { veil, box, done } = dialog("Remove a watermark", ok, s.stop);
    const on = new Set(found.filter((f) => f.sure));
    const room = el("div", "part-room");
    room.append(s.host);
    const list = el("div", "part-list");
    let shown = found[0].first;
    const cuts = () => [...on].flatMap((f) => f.cuts);
    const draw = () => {
      keep.disabled = copy.disabled = !on.size;
      s.draw(shown, cuts(), room).catch((e) => toast(String(e)));
    };
    for (const f of found) {
      const l = el("label", "part-found");
      const c = el("input") as HTMLInputElement;
      c.type = "checkbox";
      c.checked = on.has(f);
      c.onchange = () => {
        c.checked ? on.add(f) : on.delete(f);
        shown = f.first;
        draw();
      };
      const t = el("span");
      t.append(el("strong", "cut", f.text || NAMES[f.kind]), el("span", "dim", `${NAMES[f.kind]}, on ${num.format(f.pages)} ${f.pages === 1 ? "page" : "pages"}`));
      l.append(c, t);
      list.append(l);
    }
    const finish = async (asCopy: boolean) => {
      keep.disabled = copy.disabled = true;
      try {
        await save(i, cuts(), asCopy);
        done(!asCopy);
      } catch (e) {
        toast(String(e));
        draw();
      }
    };
    const copy = button("Save as copy", "btn", () => finish(true));
    const keep = button("Remove", "btn primary", () => finish(false));
    const mid = el("div", "part-split");
    mid.append(list, room);
    const row = el("div", "row");
    row.append(el("p", "push", "Tick what should go. The page shows how it will look."), button("Cancel", "btn", () => done(false)), copy, keep);
    box.append(mid, row);
    veil.onkeydown = (e) => void (e.stopPropagation(), e.key === "Escape" && done(false));
    keep.focus();
    draw();
  });
}

/** One line of text from the user, or null. */
export function askText(head: string, label: string, go: string) {
  return new Promise<string | null>((ok) => {
    const veil = el("div", "veil");
    const box = el("form", "dialog") as HTMLFormElement;
    const done = (v: string | null) => (veil.remove(), ok(v));
    const f = el("input", "field") as HTMLInputElement;
    f.setAttribute("aria-label", label);
    f.placeholder = label;
    const row = el("div", "row");
    const yes = button(go, "btn primary", () => {});
    yes.type = "submit";
    const no = button("Cancel", "btn", () => done(null));
    no.type = "button";
    row.append(no, yes);
    box.onsubmit = (e) => void (e.preventDefault(), f.value.trim() && done(f.value.trim()));
    box.append(el("h2", "cut", head), f, row);
    veil.append(box);
    veil.onkeydown = (e) => void (e.stopPropagation(), e.key === "Escape" && done(null));
    document.body.append(veil);
    f.focus();
  });
}
