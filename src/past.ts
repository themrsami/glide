/** Earlier versions of a file, and files that are gone. */
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { base, button, call, el, size, toast, type Settings } from "./jobs";
import { when } from "./names";
import { opensHere } from "./view";
import { dialog, pane, parent, title, undo, type Item } from "./files";

interface Version { id: string; time: number; size: number; kind: "now" | "kept" | "bin" }
type State = [folders: string[], files: number, bytes: number];

const day = (t: number) => {
  const d = new Date(t);
  const ago = Math.round((new Date().setHours(0, 0, 0, 0) - new Date(t).setHours(0, 0, 0, 0)) / 864e5);
  return ago === 0 ? "Today" : ago === 1 ? "Yesterday" : d.toLocaleDateString([], { weekday: ago < 7 ? "long" : undefined, day: "numeric", month: "long", year: d.getFullYear() === new Date().getFullYear() ? undefined : "numeric" });
};
const clock = (t: number) => new Date(t).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });

async function look(path: string, v: { id: string; time: number; size: number }) {
  const at = await call<string>("version_look", { path, id: v.id });
  const i = { name: base(at), path: at, size: v.size, time: v.time, flags: 0, dir: false } as Item;
  if (!opensHere(i)) return call("open_path", { path: at });
  call("view_open", { show: { list: [i], at: 0, from: getCurrentWindow().label } });
}
async function bring(path: string, v: { id: string; time: number }, beside = false) {
  const d = new Date(v.time);
  const name = await call<string>("version_back", { path, id: v.id, beside: beside ? `${d.toLocaleDateString([], { day: "numeric", month: "short" })} ${clock(v.time).replace(":", ".")}` : null });
  toast(beside ? `${name} made` : `${name} is back`, ["Undo", undo]);
  const p = pane();
  if (p.path === parent(path)) p.go(p.path, "stay", name);
}

/** Adds a folder to those whose files are followed. */
export async function followFolder(folder: string) {
  const [, s] = await invoke<[unknown, Settings]>("load");
  const [now] = await invoke<State>("history_state");
  await call("save_settings", { settings: { ...s, history: true, historyIn: [...now, folder] } });
  toast(`From now on earlier versions are kept in ${title(folder)}`);
}
const covered = (path: string, folders: string[]) => folders.some((f) => `${path.toLowerCase()}\\`.startsWith(`${f.toLowerCase().replace(/\\$/, "")}\\`));
const where = (f: string[]) => (f.length < 2 ? f.map(title).join("") : `${f.slice(0, -1).map(title).join(", ")} and ${title(f[f.length - 1])}`);

export async function versions(i: Item) {
  const [list, [folders]] = await Promise.all([call<Version[]>("versions", { path: i.path }), invoke<State>("history_state")]);
  const older = list.filter((v) => v.kind !== "now");
  const on = covered(i.path, folders);
  return dialog<true>((box, done) => {
    box.classList.add("past");
    const row = el("div", "row");
    const close = button("Close", "btn", () => done(null));
    box.append(el("h2", "cut", i.name));
    if (!older.length)
      box.append(el("p", "", on ? "This file has not changed since Glide started keeping versions." : folders.length ? `Nothing yet. Versions are kept for files in ${where(folders)}.` : "Nothing yet. Keeping earlier versions is switched off."));
    else {
      const rows = el("div", "versions");
      let last = "";
      for (const v of list) {
        if (day(v.time) !== last) rows.append(el("div", "label", (last = day(v.time))));
        const r = el("div", "version");
        const t = el("span", "when", clock(v.time));
        r.append(t, el("span", "dim cut", `${size(v.size)}${v.kind === "now" ? ", now" : v.kind === "bin" ? ", in the Recycle Bin" : ""}`));
        if (v.kind !== "now") {
          const go = (f: () => Promise<unknown>) => () => (done(true), f());
          r.append(button("Look", "btn", () => look(i.path, v)), button("As a copy", "btn", go(() => bring(i.path, v, true))), button("Bring back", "btn", go(() => bring(i.path, v))));
        }
        rows.append(r);
      }
      box.append(rows);
    }
    if (!on) row.append(button(`Keep them in ${title(parent(i.path))}`, "btn", () => (done(true), followFolder(parent(i.path)))));
    row.append(close);
    box.append(row);
    return close;
  });
}

/** Files below a folder that were deleted, by whatever program. */
export async function lost(folder: string) {
  const [list, [folders]] = await Promise.all([call<[string, string, number, number][]>("lost", { scope: folder }), invoke<State>("history_state")]);
  const on = covered(folder, folders) || folders.some((f) => covered(f, [folder]));
  return dialog<true>((box, done) => {
    box.classList.add("past");
    const close = button("Close", "btn", () => done(null));
    const row = el("div", "row");
    box.append(el("h2", "cut", `Files gone from ${title(folder)}`));
    if (!list.length) box.append(el("p", "", on ? "No file that Glide kept is missing here." : "Glide does not keep files of this folder yet."));
    else {
      const rows = el("div", "versions");
      for (const [path, id, time, bytes] of list) {
        const r = el("div", "version");
        const n = el("span", "cut who", base(path));
        n.title = path;
        const v = { id, time, size: bytes };
        const back = button("Bring back", "btn", () => bring(path, v).then(() => r.remove()));
        r.append(n, el("span", "dim cut", when(time)), button("Look", "btn", () => look(path, v)), back);
        rows.append(r);
      }
      box.append(rows);
    }
    if (!on) row.append(button("Keep them from now on", "btn", () => (done(true), followFolder(folder))));
    row.append(close);
    box.append(row);
    return close;
  });
}
