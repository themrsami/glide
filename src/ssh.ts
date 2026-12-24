/** Servers over SSH, as folders. */
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { pick as choose } from "./picker";
import { base, button, call, el, items as nItems, size, toast } from "./jobs";
import { confirm, dialog, HOME, newTab, pane, prefs, real, save, type Entry, type Item, type Pane } from "./files";
import { termOn } from "./term";

export const SSH = "glide:ssh|";
export const isSsh = (p: string) => p.startsWith(SSH);
/** The server, and the path on it. Names on a server may hold any sign, | too. */
export function place(p: string): [host: string, path: string] {
  const rest = p.slice(SSH.length);
  const i = rest.indexOf("|");
  return i < 0 ? [rest, ""] : [rest.slice(0, i), rest.slice(i + 1)];
}
const at = (host: string, path: string) => `${SSH}${host}|${path}`;
const last = (p: string) => p.slice(p.lastIndexOf("/") + 1);
const under = (dir: string, name: string) => `${dir.replace(/\/$/, "")}/${name}`;

export function called(p: string) {
  const [host, path] = place(p);
  return last(path) || host;
}
export function above(p: string): string | null {
  const [host, path] = place(p);
  if (!path || path === "/") return null;
  return at(host, path.slice(0, path.lastIndexOf("/")) || "/");
}

interface Listed { path: string; names: string[]; sizes: number[]; times: number[]; flags: number[] }
/** Also gives the address of the home folder once the server has told it. */
export async function list(p: string): Promise<[string, Item[]]> {
  const [host, path] = place(p);
  let l: Listed;
  try {
    l = await invoke<Listed>("ssh_list", { host, path });
  } catch (e) {
    throw e || "Not connected. Press F5 to try again";
  }
  if (!prefs.servers.includes(host)) (prefs.servers = [...prefs.servers, host]), save();
  return [at(host, l.path), l.names.map((name, i) => ({ name, path: at(host, under(l.path, name)), size: l.sizes[i], time: l.times[i], flags: l.flags[i], dir: !!(l.flags[i] & 1) }))];
}

/** "ssh me@host", "sftp://me@host/folder" or "me@host:/folder" typed as an address. */
export function address(v: string): string | null {
  const t = v.trim();
  const url = /^(?:sftp|ssh):\/\/([^/\s]+)(\/.*)?$/i.exec(t);
  if (url) return at(decodeURIComponent(url[1].replace(/^([^@:]+):[^@]*@/, "$1@")), url[2] ?? "");
  const cmd = /^(?:ssh|sftp)\s+(?:-p\s*(\d+)\s+)?([^\s-]\S*)(?:\s+-p\s*(\d+))?$/i.exec(t);
  if (cmd) return at(cmd[2] + (cmd[1] ?? cmd[3] ? `:${cmd[1] ?? cmd[3]}` : ""), "");
  const scp = /^([^\s@\\/:]+@[^\s@\\/:]+):(\/.*)?$/.exec(t);
  if (scp) return at(scp[1], scp[2] ?? "");
  return /^[^\s@\\/:]+@[^\s@\\/]+$/.test(t) ? at(t, "") : null;
}

export function connect() {
  dialog<string>((box, done) => {
    const l = el("label", "", "Address");
    const i = el("input") as HTMLInputElement;
    i.placeholder = "name@example.com";
    i.spellcheck = false;
    l.append(i);
    const ok = button("Connect", "btn primary", () => go());
    const to = () => address(i.value) ?? (/^[\w.-]+(:\d+)?$/.test(i.value.trim()) ? at(i.value.trim(), "") : null);
    const go = () => to() && done(to());
    i.oninput = () => (ok.disabled = !to());
    i.onkeydown = (e) => void (e.key === "Enter" && go());
    ok.disabled = true;
    const row = el("div", "row");
    row.append(button("Cancel", "btn", () => done(null)), ok);
    const known = el("div");
    box.append(el("h2", "", "Connect to a server"), el("p", "", "Its files open like a folder. Keys and names from your SSH settings are used. A port is added as :2222."), l, known, row);
    invoke<string[]>("ssh_hosts").then((h) => {
      const all = [...new Set([...prefs.servers, ...h])].slice(0, 8);
      if (all.length) known.append(el("div", "label", "Known servers"), ...all.map((x) => button(x, "hit", () => done(at(x, "")))));
    });
    return i;
  }).then((p) => void (p && (real(pane().path) || pane().path === HOME ? pane().go(p) : newTab(p))));
}
export const serverMenu = (p: string): Entry[] => [
  null,
  ["Open a terminal there", "", () => termOn(place(p)[0], place(p)[1])],
  ["Remove from the list", "", () => ((prefs.servers = prefs.servers.filter((h: string) => h !== place(p)[0])), save(), dispatchEvent(new Event("servers")))],
];

