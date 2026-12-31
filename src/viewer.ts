/** The viewer window. The file manager hands it a list and a position. */
import { invoke } from "@tauri-apps/api/core";
import { emitTo } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { leave } from "./save";
import { $, button, call, el, num, toast, useLook, type Settings } from "./jobs";
import { about } from "./names";
import { finder } from "./find";
import { bucket, isMedia, release, render, thumb, tool, type Extra, type Seen } from "./view";

interface Show { list: Seen[]; at: number; from: string; hold?: boolean; gone?: boolean }

const win = getCurrentWindow();
const root = $("viewer");
const stage = $("stage");
let list: Seen[] = [];
let at = 0;
let from = "files";
let media = false;
let extra: Extra = {};
let slides = 0;
let whole = false;
/** Opened with Space, and whether Space was let go again after being held. */
let quick = false;
let letGo = false;
/** Goes up with every file shown, so late answers are dropped. */
let turn = 0;

const full = (on: boolean) => {
  if (on === whole) return;
  whole = on;
  root.classList.toggle("whole", on);
  win.setFullscreen(on);
};
/** What scrolls in the document shown. */
const paged = () => [...stage.querySelectorAll<HTMLElement>(".table, .deck, pre.code, .paper, .docx-host, .names, .specimen, .pdf-scroll")].find((e) => e.clientHeight) ?? stage.querySelector<HTMLElement>(".cm-scroller");
const find = finder(() => stage.querySelector<HTMLElement>(".paper, .docx-host, pre.code"), () => root.focus());
const tell = (done: boolean) => emitTo(from, "viewed", { path: list[at]?.path ?? "", done });

/** Goes to another file, unless changes would be lost. */
async function to(k: number) {
  if (asking || !(await ready())) return;
  at = k;
  draw();
}
async function close() {
  if (asking || !(await ready())) return;
  win.close();
}
/** Windows may close the window too, so Glide itself has to know about changes. */
let held = false;
const hold = (on: boolean) => {
  if (on === held) return;
  held = on;
  return invoke("hold", { on });
};
stage.addEventListener("dirty", (e) => hold((e as CustomEvent<boolean>).detail));
win.listen("leave", close);
let asking = false;
async function ready() {
  asking = true;
  const ok = await leave(list[at]?.name ?? "", extra);
  asking = false;
  if (ok) (extra = {}), await hold(false);
  return ok;
}

async function draw() {
  const i = list[at];
  if (!i) return win.close();
  const my = ++turn;
  find.shut();
  media = isMedia(i);
  extra = {};
  root.classList.remove("playing");
  $("name").textContent = i.name;
  win.setTitle(i.name);
  const meta = $("meta");
  meta.textContent = about(i);
  const count = el("span", "dim", list.length > 1 ? `${num.format(at + 1)} of ${num.format(list.length)}` : "");
  $("tools").replaceChildren(count);
  strip();
  tell(false);
  const x = await render(stage, i, true);
  if (my !== turn) return;
  extra = x;
  if (x.meta) meta.textContent += `, ${x.meta}`;
  $("tools").replaceChildren(count, ...(x.tools ?? []));
  // Space may still be held down, and must not be typed into the file.
  if (quick && stage.querySelector(".cm-editor")?.contains(document.activeElement)) root.focus();
  // With Space held down there is no hand free to press play.
  if (quick) stage.querySelector<HTMLMediaElement>("video, audio")?.play().catch(() => {});
}
stage.addEventListener("meta", (e) => ($("meta").textContent += `, ${(e as CustomEvent<string>).detail}`));
stage.addEventListener("again", draw);
stage.addEventListener("expand", () => full(!whole));

function strip() {
  const s = $("strip");
  s.hidden = !media || list.length < 2;
  document.querySelectorAll<HTMLElement>(".turn").forEach((b) => (b.hidden = list.length < 2));
  if (s.hidden) return;
  const first = Math.max(0, Math.min(at - 12, list.length - 25));
  s.replaceChildren(
    ...list.slice(first, first + 25).map((x, k) => {
      const b = button("", first + k === at ? "here" : "", () => to(first + k));
      const img = new Image();
      img.src = thumb(x.path, bucket(54 * devicePixelRatio), x.time);
      img.draggable = false;
      b.append(img);
      b.title = x.name;
      b.tabIndex = -1;
      return b;
    }),
  );
  s.querySelector(".here")?.scrollIntoView({ inline: "center", block: "nearest" });
  // The neighbours are fetched early, so turning is instant.
  for (const d of [1, -1]) {
    const n = list[(at + d + list.length) % list.length];
    new Image().src = thumb(n.path, 512, n.time);
  }
}
function step(d: number) {
  if (list.length < 2) return;
  to((at + d + list.length) % list.length);
}
function slideshow() {
  clearInterval(slides);
  // A video that is playing is left to finish.
  slides = slides ? 0 : setInterval(() => extra.playing?.() || step(1), 3500);
  toast(slides ? "Slideshow on. Press S to stop" : "Slideshow off");
}
async function remove() {
  const i = list[at];
  if (!i) return;
  extra = {};
  release(stage); // an open file can't be deleted
  await call("delete", { paths: [i.path], permanent: false });
  toast(`${i.name} moved to the Recycle Bin`);
  list.splice(at, 1);
  if (at >= list.length) at = 0;
  draw();
}

