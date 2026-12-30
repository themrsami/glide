/** Shared by the copier window and the file manager: formatting, messages and job cards. */
import { invoke } from "@tauri-apps/api/core";
import { Field } from "./field";

export interface Job {
  id: number;
  title: string;
  dest: string;
  op: "copy" | "move" | "delete" | "recycle" | "archive";
  state: "running" | "paused" | "waiting" | "done" | "cancelled";
  scanning: boolean;
  totalFiles: number;
  totalBytes: number;
  doneFiles: number;
  doneBytes: number;
  skipped: number;
  failed: number;
  retryable: boolean;
  conflicts: number;
  conflictNames: string[];
  current: string;
  seconds: number;
  fatal: string | null;
  verify: boolean;
  checkedBytes: number;
  /** What takes it back, or 0. */
  step: number;
}
export interface Update { jobs: Job[]; autoShown: boolean }
export interface Settings { isDefault: boolean; openFolders: boolean; taskbar?: boolean | null; policy: string; verify?: boolean; autoClose: boolean; theme: string; accent: string; viewer: boolean; clipboard?: boolean; winV?: boolean; photoWords?: boolean; history?: boolean; historyIn?: string[] | null; historyRoom?: number; dock?: boolean; space?: boolean }
export { choice, fold } from "./own";
/** Applies theme and accent. Remembered, so the next start has no flash. */
export function useLook(s: Pick<Settings, "theme" | "accent">) {
  const d = document.documentElement;
  d.style.colorScheme = s.theme === "light" || s.theme === "dark" ? s.theme : "light dark";
  d.dataset.accent = s.accent;
  localStorage.setItem("look", JSON.stringify({ theme: s.theme, accent: s.accent }));
  dispatchEvent(new Event("look"));
}
const known = localStorage.getItem("look");
if (known) useLook(JSON.parse(known));
export type Failure = [path: string, message: string, retry: boolean];

export const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
export const num = new Intl.NumberFormat();
export const files = (n: number) => `${num.format(n)} ${n === 1 ? "file" : "files"}`;
export const items = (n: number) => `${num.format(n)} ${n === 1 ? "item" : "items"}`;
export const base = (p: string) => p.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || p;
export const isLive = (j: Job) => j.state !== "done" && j.state !== "cancelled";

const DOING = { copy: "Copying", move: "Moving", delete: "Deleting", recycle: "Deleting", archive: "Working on" };
export const DONE = { copy: "copied", move: "moved", delete: "deleted", recycle: "moved to the Recycle Bin", archive: "finished" };
export const toFolder = (j: Job) => j.op === "copy" || j.op === "move";

export function size(b: number) {
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (b >= 1000 && i < 4) (b /= 1024), i++;
  return `${i && b < 10 ? b.toFixed(1) : Math.round(b)} ${u[i]}`;
}
export function span(s: number) {
  if (s < 10) return `${Math.max(0.1, s).toFixed(1)} s`;
  if (s < 60) return `${Math.round(s)} s`;
  if (s < 3600) return `${Math.floor(s / 60)} min ${Math.round(s % 60)} s`;
  return `${Math.floor(s / 3600)} h ${Math.round((s % 3600) / 60)} min`;
}
export function el(tag: string, cls = "", text = "") {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text) e.textContent = text;
  return e;
}
export function button(text: string, cls: string, f: () => unknown) {
  const b = el("button", cls, text) as HTMLButtonElement;
  b.onclick = () => f();
  return b;
}

let toastTimer = 0;
export function toast(m: string, action?: [string, () => unknown]) {
  const t = $("toast");
  t.replaceChildren(el("span", "", m));
  if (action) t.append(button(action[0], "", () => ((t.hidden = true), action[1]())));
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), action ? 7000 : 5000);
}
export const call = <T,>(cmd: string, args?: Record<string, unknown>) =>
  invoke<T>(cmd, args).catch((e) => {
    toast(String(e));
    throw e;
  });

export function failureList(f: Failure[], total: number) {
  const list = el("div", "fails");
  for (const [p, m] of f) {
    const d = el("div");
    // The mark keeps punctuation in place while the start of the path is cut.
    const path = el("div", "cut", `\u200e${p}`);
    path.title = p;
    d.append(path, el("div", "dim", m));
    list.append(d);
  }
  if (total > f.length) list.append(el("div", "dim", `and ${num.format(total - f.length)} more`));
  return list;
}

/** Files and bytes count equally, so neither many tiny files nor one huge file stalls the bar. */
function share(j: Job) {
  const f = j.totalFiles ? (j.doneFiles + j.skipped) / j.totalFiles : 0;
  // Deleting costs the same per file whatever its size.
  return Math.min(1, j.totalBytes && toFolder(j) ? (f + (j.doneBytes + (j.verify ? j.checkedBytes : 0)) / (j.totalBytes * (j.verify ? 2 : 1))) / 2 : f);
}

export class Card {
  root = el("article", "job");
  private field: Field;
  private at = { t: 0, files: 0, bytes: 0, share: 0 };
  private rate = { files: 0, bytes: 0, share: 0, top: 0 };
  private shown = 0;
  private q = (c: string) => this.root.querySelector<HTMLElement>(c)!;

