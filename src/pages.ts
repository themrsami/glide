/** Putting the pages of a PDF in order: move, turn, take out, add from other files. */
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import * as lib from "pdfjs-dist";
import { button, el, num, toast } from "./jobs";
import type { Seen } from "./view";

interface Leaf { from: number; page: number; turn: number; on: boolean; el: HTMLElement }

/** True when the document was changed on disk. */
export function organise(doc: lib.PDFDocumentProxy, i: Seen, pick: () => Promise<string[] | null>) {
  return new Promise<boolean>((ok) => {
    const veil = el("div", "veil");
    const box = el("div", "dialog full");
    box.setAttribute("role", "dialog");
    box.setAttribute("aria-modal", "true");
    const others: { path: string; task: lib.PDFDocumentLoadingTask }[] = [];
    const docs = [doc];
    let leaves: Leaf[] = [];
    const past: Leaf[][] = [];
    const done = (v: boolean) => (veil.remove(), drawer.disconnect(), others.forEach((o) => o.task.destroy()), ok(v));
    const grid = el("div", "leaves");
    const note = el("p");
    note.setAttribute("role", "status");
    const drawer = new IntersectionObserver((l) => l.forEach(async (x) => {
      if (!x.isIntersecting) return;
      drawer.unobserve(x.target);
      const leaf = leaves.find((f) => f.el === x.target);
      if (!leaf) return;
      const p = await docs[leaf.from].getPage(leaf.page);
      const one = p.getViewport({ scale: 1 });
      const v = p.getViewport({ scale: (140 * devicePixelRatio) / Math.max(one.width, one.height) });
      const c = leaf.el.querySelector("canvas")!;
      c.width = v.width;
      c.height = v.height;
      c.style.width = `${v.width / devicePixelRatio}px`;
      await p.render({ canvas: c, viewport: v }).promise.catch(() => {});
    }), { root: grid, rootMargin: "300px" });
    let anchor = 0;
    const draw = () => {
      const had = document.activeElement as HTMLElement | null;
      const list = leaves.map((f, k) => {
        f.el.classList.toggle("on", f.on);
        f.el.lastElementChild!.textContent = num.format(k + 1);
        f.el.querySelector("canvas")!.style.rotate = `${f.turn}deg`;
        return f.el;
      });
      // Moving elements takes the focus away, and Delete would go nowhere.
      if (list.length !== grid.childElementCount || list.some((x, k) => grid.children[k] !== x)) {
        grid.replaceChildren(...list);
        (had?.isConnected && had !== document.body ? had : (leaves.find((f) => f.on) ?? leaves[0]).el).focus({ preventScroll: true });
      }
      const n = leaves.filter((f) => f.on).length;
      note.textContent = n ? `${num.format(n)} of ${num.format(leaves.length)} pages selected` : "Drag pages into another order. Ctrl or Shift selects several.";
      for (const b of needs) b.disabled = !n;
      back.disabled = !past.length;
      keep.disabled = copy.disabled = !past.length;
      take.disabled = !n || n === leaves.length;
    };
    const step = () => past.push(leaves.map((f) => ({ ...f })));
    const add = (from: number, page: number): Leaf => {
      const b = el("button", "leaf");
      const pic = el("span");
      pic.append(document.createElement("canvas"));
      b.append(pic, el("span", "dim"));
      const me = () => leaves.findIndex((f) => f.el === b);
      b.onpointerdown = (d) => {
        if (d.button) return;
        const k = me();
        const was = leaves[k].on;
        if (d.shiftKey) leaves.forEach((f, n) => (f.on = n >= Math.min(anchor, k) && n <= Math.max(anchor, k)));
        else if (d.ctrlKey) leaves[k].on = !was;
        else if (!was) leaves.forEach((f, n) => (f.on = n === k));
        if (!d.shiftKey) anchor = k;
        draw();
        b.focus();
        let moved = false;
        const move = (m: PointerEvent) => {
          if (!moved && Math.hypot(m.clientX - d.clientX, m.clientY - d.clientY) < 6) return;
          if (!moved) step(), (moved = true), leaves.forEach((f) => f.el.classList.toggle("moving", f.on));
          const r = grid.getBoundingClientRect();
          if (m.clientY > r.bottom - 30) grid.scrollTop += 12;
          if (m.clientY < r.top + 30) grid.scrollTop -= 12;
          const over = document.elementFromPoint(m.clientX, m.clientY)?.closest(".leaf");
          const target = leaves.findIndex((f) => f.el === over);
          if (target < 0 || leaves[target].on) return;
          const q = over!.getBoundingClientRect();
          const held = leaves.filter((f) => f.on);
          const rest = leaves.filter((f) => !f.on);
          const at = rest.indexOf(leaves[target]) + (m.clientX > q.left + q.width / 2 ? 1 : 0);
          leaves = [...rest.slice(0, at), ...held, ...rest.slice(at)];
          draw();
        };
        const up = () => {
          removeEventListener("pointermove", move);
          removeEventListener("pointerup", up);
          leaves.forEach((f) => f.el.classList.remove("moving"));
          if (!moved && was && !d.ctrlKey && !d.shiftKey) leaves.forEach((f) => (f.on = f.el === b)), draw();
        };
        addEventListener("pointermove", move);
        addEventListener("pointerup", up);
      };
      drawer.observe(b);
      return { from, page, turn: 0, on: false, el: b };
    };
    const spin = (d: number) => (step(), (leaves = leaves.map((f) => (f.on ? { ...f, turn: f.turn + d } : f))), draw());
    const drop = () => {
      const n = leaves.filter((f) => f.on).length;
      if (!n || n === leaves.length) return;
      step();
      leaves = leaves.filter((f) => !f.on);
      draw();
    };
    const undo = () => {
      const p = past.pop();
      if (p) (leaves = p), draw();
    };
    const order = (l = leaves) => l.map(({ from, page, turn }) => ({ from, page, turn }));
    const save = async (asCopy: boolean, l = leaves) => {
      note.textContent = "Saving";
      try {
        const name = await invoke<string>("pdf_arrange", { path: i.path, others: others.map((o) => o.path), order: order(l), copy: asCopy });
        toast(asCopy ? `${name} made` : "Saved. The old version is in the Recycle Bin");
        done(!asCopy);
      } catch (e) {
        const locked = String(e).split("LOCKED|")[1];
        toast(locked ? `${locked.split("\\").pop()} needs its password. Open it once first` : String(e));
        draw();
      }
    };
    const insert = async () => {
      for (const path of (await pick()) ?? []) {
        const task = lib.getDocument({ url: convertFileSrc(path), password: (await invoke<string | null>("key_of", { path })) ?? undefined });
        try {
          const d = await task.promise;
          step();
          others.push({ path, task });
          docs.push(d);
          const k = leaves.findLastIndex((f) => f.on);
          leaves.splice(k < 0 ? leaves.length : k + 1, 0, ...Array.from({ length: d.numPages }, (_, n) => add(docs.length - 1, n + 1)));
          draw();
        } catch {
          toast(`${path.split("\\").pop()} can't be opened. If it has a password, open it once first`);
        }
      }
    };
    const left = button("Turn left", "btn", () => spin(-90));
    const right = button("Turn right", "btn", () => spin(90));
    const out = button("Delete", "btn", drop);
    const take = button("Selected as new file", "btn", () => save(true, leaves.filter((f) => f.on)));
    const back = button("Undo", "btn", undo);
    const needs = [left, right, out];
    const tools = el("div", "row");
    tools.style.justifyContent = "flex-start";
    tools.style.flexWrap = "wrap";
    tools.append(left, right, out, take, button("Add another PDF", "btn", insert), back);
    const copy = button("Save as copy", "btn", () => save(true));
    const keep = button("Save", "btn primary", () => save(false));
    const row = el("div", "row");
    note.className = "push";
    row.append(note, button("Cancel", "btn", () => done(false)), copy, keep);
    leaves = Array.from({ length: doc.numPages }, (_, k) => add(0, k + 1));
    box.append(el("h2", "cut", i.name), tools, grid, row);
    veil.append(box);
    veil.onkeydown = (e) => {
      e.stopPropagation();
      if (e.key === "Escape") done(false);
      if (e.key === "Delete") drop();
      if (e.ctrlKey && e.key === "z") undo();
      if (e.ctrlKey && e.key === "a") e.preventDefault(), leaves.forEach((f) => (f.on = true)), draw();
    };
    document.body.append(veil);
    draw();
    grid.querySelector<HTMLElement>(".leaf")?.focus();
  });
}