$("fixed").append(
  tool("Slideshow (S)", '<rect x="2.500" y="3.500" width="11" height="9" rx="1.500"/><path d="M6.800 6v4l3-2z"/>', slideshow),
  tool("Delete (Del)", '<path d="M3 4.500h10M6.500 4.500v-2h3v2M4.500 4.500l.6 9h5.800l.6-9"/>', remove),
  tool("Full screen (F)", '<path d="M3 6V3h3M10 3h3v3M13 10v3h-3M6 13H3v-3"/>', () => full(!whole)),
  button("Open with its program", "btn flat", () => {
    stage.querySelectorAll("video").forEach((v) => v.pause());
    call("open_path", { path: list[at].path });
  }),
);
for (const [cls, label, d, way] of [["prev", "Previous", "M10 3 5 8l5 5", -1], ["next", "Next", "m6 3 5 5-5 5", 1]] as const) {
  const b = tool(label, `<path d="${d}"/>`, () => step(way));
  b.classList.add("turn", cls);
  b.tabIndex = -1;
  $("mid").append(b);
}
$("min").onclick = () => win.minimize();
$("max").onclick = () => win.toggleMaximize();
$("close").onclick = () => close();

const ARROWS: Record<string, number> = { arrowleft: -1, arrowup: -1, arrowright: 1, arrowdown: 1 };
document.addEventListener("keydown", (e) => {
  const on = e.target as HTMLElement;
  if (document.querySelector(".veil") || on.closest("[contenteditable=true], .cm-editor")) return;
  if (on.closest("input:not([type=range]), textarea, select")) return void (e.key === "Escape" && root.focus());
  const k = e.key.toLowerCase();
  if (e.altKey) return; // Alt+F4 and Alt+Space belong to Windows
  if (k === " " && e.repeat) return e.preventDefault(); // still held from opening
  const stop = () => e.preventDefault();
  if (k === "escape") return whole ? full(false) : find.shut() || extra.back?.() || close();
  // In an editor the keys of a button or slider stay its own.
  if (extra.own && (k === "tab" || (on.closest("button, input") && /^(arrow|enter$|home$|end$| $)/.test(k)))) return;
  if (extra.own && extra.key?.(e)) return stop();
  if ((k === "f" && !e.ctrlKey) || k === "f11") return stop(), full(!whole);
  if (k === "pagedown" && media) return stop(), step(1);
  if (k === "pageup" && media) return stop(), step(-1);
  if (k in ARROWS) {
    stop();
    // Only a playing video takes the arrows. Otherwise they change the file.
    if (!e.ctrlKey && extra.playing?.() && extra.key?.(e)) return;
    const page = paged();
    if (page && k === "arrowdown") return page.scrollBy(0, 70);
    if (page && k === "arrowup") return page.scrollBy(0, -70);
    // Someone reading would lose the place. In a quick look they leaf through the files.
    if (page && !quick && !e.ctrlKey && !page.matches(".names, .specimen")) return page.scrollBy(70 * ARROWS[k], 0);
    return step(ARROWS[k]);
  }
  const page = paged();
  if (page && (k === "pagedown" || k === "pageup")) return stop(), page.scrollBy(0, (k === "pagedown" ? 0.9 : -0.9) * page.clientHeight);
  if (extra.key?.(e)) return stop();
  if (page && (k === "home" || k === "end")) return stop(), page.scrollTo({ top: k === "home" ? 0 : page.scrollHeight });
  // Space closes what it opened. In a document opened to be read it goes on by a page.
  if (k === " " && page && !quick) return stop(), page.scrollBy(0, (e.shiftKey ? -0.9 : 0.9) * page.clientHeight);
  if (k === " ") return stop(), close();
  if (e.ctrlKey && k === "f") return stop(), $("tools").querySelector<HTMLElement>(".filter")?.focus() ?? find.open();
  if (k === "delete") return remove();
  if (k === "s" && !e.ctrlKey && media) return slideshow();
  if (e.ctrlKey && k === "c" && !getSelection()?.toString()) return call("clip_write", { files: [list[at].path], cut: false }).then(() => toast(`${list[at].name} copied`));
  if (e.ctrlKey && k === "w") return stop(), close();
  // Reload, print and find belong to a browser.
  if ((e.ctrlKey && /^[rpfgjuos]$/.test(k)) || /^f\d+$/.test(k)) stop();
});
document.addEventListener("contextmenu", (e) => getSelection()?.toString() || e.preventDefault());

async function take() {
  letGo = false;
  const s = await invoke<Show | null>("view_take");
  if (!s || s.gone || letGo) return;
  if (extra.dirty?.()) {
    await win.setFocus();
    if (asking || !(await ready())) return;
  }
  if (letGo) return;
  ({ list, at, from } = s);
  quick = !!s.hold;
  clearInterval(slides);
  slides = 0;
  draw();
  await win.show();
  if (letGo) return;
  await win.setFocus();
  root.focus();
}
win.listen("view", take);
win.listen("let-go", () => {
  letGo = true;
  if (quick) close();
});
// Sent after the window was hidden, however it was closed.
win.listen("closed", () => {
  turn++;
  clearInterval(slides);
  slides = 0;
  full(false);
  quick = false;
  release(stage);
  stage.replaceChildren();
  tell(true);
});
win.listen<Settings>("settings", (e) => useLook(e.payload));
take();
