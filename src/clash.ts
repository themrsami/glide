/** Files whose names are taken, side by side, with an answer for each. */
import { invoke } from "@tauri-apps/api/core";
import { base, button, call, el, files, size, toast } from "./jobs";
import { when } from "./names";
import { bucket, ext, IMAGE, thumb, VIDEO } from "./view";
import "./clash.css";

interface Twin { from: string; to: string; fromSize: number; toSize: number; fromTime: number; toTime: number }
type Answer = "replace" | "skip" | "both";
const ANSWERS: [Answer, string][] = [["replace", "Replace"], ["skip", "Skip"], ["both", "Keep both"]];
const PAGE = 100;

const clock = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });
function side(head: string, path: string, bytes: number, time: number, best: string[]) {
  const s = el("div", "twin-side");
  const seen = IMAGE.has(ext(path)) || VIDEO.has(ext(path));
  if (seen) {
    const i = new Image();
    i.src = thumb(path, bucket(96), time);
    i.alt = "";
    i.onerror = () => i.remove();
    s.append(i);
  }
  const t = el("div");
  const facts = el("div");
  facts.append(size(bytes), ...best.map((b) => el("b", "", b)));
  const day = el("div", "dim", time > 0 ? clock.format(time) : "");
  t.append(el("div", "dim", head), facts, day);
  t.title = `${path}\n${when(time)}`;
  s.append(t);
  return s;
}

export async function chooseEach(id: number) {
  const l = await call<Twin[]>("clashes", { id });
  if (!l.length) return toast("Nothing is waiting for an answer any more");
  const job = (await invoke<[{ jobs: { id: number; conflicts: number }[] }, unknown]>("load"))[0].jobs.find((j) => j.id === id);
  const more = Math.max(0, (job?.conflicts ?? 0) - l.length);
  const answer = new Map<string, Answer>();
  const veil = el("div", "clash-veil");
  const box = el("div", "clash");
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-modal", "true");
  box.setAttribute("aria-label", "Files that already exist");
  const before = document.activeElement as HTMLElement | null;
  const close = () => (veil.remove(), before?.focus());
  veil.onkeydown = (e) => {
    e.stopPropagation();
    if (e.key === "Escape") close();
  };
  // Those that are the same need no thought: skipping them changes nothing.
  const equal = (t: Twin) => t.fromSize === t.toSize && Math.abs(t.fromTime - t.toTime) < 2000;
  const go = button("Go on", "btn primary", () => {
    close();
    call("act_each", { id, each: [...answer], rest: more ? "both" : "skip" });
  }) as HTMLButtonElement;
  const count = el("span", "dim");
  const rows = el("div", "twins");
  const drawn: (() => void)[] = [];
  const tell = () => {
    drawn.forEach((f) => f());
    go.disabled = answer.size < l.length;
    count.textContent = answer.size < l.length ? `${files(l.length - answer.size)} still to decide` : more ? `${files(more)} more are not listed. Of those both are kept` : "";
  };
  const all = (f: (t: Twin) => Answer | null) => (l.forEach((t) => { const a = f(t); if (a) answer.set(t.from, a); }), tell());
  let shown = 0;
  const page = () => {
    for (const t of l.slice(shown, (shown += PAGE))) {
      const r = el("div", "twin");
      const name = el("div", "twin-name");
      name.append(el("strong", "cut", base(t.from)), el("span", "dim cut", t.to.slice(0, -base(t.to).length - 1)));
      const [newer, older] = [t.fromTime - t.toTime > 2000, t.toTime - t.fromTime > 2000];
      const [bigger, smaller] = [t.fromSize > t.toSize, t.fromSize < t.toSize];
      const seg = el("div", "seg");
      seg.setAttribute("role", "radiogroup");
      seg.setAttribute("aria-label", `What to do with ${base(t.from)}`);
      const buttons = ANSWERS.map(([a, text]) => {
        const b = button(text, "", () => (answer.set(t.from, a), tell()));
        b.setAttribute("role", "radio");
        seg.append(b);
        return () => b.setAttribute("aria-checked", String(answer.get(t.from) === a));
      });
      drawn.push(...buttons);
      const both = el("div", "twin-both");
      both.append(side("New", t.from, t.fromSize, t.fromTime, [...(newer ? ["Newer"] : []), ...(bigger ? ["Larger"] : []), ...(equal(t) ? ["The same"] : [])]), side("Already there", t.to, t.toSize, t.toTime, [...(older ? ["Newer"] : []), ...(smaller ? ["Larger"] : [])]));
      r.append(name, both, seg);
      rows.append(r);
    }
    tell();
  };
  rows.onscroll = () => shown < l.length && rows.scrollTop + rows.clientHeight > rows.scrollHeight - 600 && page();
  const top = el("div", "row");
  top.append(
    el("span", "dim", "For all:"),
    ...ANSWERS.map(([a, t]) => button(t, "btn", () => all(() => a))),
    button("Newer wins", "btn", () => all((t) => (t.fromTime - t.toTime > 2000 ? "replace" : "skip"))),
    ...(l.some(equal) ? [button("Skip those that are the same", "btn", () => all((t) => (equal(t) ? "skip" : null)))] : []),
  );
  const foot = el("div", "row foot");
  foot.append(count, el("span", "grow"), button("Back", "btn", close), go);
  box.append(el("h2", "", l.length + more === 1 ? "1 file already exists" : `${files(l.length + more)} already exist`), top, rows, foot);
  veil.append(box);
  document.body.append(veil);
  page();
  top.querySelector("button")?.focus();
}