/* Questions while connecting */

interface Question { id: number; host: string; text: string; kind: "password" | "code" | "trust"; again: boolean }
getCurrentWindow().listen<Question>("ssh-ask", async ({ payload: q }) => {
  const answer = await dialog<string>((box, done) => {
    const row = el("div", "row");
    const no = button("Cancel", "btn", () => done(null));
    if (q.kind === "trust") {
      const print = /\b(?:SHA256|MD5):\S+/.exec(q.text)?.[0].replace(/\.$/, "");
      const yes = button("Connect", "btn primary", () => done("yes"));
      row.append(no, yes);
      box.append(el("h2", "cut", `First time at ${q.host}`), el("p", "", "Compare this fingerprint with the one the owner of the server gives. If they are the same, nobody is in between. Your PC remembers it, and Glide warns you if it ever changes."), el("p", "print", print ?? q.text), row);
      return no;
    }
    const i = el("input") as HTMLInputElement;
    i.type = q.kind === "password" ? "password" : "text";
    i.autocomplete = "off";
    const ok = button("Connect", "btn primary", () => done(i.value));
    i.onkeydown = (e) => void (e.key === "Enter" && done(i.value));
    row.append(no, ok);
    const key = /passphrase for key '?(.+?)'?:/i.exec(q.text)?.[1];
    box.append(el("h2", "cut", key ? `Password of the key ${base(key)}` : q.kind === "password" ? `Password for ${q.host}` : q.host));
    if (q.kind === "code") box.append(el("p", "", q.text));
    if (q.again) box.append(el("p", "bad", "That was not right. Try again"));
    box.append(i, el("p", "", "Kept in memory until you close Glide. It is never saved."), row);
    return i;
  });
  invoke("ssh_answer", { id: q.id, text: answer });
});

/* Actions */

