/** Phones and cameras on a USB cable, as folders. */
import { invoke } from "@tauri-apps/api/core";
import { pick as choose } from "./picker";
import { call, items as nItems, toast } from "./jobs";
import { confirm, newTab, type Entry, type Item, type Pane } from "./files";

/** `glide:dev|`, then each folder on the way: the name people see, and the address Windows knows. */
export const DEV = "glide:dev|";
const [NEXT, IS] = ["\u0001", "\u0002"];
export const isDev = (p: string) => p.startsWith(DEV);
const steps = (p: string) => p.slice(DEV.length).split(NEXT).map((s) => s.split(IS) as [string, string]);
export const called = (p: string) => steps(p).at(-1)![0];
/** What Windows calls it. */
export const address = (p: string) => steps(p).at(-1)![1];
export const above = (p: string): string | null => (p.includes(NEXT) ? p.slice(0, p.lastIndexOf(NEXT)) : null);

export let devices: { name: string; path: string }[] = [];
/** Looks which are connected now. True when that changed. */
export async function look() {
  const l = await invoke<[string, string][]>("devices").catch(() => []);
  const now = l.map(([name, path]) => ({ name, path: `${DEV}${name}${IS}${path}` }));
  const changed = JSON.stringify(now) !== JSON.stringify(devices);
  devices = now;
  return changed;
}

export async function list(p: string): Promise<Item[]> {
  const l = await invoke<{ names: string[]; paths: string[]; sizes: number[]; times: number[]; flags: number[] }>("device_list", { path: address(p) });
  return l.names.map((name, i) => ({ name, path: `${p}${NEXT}${name}${IS}${l.paths[i]}`, size: l.sizes[i], time: Math.max(0, l.times[i]), flags: l.flags[i], dir: !!(l.flags[i] & 1) }));
}

const paths = (l: Item[]) => l.map((i) => address(i.path));
/** Brings items to a temporary place here and gives their paths. */
export const bring = (l: Item[]) => call<string[]>("device_take", { paths: paths(l) });
export const opened = async (i: Item): Promise<Item> => ({ ...i, path: (await bring([i]))[0] });
export const copyTo = async (l: Item[], dest: string) => {
  await call("device_copy", { paths: paths(l), dest });
  toast(`${l.length === 1 ? l[0].name : nItems(l.length)} copied`);
};
export const send = async (files: string[], p: Pane, dest: string) => {
  await call("device_copy", { paths: files, dest: address(dest) });
  p.refresh();
};
export async function remove(l: Item[], p: Pane) {
  if (!(await confirm(`Delete ${l.length === 1 ? l[0].name : nItems(l.length)} from this device?`, "Phones and cameras have no Recycle Bin, so this can't be undone.", "Delete", true))) return;
  await call("device_delete", { paths: paths(l) }).finally(p.refresh);
}

/** What was copied here, so that pasting it goes straight to the folder. */
let held: Item[] = [];
let heldSeq = 0;
export async function copy(l: Item[]) {
  await navigator.clipboard.writeText(l.map((i) => i.name).join("\r\n"));
  held = [...l];
  heldSeq = await invoke<number>("clip_seq");
  toast(`${l.length === 1 ? l[0].name : nItems(l.length)} copied. Paste into a folder on this PC`);
}
/** True when the paste was for files of a device. */
export async function pasteTo(dest: string, p: Pane): Promise<boolean> {
  if (!held.length) return false;
  if ((await invoke<number>("clip_seq")) !== heldSeq) return (held = []), false;
  if (isDev(dest)) await send(await bring(held), p, dest);
  else await copyTo(held, dest);
  return true;
}

export function menuOf(p: Pane, open: (i: Item) => unknown, look: () => unknown): Entry[] {
  const s = p.selected;
  const one = s.length === 1 ? s[0] : null;
  if (!s.length) return [["Paste", "Ctrl+V", () => dispatchEvent(new Event("paste-here"))], ["Refresh", "F5", p.refresh]];
  return [
    ["Open", "Enter", () => s.forEach(open)],
    ...(one?.dir ? ([["Open in new tab", "Ctrl+Enter", () => newTab(one.path)]] as Entry[]) : []),
    ...(one && !one.dir ? ([["Quick look", "Space", look]] as Entry[]) : []),
    null,
    ["Copy", "Ctrl+C", () => copy(s)],
    ["Copy to", "", async () => {
      const d = await choose({ directory: true });
      if (typeof d === "string") copyTo(s, d);
    }],
    null,
    ["Delete", "Del", () => remove(s, p)],
  ];
}