  constructor(private id: number) {
    this.root.innerHTML = `
      <h2 class="cut title"></h2><div class="dim cut job-to"></div>
      <div class="figures"><div class="pct"><span>0</span><small>%</small></div>
        <div class="rates"><b class="bps"></b><span class="dim fps"></span></div></div>
      <canvas aria-hidden="true"></canvas>
      <div class="meta dim"><span class="cut now"></span><span class="eta"></span></div>
      <div class="ask" hidden><strong></strong><p class="dim cut"></p><div class="grid">
        <button class="btn" data-a="replace">Replace</button><button class="btn" data-a="skip">Skip</button>
        <button class="btn" data-a="both">Keep both</button><button class="btn" data-a="newer">Replace if newer</button>
        <button class="btn each" data-a="each">Compare and choose for each</button></div></div>
      <div class="job-foot"><span class="dim count"></span><div class="row">
        <button class="btn hold" data-a="pause">Pause</button><button class="btn" data-a="cancel">Cancel</button></div></div>`;
    this.field = new Field(this.root.querySelector("canvas")!);
    this.root.addEventListener("click", (e) => {
      const a = (e.target as HTMLElement).dataset.a;
      if (a === "each") return void import("./clash").then((c) => c.chooseEach(this.id));
      if (a) call("act", { id: this.id, action: a });
    });
  }

  render(j: Job) {
    const s = share(j);
    const dt = j.seconds - this.at.t;
    if (dt > 0.05) {
      const k = this.at.t ? 1 - Math.exp(-dt / 0.9) : 1;
      const step = (key: "files" | "bytes" | "share", now: number) => {
        this.rate[key] += (Math.max(0, now - this.at[key]) / dt - this.rate[key]) * k;
        this.at[key] = now;
      };
      step("files", j.doneFiles);
      step("bytes", j.doneBytes);
      step("share", s);
      this.at.t = j.seconds;
      this.rate.top = Math.max(this.rate.top, this.rate.share);
    }
    // Totals still grow while folders are being read; never step backwards.
    this.shown = Math.max(this.shown, j.scanning ? Math.min(s, 0.1) : s);
    this.field.set(this.shown, this.rate.top ? this.rate.share / this.rate.top : 1);

    const paused = j.state === "paused";
    const waiting = j.state === "waiting";
    const perSecond = `${num.format(Math.round(this.rate.files))} files/s`;
    this.root.classList.toggle("waiting", waiting);
    this.q(".title").textContent = `${DOING[j.op]} ${j.title}`;
    this.q(".job-to").textContent = j.op === "recycle" ? "to the Recycle Bin" : j.op === "delete" ? "permanently" : j.op === "archive" ? `in ${j.dest}` : `to ${j.dest}`;
    this.q(".pct span").textContent = String(Math.floor(this.shown * 100));
    this.q(".bps").textContent = paused ? "Paused" : toFolder(j) ? `${size(this.rate.bytes)}/s` : j.op === "delete" ? perSecond : "";
    this.q(".fps").textContent = paused || !toFolder(j) ? "" : perSecond;
    this.q(".now").textContent = j.current;
    const left = (1 - s) / this.rate.share;
    this.q(".eta").textContent = paused ? "" : j.scanning ? "Reading folders" : j.seconds > 1 && isFinite(left) ? `${span(Math.max(1, left))} left` : "";
    const unit = j.op === "recycle" || j.op === "archive" ? items : files;
    // For these only the share done means something.
    this.q(".count").textContent = j.op === "archive" ? "" : `${num.format(j.doneFiles)} of ${unit(j.totalFiles)}${j.totalBytes ? `, ${size(j.totalBytes)}` : ""}`;
    const hold = this.q(".hold");
    hold.hidden = waiting || j.op === "archive";
    hold.dataset.a = paused ? "resume" : "pause";
    hold.textContent = paused ? "Resume" : "Pause";
    const ask = this.q(".ask");
    ask.hidden = !waiting;
    if (waiting) {
      ask.querySelector("strong")!.textContent =
        j.conflicts === 1 ? `1 file already exists in ${base(j.dest)}` : `${files(j.conflicts)} already exist in ${base(j.dest)}`;
      const more = j.conflicts - j.conflictNames.length;
      ask.querySelector("p")!.textContent = j.conflictNames.join(", ") + (more > 0 ? ` and ${num.format(more)} more` : "");
    }
  }
}

/** Copies a crash or restart cut off, each with the choice to go on. */
export async function unfinished(host: HTMLElement) {
  const l = await invoke<{ id: string; title: string; dest: string; moving: boolean; done: number; total: number }[]>("unfinished");
  for (const n of l) {
    if (host.querySelector(`[data-left="${n.id}"]`)) continue;
    const box = el("article", "oops");
    box.dataset.left = n.id;
    const end = (go: boolean) => call("unfinished_end", { id: n.id, go }).then(() => box.remove(), () => {});
    const row = el("div", "row");
    row.append(button("Go on", "btn primary", () => end(true)), button("Leave it", "btn", () => end(false)));
    const p = el("p", "dim", `${num.format(n.done)} of ${files(n.total)} had arrived in ${n.dest}`);
    p.style.overflowWrap = "anywhere";
    box.append(el("strong", "", `${n.moving ? "Moving" : "Copying"} ${n.title} was cut off`), p, row);
    host.append(box);
  }
}

/** Keeps one card per running job inside `host`. Returns the running jobs. */
export function syncCards(cards: Map<number, Card>, host: HTMLElement, jobs: Job[]) {
  const live = jobs.filter(isLive);
  for (const [id, c] of cards) {
    if (!live.some((j) => j.id === id)) {
      c.root.remove();
      cards.delete(id);
    }
  }
  for (const j of live) {
    let c = cards.get(j.id);
    if (!c) {
      c = new Card(j.id);
      cards.set(j.id, c);
      host.append(c.root);
    }
    c.render(j);
  }
  return live;
}
