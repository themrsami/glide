/** Git in the file list: marks on changed files, the branch, and what changed. */
import { invoke } from "@tauri-apps/api/core";
import { $, base, button, call, el, num, size } from "./jobs";
import { dialog, newTab, pane, parent, title, confirm, type Entry, type Item, type Pane } from "./files";

export const GIT = "glide:git|";
export const MADE = "glide:made|";
interface State { root: string; branch: string; ahead: number; behind: number; files: [path: string, mark: string][]; note: string }
interface Repo extends State { marks: Map<string, string>; fresh: string[]; said: string }

const NAMES: Record<string, string> = { M: "Changed", N: "New", D: "Deleted", R: "Renamed", "!": "Conflict", "•": "Changes inside" };
const repos = new Map<string, Repo>();
const places = new WeakMap<Pane, Repo | null>();

function learn(s: State): Repo {
  const key = s.root.toLowerCase();
  const said = JSON.stringify(s);
  const had = repos.get(key);
  if (had?.said === said) return had;
  const marks = new Map<string, string>();
  const fresh: string[] = [];
  for (const [p, m] of s.files) {
    const low = p.toLowerCase();
    if (low.endsWith("\\")) fresh.push(low);
    marks.set(low.replace(/\\$/, ""), m);
    // Folders above it show that something inside has changed.
    for (let up = low.replace(/\\$/, ""); (up = up.slice(0, up.lastIndexOf("\\"))).length > key.length; ) {
      if (marks.has(up)) break;
      marks.set(up, "•");
    }
  }
  const r = { ...s, marks, fresh, said };
  repos.set(key, r);
  return r;
}

const asking = new WeakMap<Pane, string>();
/** Asks Git about the folder a pane shows, and draws the marks when they differ. */
export async function ask(p: Pane) {
  const at = p.path;
  if (!/^[a-z]:\\/i.test(at)) return void (places.set(p, null), bar());
  const was = places.get(p);
  if (was && !`${at}\\`.toLowerCase().startsWith(`${was.root}\\`.toLowerCase())) places.set(p, null);
  if (asking.get(p) === at) return;
  asking.set(p, at);
  await new Promise((ok) => setTimeout(ok, 120));
  const s = await invoke<State | null>("git_state", { path: at }).catch(() => null);
  asking.delete(p);
  if (p.path !== at) return;
  const r = s && learn(s);
  if (r === (places.get(p) ?? null) && r === was) return;
  places.set(p, r);
  bar();
  p.draw(true);
}

/** The mark of one item in a pane, or nothing. */
export function markOf(p: Pane, i: Item): HTMLElement | null {
  const r = places.get(p);
  let m = i.mark;
  if (!m && r) {
    const low = i.path.toLowerCase();
    m = r.marks.get(low) ?? (r.fresh.some((f) => low.startsWith(f)) ? "N" : undefined);
  }
  if (!m) return null;
  const b = el("i", `git git-${{ "!": "C", "•": "in" }[m] ?? m}`, m === "•" ? "" : m);
  b.title = NAMES[m];
  return b;
}

/** The branch, in the bar at the bottom. */
export function bar() {
  const p = pane();
  const r = places.get(p);
  const b = $<HTMLButtonElement>("branch");
  b.hidden = !r;
  if (!r) return;
  const n = r.files.length;
  b.innerHTML = '<svg viewBox="0 0 16 16"><circle cx="5" cy="4" r="1.600"/><circle cx="5" cy="12" r="1.600"/><circle cx="11" cy="5.500" r="1.600"/><path d="M5 5.600v4.800M11 7.100c0 2.400-4 1.400-5.600 3.600"/></svg>';
  b.append(el("span", "cut", r.branch || "No commits"), ...(n ? [el("span", "dim", `${num.format(n)} changed`)] : []), ...(r.ahead ? [el("span", "dim", `${r.ahead} to push`)] : []), ...(r.behind ? [el("span", "dim", `${r.behind} to pull`)] : []));
  b.title = r.note || (n ? "Show the changes" : "Nothing has changed since the last commit");
  b.disabled = !n;
  b.onclick = () => newTab(GIT + r.root);
}

/** Every changed file of a repository, for the page behind the branch name. */
export async function changes(root: string): Promise<Item[]> {
  const s = await invoke<State | null>("git_state", { path: root });
  if (!s) return [];
  if (s.note) throw s.note;
  const stats = await invoke<[number, number][]>("stat", { paths: s.files.map((f) => f[0]) }).catch(() => [] as [number, number][]);
  return s.files.map(([p, mark], k) => {
    const dir = p.endsWith("\\");
    const path = dir ? p.slice(0, -1) : p;
    return { name: base(path), path, size: stats[k]?.[0] ?? 0, time: stats[k]?.[1] ?? 0, flags: dir ? 1 : 0, dir, mark };
  });
}

