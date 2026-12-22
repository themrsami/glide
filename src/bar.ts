/** The bar beside the Open and Save windows of other programs: Glide's folders, one click away. */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { $, base, el, useLook, type Settings } from "./jobs";
import { folderIcon } from "./icons";
import "./icons.css";

interface Place { name: string; path: string; icon: string }
const real = (p: string) => /^([a-z]:\\|\\\\)/i.test(p);

async function fill() {
  const prefs = JSON.parse(localStorage.getItem("files") ?? "{}");
  const open: string[] = [...new Set<string>((prefs.tabs ?? []).flat().filter(real))];
  const pins: string[] = (prefs.pins ?? []).filter(real);
  const [places] = await invoke<[Place[], unknown]>("places");
  const add = (name: string, path: string, icon = "") => {
    const b = el("button", "go");
    b.title = path;
    const i = el("span", "ic");
    i.innerHTML = folderIcon(name, icon);
    b.append(i, el("span", "cut", name));
    b.onclick = () => invoke("bar_go", { path }).catch(() => {});
    return b;
  };
  const group = (head: string, items: HTMLElement[]) => (items.length ? [el("div", "label", head), ...items] : []);
  $("list").replaceChildren(
    ...group("Open in Glide", open.map((p) => add(base(p), p))),
    ...group("Pinned", pins.filter((p) => !open.includes(p)).map((p) => add(base(p), p))),
    ...group("Places", places.filter((p) => p.icon !== "home").map((p) => add(p.name, p.path, p.icon))),
  );
}
invoke<[unknown, Settings]>("load").then(([, s]) => useLook(s));
listen<Settings>("settings", (e) => useLook(e.payload));
listen("bar", fill);
addEventListener("storage", fill);
fill();
