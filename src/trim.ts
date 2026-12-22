/** Cutting and shrinking a video from inside the player. */
import { invoke } from "@tauri-apps/api/core";
import { button, el, toast } from "./jobs";
import type { Player } from "./player";

const clock = (s: number) => `${Math.floor(s / 60)}:${(s % 60).toFixed(1).padStart(4, "0")}`;

export function trimmer(p: Player, path: string) {
  const v = p.media;
  const rail = p.root.querySelector<HTMLElement>(".rail")!;
  let [a, b] = [0, 0];
  let panel: HTMLElement | null = null;
  let parts: HTMLElement[] = [];
  let draw = () => {};

  const close = () => {
    panel?.remove();
    panel = null;
    parts.forEach((x) => x.remove());
    p.root.classList.remove("trimming");
  };
  const open = () => {
    if (!v.duration) return toast("Wait until the video has loaded");
    [a, b] = [0, v.duration];
    p.root.classList.add("trimming");
    p.root.classList.remove("idle");
    const span = el("i", "part");
    const edge = (first: boolean) => {
      const e = el("i", "edge");
      e.onpointerdown = (d) => {
        d.stopPropagation();
        e.setPointerCapture(d.pointerId);
        v.pause();
        e.onpointermove = (m) => {
          const r = rail.getBoundingClientRect();
          const t = Math.max(0, Math.min(1, (m.clientX - r.left) / r.width)) * v.duration;
          if (first) a = Math.min(t, b - 0.2);
          else b = Math.max(t, a + 0.2);
          if (!v.seeking) v.currentTime = first ? a : b;
          draw();
        };
        e.onpointerup = () => ((e.onpointermove = null), (v.currentTime = first ? a : b));
      };
      return e;
    };
    parts = [span, edge(true), edge(false)];
    rail.append(...parts);
    const from = button("", "pill", () => set(true));
    from.title = "Start where the video is now (I)";
    const to = button("", "pill", () => set(false));
    to.title = "End where the video is now (O)";
    const long = el("span", "time");
    const size = el("select") as HTMLSelectElement;
    size.setAttribute("aria-label", "Quality");
    size.append(...[["0", "Same quality"], ["1080", "1080p"], ["720", "720p"], ["480", "480p"]].map(([x, t]) => new Option(t, x)));
    const save = button("Save a copy", "pill go", async () => {
      const whole = a < 0.05 && b > v.duration - 0.05;
      if (whole && size.value === "0") return toast("Move the start or the end first, or choose a smaller quality");
      v.pause();
      try {
        await invoke("video_make", { paths: [path], span: whole ? null : [a, b], height: Number(size.value) });
        toast("Saving a copy next to the original. The folder window shows the progress");
        close();
      } catch (e) {
        toast(String(e));
      }
    });
    const x = button("Cancel", "pill", close);
    panel = el("div", "trim");
    panel.append(from, to, long, el("span", "grow"), size, save, x);
    for (const c of panel.querySelectorAll<HTMLElement>("button, select")) c.tabIndex = -1;
    draw = () => {
      from.textContent = `Start ${clock(a)}`;
      to.textContent = `End ${clock(b)}`;
      long.textContent = `${clock(b - a)} long`;
      const at = (t: number) => `${(t / v.duration) * 100}%`;
      span.style.left = parts[1].style.left = at(a);
      span.style.width = at(b - a);
      parts[2].style.left = at(b);
    };
    p.root.querySelector(".bar2")!.prepend(panel);
    draw();
  };
  const set = (first: boolean) => {
    const t = v.currentTime;
    if (first ? t > b - 0.2 : t < a + 0.2) return toast(first ? "The start must be before the end" : "The end must be after the start");
    first ? (a = t) : (b = t);
    draw();
  };
  return {
    toggle: () => (panel ? close() : open()),
    /** Closes the panel. False when it wasn't open. */
    close: () => (panel ? (close(), true) : false),
    key: (e: KeyboardEvent) => {
      const k = e.key.toLowerCase();
      if (e.ctrlKey || e.altKey) return false;
      if (k === "x") panel ? close() : open();
      else if (panel && (k === "i" || k === "o")) set(k === "i");
      else return false;
      return true;
    },
  };
}