/** Whether "Show changes" has something to show. */
export const changed = (p: Pane, i: Item) => !i.dir && !!markOf(p, i);

function lines(text: string) {
  const t = el("div", "diff");
  let [a, b, n] = [0, 0, 0];
  let body = false;
  for (const l of text.split("\n")) {
    const h = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@(.*)/.exec(l);
    if (h) {
      [a, b] = [+h[1], +h[2]];
      if (body) t.append(el("div", "gap", h[3].trim() || "…"));
      body = true;
      continue;
    }
    if (!body || l.startsWith("\\") || l === "") continue;
    if (++n > 6000) {
      t.append(el("div", "gap", "The rest is left out, because it is very long"));
      break;
    }
    const kind = l[0] === "+" ? "add" : l[0] === "-" ? "sub" : "";
    const r = el("div", kind);
    r.append(el("i", "", l[0] === "+" ? "" : String(a)), el("i", "", l[0] === "-" ? "" : String(b)), el("span", "", l.slice(1).replace(/\r$/, "") || " "));
    if (l[0] !== "+") a++;
    if (l[0] !== "-") b++;
    t.append(r);
  }
  return n ? t : null;
}

/** What changed in a file. The arrows go to the next one in the list. */
export function diff(p: Pane, i: Item) {
  const all = p.view.filter((x) => changed(p, x));
  let at = Math.max(0, all.findIndex((x) => x.path === i.path));
  return dialog<true>((box, done) => {
    box.classList.add("diffs");
    const head = el("div", "row");
    const body = el("div", "diff-body");
    let seq = 0;
    const show = async (step = 0) => {
      at = (at + step + all.length) % all.length;
      const f = all[at] ?? i;
      const me = ++seq;
      const m = markOf(p, f);
      const name = el("h2", "cut", f.name);
      name.title = f.path;
      const prev = button("Previous", "btn", () => show(-1));
      const next = button("Next", "btn", () => show(1));
      prev.disabled = next.disabled = all.length < 2;
      head.replaceChildren(name, ...(m ? [m] : []), el("span", "dim grow", all.length > 1 ? `${at + 1} of ${all.length}` : ""), prev, next, close);
      const text = await call<string>("git_diff", { path: f.path }).catch(() => null);
      if (me !== seq) return;
      const t = text && lines(text);
      body.replaceChildren(t || el("p", "dim", text === null ? "The changes can't be read." : /^Binary files/m.test(text) ? "This isn't a text file, so its changes can't be shown line by line." : "The text is the same. Only its name or its settings changed."));
      body.scrollTop = 0;
    };
    const close = button("Close", "btn", () => done(null));
    box.addEventListener("keydown", (e) => {
      if (e.key === "ArrowRight" || e.key === "ArrowLeft") show(e.key === "ArrowRight" ? 1 : -1);
      if (e.key === "ArrowDown" || e.key === "ArrowUp") body.scrollBy({ top: e.key === "ArrowDown" ? 60 : -60 });
      if (e.key === "PageDown" || e.key === "PageUp") body.scrollBy({ top: body.clientHeight * (e.key === "PageDown" ? 0.9 : -0.9) });
    });
    box.append(head, body);
    show();
    return close;
  });
}
export const gitEntries = (p: Pane, i: Item | null): Entry[] => (i && changed(p, i) ? [["Show changes", "", () => diff(p, i)]] : []);

/* Folders that projects can make again */

const MONTH = 30 * 864e5;
export function madeBanner(p: Pane, say: (t: string) => void, row: HTMLElement) {
  const old = p.all.filter((i) => Date.now() - i.time > MONTH);
  say(`${size(p.all.reduce((n, i) => n + i.size, 0))} that a build or an install makes again. The date is when the project was last worked on`);
  const pick = button("Select unused for a month", "btn", () => p.choose(old.map((i) => i.path)));
  pick.disabled = !old.length;
  const wipe = button("Delete selected for good", "btn", async () => {
    const s = p.selected;
    if (!s.length) return;
    const total = size(s.reduce((n, i) => n + i.size, 0));
    if (await confirm(`Delete ${s.length === 1 ? `${s[0].name} of ${title(parent(s[0].path))}` : `${s.length} folders`} for good?`, `This frees ${total}. Each project needs to install or build again before it runs.`, "Delete", true)) call("delete", { paths: s.map((i) => i.path), permanent: true });
  });
  row.append(pick, wipe);
}
