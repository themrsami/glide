/** Workspaces, saved searches, and which folders grew. */
import { invoke } from "@tauri-apps/api/core";
import { base, button, size, toast } from "./jobs";
import { ask, newTab, openTabs, pane, prefs, real, save, setTabs, title, type Entry, type Item, type Pane } from "./files";

/* Workspaces: a set of tabs with their split views */

export interface Space { name: string; tabs: string[][]; at: number; held: number }
const redraw = () => (save(), dispatchEvent(new Event("side")));
const same = (a: string) => (x: { name: string }) => x.name.toLowerCase() === a.toLowerCase();

export async function saveSpace() {
  const now = openTabs();
  const name = await ask("Save these tabs as a workspace", "Name", title(now.tabs[now.at][0]), "Save");
  if (!name) return;
  prefs.spaces = [...prefs.spaces.filter((s: Space) => !same(name)(s)), { name, ...now }];
  redraw();
  toast(`${name} is in the sidebar`);
}
export async function openSpace(s: Space) {
  const was = openTabs();
  await setTabs(s);
  toast(`${s.name} opened`, ["Back to the old tabs", () => setTabs(was)]);
}
export const spaceMenu = (s: Space): Entry[] => [
  ["Open", "", () => openSpace(s)],
  ["Add its tabs to these", "", async () => { for (const t of s.tabs) await newTab(t, false); }],
  null,
  ["Replace with the tabs open now", "", () => (Object.assign(s, openTabs()), redraw(), toast(`${s.name} updated`))],
  ["Rename", "", () => rename(s, prefs.spaces)],
  ["Delete workspace", "", () => drop("spaces", s)],
];

/* Searches that stay in the sidebar */

export interface Search { name: string; query: string; scope: string | null; inside: boolean }
export async function saveSearch(p: Pane) {
  const query = p.query.trim();
  if (!query) return;
  const name = await ask("Save this search", "Name", query, "Save");
  if (!name) return;
  prefs.searches = [...prefs.searches.filter((s: Search) => !same(name)(s)), { name, query, scope: p.everywhere || !real(p.path) ? null : p.path, inside: p.inside }];
  redraw();
  toast(`${name} is in the sidebar`);
}
export async function runSearch(s: Search, p = pane()) {
  if (s.scope && s.scope.toLowerCase() !== p.path.toLowerCase()) await p.go(s.scope);
  if (s.scope && p.error) return;
  p.everywhere = !s.scope;
  p.inside = s.inside;
  p.query = s.query;
  await p.search();
  p.scroll.focus();
}
export const searchMenu = (s: Search): Entry[] => [
  ["Search", "", () => runSearch(s)],
  ["Search in new tab", "", async () => (await newTab(s.scope ?? undefined), runSearch(s))],
  null,
  ["Rename", "", () => rename(s, prefs.searches)],
  ["Delete search", "", () => drop("searches", s)],
];

async function rename(s: { name: string }, all: { name: string }[]) {
  const name = await ask("Rename", "Name", s.name, "Rename");
  if (!name || name === s.name) return;
  if (all.some((x) => x !== s && same(name)(x))) return toast(`There is already one called ${name}`);
  s.name = name;
  redraw();
}
function drop(kind: "spaces" | "searches", s: Space | Search) {
  const was = [...prefs[kind]];
  (prefs[kind] as unknown[]) = was.filter((x) => x !== s);
  redraw();
  toast(`${s.name} deleted`, ["Undo", () => ((prefs[kind] as unknown[]) = was, redraw())]);
}

/* Which folders grew */

export const GREW = "glide:grew|";
interface Growth { days: number; noted: boolean; total: number; rows: [string, number][] }
const known = new Map<string, Growth>();
export async function grew(drive: string): Promise<Item[]> {
  const g = await invoke<Growth>("growth", { drive });
  known.set(drive, g);
  return g.rows.map(([path, n]) => ({ name: /^[a-z]:\\$/i.test(path) ? `Directly in ${path.slice(0, 2)}` : base(path), path, size: n, time: 0, flags: 1, dir: true, plus: true }));
}
export function grewBanner(p: Pane, say: (t: string) => void, row: HTMLElement) {
  const drive = p.path.slice(GREW.length);
  const g = known.get(drive);
  if (!g) return;
  const span = g.days === 1 ? "yesterday" : g.days === 7 ? "last week" : `${g.days} days ago`;
  say(
    g.noted
      ? `${title(drive)} holds ${size(Math.abs(g.total))} ${g.total < 0 ? "less" : "more"} than ${span}. Each amount is counted once, in the folder where it was added`
      : `${size(g.total)} is in files that were added or changed in the last 7 days. From tomorrow on Glide compares with the sizes it noted today`,
  );
  row.append(button("Disk map", "btn", () => newTab(`glide:map|${drive}`)));
}
