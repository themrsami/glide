/** The menu of Glide's icon beside the clock. */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { $, el, useLook, type Settings } from "./jobs";

const win = getCurrentWindow();
const list = $("list");
for (const [what, label] of [["open", "Open Glide"], ["clips", "Clipboard"], ["copier", "Copier and settings"], ["", ""], ["quit", "Quit"]]) {
  if (!what) {
    list.append(el("hr"));
    continue;
  }
  const b = el("button", "go", label);
  b.setAttribute("role", "menuitem");
  b.onclick = () => invoke("tray_pick", { what });
  b.onpointermove = () => b.focus();
  list.append(b);
}
const all = [...list.querySelectorAll("button")];
addEventListener("keydown", (e) => {
  const i = all.indexOf(document.activeElement as HTMLButtonElement);
  if (e.key === "Escape") win.hide();
  if (e.key === "ArrowDown") all[(i + 1) % all.length].focus();
  if (e.key === "ArrowUp") all[(i - 1 + all.length) % all.length].focus();
});
addEventListener("contextmenu", (e) => e.preventDefault());
list.tabIndex = -1;
listen("tray", () => list.focus());
listen<Settings>("settings", (e) => useLook(e.payload));
invoke<[unknown, Settings]>("load").then(async ([, s]) => {
  useLook(s);
  await win.show();
  await win.setFocus();
  list.focus();
});