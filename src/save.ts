/** Writing files that were changed in Glide, and the question before changes are lost. */
import { invoke } from "@tauri-apps/api/core";
import { base, button, el } from "./jobs";

/** When the file was last written, to notice changes by other programs. */
export const stamp = (path: string) => invoke<number>("file_time", { path });

/** A small question. The answer is the number of the button, or null. */
export function choose(head: string, body: string, options: [text: string, cls?: string][]) {
  return new Promise<number | null>((ok) => {
    const was = document.activeElement as HTMLElement | null;
    const veil = el("div", "veil");
    const box = el("div", "dialog");
    box.setAttribute("role", "alertdialog");
    box.setAttribute("aria-modal", "true");
    const done = (v: number | null) => (veil.remove(), was?.focus(), ok(v));
    const row = el("div", "row");
    row.append(button("Cancel", "btn", () => done(null)), ...options.map(([t, c], k) => button(t, `btn ${c ?? ""}`, () => done(k))));
    box.append(el("h2", "cut", head), el("p", "", body), row);
    veil.append(box);
    veil.onkeydown = (e) => void (e.stopPropagation(), e.key === "Escape" && done(null));
    document.body.append(veil);
    (row.lastElementChild as HTMLElement).focus();
  });
}

export interface Saved { path: string; name: string; time: number }
/** Null when the user decided against it. `keep` sends the old version to the Recycle Bin. */
export async function saveFile(path: string, data: Uint8Array, o: { time?: number; copy?: boolean; keep?: boolean; ext?: string } = {}): Promise<Saved | null> {
  const send = (time?: number) =>
    invoke<Saved>("save_file", data, {
      headers: { "x-path": encodeURIComponent(path), "x-time": String(time ?? ""), "x-copy": o.copy ? "1" : "", "x-keep": o.keep ? "1" : "", "x-ext": o.ext ?? "" },
    });
  try {
    return await send(o.time);
  } catch (e) {
    if (String(e) !== "CHANGED") throw e;
    const yes = await choose(base(path), "Another program changed this file after you opened it. Saving replaces those changes.", [["Save anyway", "danger"]]);
    return yes === null ? null : send();
  }
}

/** True when it is fine to go on: saved, or the changes may go. */
export async function leave(name: string, x: { dirty?: () => boolean; save?: () => Promise<boolean> }) {
  if (!x.dirty?.()) return true;
  const a = await choose(name, "The changes to this file are not saved yet.", [["Don't save"], ["Save", "primary"]]);
  return a === null ? false : a === 0 || x.save!();
}