const paths = (l: Item[]) => l.map((i) => place(i.path)[1]);
/** Brings items to a temporary place here and gives their paths. */
export async function bring(l: Item[]): Promise<string[]> {
  try {
    return await invoke<string[]>("ssh_take", { host: place(l[0].path)[0], paths: paths(l) });
  } catch (e) {
    if (e) toast(String(e));
    throw e;
  }
}
export async function opened(i: Item): Promise<Item> {
  if (i.size > 200e6 && !(await confirm(`Open ${i.name}?`, `It is ${size(i.size)} and has to be downloaded first.`, "Download"))) throw "";
  return { ...i, path: (await bring([i]))[0] };
}
/** What was copied here, so that pasting it downloads straight to the folder. */
let held: Item[] = [];
let heldSeq = 0;
export async function copy(l: Item[]) {
  // Takes the place of whatever was copied before.
  await navigator.clipboard.writeText(l.map((i) => `sftp://${place(i.path).join("")}`).join("\r\n"));
  held = [...l];
  heldSeq = await invoke<number>("clip_seq");
  toast(`${l.length === 1 ? l[0].name : nItems(l.length)} copied. Paste into a folder on this PC`);
}
/** True when the paste was for files of a server. */
export async function pasteTo(dest: string): Promise<boolean> {
  if (!held.length) return false;
  // Something else was copied since.
  if ((await invoke<number>("clip_seq")) !== heldSeq) return (held = []), false;
  if (isSsh(dest)) {
    const l = await bring(held);
    await send(l, dest);
  } else await download(held, dest);
  return true;
}
async function download(l: Item[], dest: string) {
  await call("ssh_get", { host: place(l[0].path)[0], paths: paths(l), dest });
}
export async function send(files: string[], dest: string) {
  const [host, dir] = place(dest);
  const clash = await call<string[]>("ssh_clash", { host, dir, names: files.map(base) });
  let replace = true;
  if (clash.length) {
    const r = await dialog<"replace" | "both">((box, done) => {
      const row = el("div", "row");
      const both = button("Keep both", "btn primary", () => done("both"));
      row.append(button("Cancel", "btn", () => done(null)), button("Replace", "btn", () => done("replace")), both);
      box.append(el("h2", "", clash.length === 1 ? `${clash[0]} is already there` : `${clash.length} of these are already there`), el("p", "", "Replacing overwrites the files on the server. That can't be undone. Folders are put together."), row);
      return both;
    });
    if (!r) return;
    replace = r === "replace";
  }
  await call("ssh_put", { host, files, dir, replace });
}
export async function upload(p: Pane, directory = false) {
  const f = await choose({ multiple: true, directory });
  const l = typeof f === "string" ? [f] : f;
  if (l?.length) send(l, p.path);
}
export async function remove(l: Item[]) {
  const what = l.length === 1 ? l[0].name : nItems(l.length);
  if (await confirm(`Delete ${what} from ${place(l[0].path)[0]}?`, "Servers have no Recycle Bin, so this can't be undone.", "Delete", true)) await call("ssh_delete", { host: place(l[0].path)[0], paths: paths(l) });
}
export async function make(p: Pane, folder: boolean) {
  const [host, dir] = place(p.path);
  const name = await call<string>("ssh_make", { host, dir, name: folder ? "New folder" : "New text document.txt", folder });
  await p.go(p.path, "stay", name);
  p.rename();
}
export const rename = (i: Item, name: string) => invoke("ssh_rename", { host: place(i.path)[0], path: place(i.path)[1], name });

export function menuOf(p: Pane, open: (i: Item) => unknown, look: () => unknown): Entry[] {
  const s = p.selected;
  const one = s.length === 1 ? s[0] : null;
  const [host, dir] = place(p.path);
  const link = () => navigator.clipboard.writeText((s.length ? paths(s) : [dir]).join("\n")).then(() => toast("Path copied"));
  if (!s.length)
    return [
      ["Upload files", "", () => upload(p)], ["Upload a folder", "", () => upload(p, true)], ["Paste", "Ctrl+V", () => dispatchEvent(new Event("paste-here"))],
      null,
      ["New folder", "Ctrl+Shift+N", () => make(p, true)], ["New text document", "", () => make(p, false)],
      null,
      ["Refresh", "F5", p.refresh], ["Open in Terminal", "Ctrl+`", () => termOn(host, dir)], ["Copy path", "", link],
    ];
  return [
    ["Open", "Enter", () => s.forEach(open)],
    ...(one?.dir ? ([["Open in new tab", "Ctrl+Enter", () => newTab(one.path)], ["Open in Terminal", "", () => termOn(host, place(one.path)[1])]] as Entry[]) : []),
    ...(one && !one.dir ? ([["Quick look", "Space", look]] as Entry[]) : []),
    null,
    ["Copy", "Ctrl+C", () => copy(s)],
    ["Download to", "", async () => {
      const d = await choose({ directory: true });
      if (typeof d === "string") download(s, d);
    }],
    null,
    ["Rename", "F2", () => p.rename(), !one], ["Delete", "Del", () => remove(s)],
    null,
    ["Copy path", "", link],
  ];
}

/** Files that were opened from a server and changed since. */
let asking = false;
export async function edited() {
  if (asking) return;
  asking = true;
  try {
    for (const [file, host, path] of await invoke<[string, string, string][]>("ssh_edited")) {
      if (!(await confirm(`Save ${last(path)} to ${host}?`, "You changed the copy on this PC. Saving it replaces the file on the server.", "Save"))) continue;
      const e = await invoke("ssh_save", { file }).then(() => null, (x) => x);
      toast(e ? `Not saved: ${e}` : `${last(path)} saved to ${host}`);
    }
  } finally {
    asking = false;
  }
}
