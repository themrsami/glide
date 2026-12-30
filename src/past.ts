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
  toast(beside ? `${name} made` : `${name} is back`, ["Undo", () => undo()]);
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

/** Deleting for good takes a second press. */
function sure(b: HTMLButtonElement, ask: string, run: () => unknown) {
  b.onclick = () => {
    if (b.dataset.sure) return run();
    b.dataset.sure = "1";
    b.classList.add("sure");
    b.textContent = ask;
  };
  return b;
}
const CLOSED = /\.(docx?|xls[xm]?|pptx?|pdf|od[tsp]|epub|db|sqlite|psd|ai|ttf|otf)$/i;

export async function versions(i: Item) {
  const get = () => call<Version[]>("versions", { path: i.path });
  let [list, [folders]] = await Promise.all([get(), invoke<State>("history_state")]);
  const on = covered(i.path, folders);
  return dialog<true>((box, done) => {
    box.classList.add("past");
    const about = el("p");
    const rows = el("div", "versions");
    const row = el("div", "row");
    const close = button("Close", "btn", () => done(null));
    const drop = async (ids: string[] | null) => {
      await call("version_drop", { path: i.path, ids });
      list = await get();
      draw();
    };
    /** What is different in the file now, under the row. */
    const compare = async (v: Version, r: HTMLElement) => {
      const open = r.nextElementSibling;
      if (open?.classList.contains("version-diff")) return open.remove();
      const [was, is] = await Promise.all([v.id, ""].map((id) => call<string | null>("version_text", { path: i.path, id })));
      if (was === null || is === null) return toast("Only text can be compared. Click the version to open it");
      const { diff } = await import("./ai");
      const [lines] = diff(was, is);
      const d = el("div", "version-diff ask-diff");
      d.append(...(was === is ? [el("div", "dim", "The same as now")] : lines));
      r.after(d);
    };
    const draw = () => {
      const older = list.filter((v) => v.kind !== "now");
      about.textContent = older.length
        ? "Glide set a copy aside each time this file changed. Click one to open it. The file itself stays as it is until you bring one back."
        : on ? "This file has not changed since Glide started keeping versions." : folders.length ? `Nothing yet. Versions are kept for files in ${where(folders)}.` : "Nothing yet. Keeping earlier versions is switched off.";
      rows.replaceChildren();
      rows.hidden = !older.length;
      let last = "";
      if (older.length) for (const v of list) {
        if (day(v.time) !== last) rows.append(el("div", "label", (last = day(v.time))));
        const r = el("div", v.kind === "now" ? "version is-now" : "version");
        const b = button("", "version-open", () => look(i.path, v));
        b.disabled = v.kind === "now";
        b.append(el("span", "when", clock(v.time)), el("span", "dim cut", `${size(v.size)}${v.kind === "now" ? ", as it is now" : v.kind === "bin" ? ", in the Recycle Bin" : ""}`));
        r.append(b);
        if (v.kind !== "now") {
          const go = (f: () => Promise<unknown>) => () => (done(true), f());
          if (!CLOSED.test(i.name)) r.append(button("What changed", "btn", () => compare(v, r)));
          r.append(button("Save a copy", "btn", go(() => bring(i.path, v, true))), button("Bring back", "btn", go(() => bring(i.path, v))));
          const x = button("×", "icon", () => {});
          x.title = "Delete this version";
          x.setAttribute("aria-label", x.title);
          if (v.kind === "kept") sure(x, "Delete?", () => drop([v.id]));
          else x.style.visibility = "hidden";
          r.append(x);
        }
        rows.append(r);
      }
      row.replaceChildren();
      if (older.some((v) => v.kind === "kept")) row.append(sure(button("Delete all of these", "btn", () => {}), "Delete them for good?", () => drop(null)), el("span", "push"));
      if (!on) row.append(button(`Keep them in ${title(parent(i.path))}`, "btn", () => (done(true), followFolder(parent(i.path)))));
      row.append(close);
    };
    draw();
    box.append(el("h2", "cut", `Earlier versions of ${i.name}`), about, rows, row);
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
