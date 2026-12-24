/** Drawing a signature once and using it again. Kept on this computer only. */
import { button, el } from "./jobs";

const KEY = "signatures";
const saved = (): string[] => JSON.parse(localStorage.getItem(KEY) ?? "[]");

/** The chosen signature as a picture with a clear background, or null. */
export function signature() {
  return new Promise<string | null>((ok) => {
    const veil = el("div", "veil");
    const box = el("div", "dialog");
    box.setAttribute("role", "dialog");
    box.setAttribute("aria-modal", "true");
    const done = (v: string | null) => (veil.remove(), ok(v));
    const list = el("div", "signs");
    const show = () => list.replaceChildren(...saved().map((s, k) => {
      const w = el("span");
      const b = button("", "", () => done(s));
      b.setAttribute("aria-label", `Use signature ${k + 1}`);
      const img = new Image();
      img.src = s;
      b.append(img);
      const x = button("×", "x", () => (localStorage.setItem(KEY, JSON.stringify(saved().filter((y) => y !== s))), show()));
      x.setAttribute("aria-label", `Forget signature ${k + 1}`);
      w.append(b, x);
      return w;
    }));
    show();
    const pad = el("canvas", "pad") as HTMLCanvasElement;
    const c = pad.getContext("2d")!;
    const k = 2 * devicePixelRatio;
    let [x0, y0, x1, y1] = [1e9, 1e9, 0, 0];
    const clear = () => {
      pad.width = pad.clientWidth * k;
      pad.height = pad.clientHeight * k;
      c.scale(k, k);
      Object.assign(c, { lineCap: "round", lineJoin: "round", strokeStyle: "#1c2c50", lineWidth: 2.6 });
      [x0, y0, x1, y1] = [1e9, 1e9, 0, 0];
      use.disabled = true;
    };
    let last: [number, number] | null = null;
    let mid: [number, number] = [0, 0];
    pad.onpointerdown = (e) => {
      pad.setPointerCapture(e.pointerId);
      last = mid = [e.offsetX, e.offsetY];
    };
    pad.onpointermove = (e) => {
      if (!last) return;
      for (const p of e.getCoalescedEvents?.() ?? [e]) {
        const r = pad.getBoundingClientRect();
        const at: [number, number] = [p.clientX - r.left, p.clientY - r.top];
        const m: [number, number] = [(last[0] + at[0]) / 2, (last[1] + at[1]) / 2];
        c.beginPath();
        c.moveTo(...mid);
        c.quadraticCurveTo(...last, ...m);
        c.stroke();
        [last, mid] = [at, m];
        [x0, y0, x1, y1] = [Math.min(x0, at[0]), Math.min(y0, at[1]), Math.max(x1, at[0]), Math.max(y1, at[1])];
      }
      use.disabled = false;
    };
    pad.onpointerup = () => (last = null);
    const keep = el("input") as HTMLInputElement;
    keep.type = "checkbox";
    keep.checked = true;
    const label = el("label", "check");
    label.append(keep, "Keep it on this computer for next time");
    const use = button("Use", "btn primary", () => {
      // Only the part that was drawn on.
      const [l, t] = [Math.max(0, x0 - 6), Math.max(0, y0 - 6)];
      const out = document.createElement("canvas");
      out.width = (Math.min(pad.clientWidth, x1 + 6) - l) * k;
      out.height = (Math.min(pad.clientHeight, y1 + 6) - t) * k;
      out.getContext("2d")!.drawImage(pad, -l * k, -t * k);
      const url = out.toDataURL("image/png");
      if (keep.checked) localStorage.setItem(KEY, JSON.stringify([url, ...saved()].slice(0, 6)));
      done(url);
    });
    const row = el("div", "row");
    const wipe = button("Start over", "btn push", clear);
    row.append(wipe, button("Cancel", "btn", () => done(null)), use);
    box.append(el("h2", "", "Your signature"), list, el("p", "", "Draw it here with the mouse, a pen or a finger."), pad, label, row);
    veil.onkeydown = (e) => void (e.stopPropagation(), e.key === "Escape" && done(null));
    veil.append(box);
    document.body.append(veil);
    clear();
    (list.querySelector("button") ?? wipe).focus();
  });
}
