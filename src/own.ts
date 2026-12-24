import { invoke } from "@tauri-apps/api/core";
import "./own.css";

/** Glide's own controls, in place of the ones the browser draws. */
function make(cls: string, text = "") {
  const e = document.createElement("div");
  e.className = cls;
  e.textContent = text;
  return e;
}
/** Shows a box below a place, or above it when there is no room. */
function place(box: HTMLElement, x: number, top: number, bottom: number) {
  (document.fullscreenElement ?? document.body).append(box);
  const [w, h] = [box.offsetWidth, box.offsetHeight];
  const y = bottom + 6 + h <= innerHeight - 6 || top < innerHeight - bottom ? bottom + 6 : top - 6 - h;
  box.style.left = `${Math.max(6, Math.min(x, innerWidth - w - 6))}px`;
  box.style.top = `${Math.max(6, Math.min(y, innerHeight - h - 6))}px`;
}

/** A list to choose one thing from. Works like a select: `value` and `onchange`. */
export function choice(label: string, options: [value: string, text: string][], value = options[0][0]) {
  const b = document.createElement("button");
  b.type = "button";
  b.className = "pick";
  b.setAttribute("role", "combobox");
  b.setAttribute("aria-haspopup", "listbox");
  b.setAttribute("aria-expanded", "false");
  let list: HTMLElement | null = null;
  let at = 0;
  let typed = "";
  let timer = 0;
  const show = () => {
    b.textContent = options.find((o) => o[0] === value)?.[1] ?? "";
    b.setAttribute("aria-label", `${label}: ${b.textContent}`);
  };
  Object.defineProperty(b, "value", { get: () => value, set: (v) => ((value = String(v)), show()) });
  const away = (e: Event) => list?.contains(e.target as Node) || b.contains(e.target as Node) || close();
  const close = () => {
    list?.remove();
    list = null;
    b.setAttribute("aria-expanded", "false");
    for (const t of ["pointerdown", "wheel", "resize"]) removeEventListener(t, away, true);
  };
  const mark = (n: number, look = true) => {
    at = Math.max(0, Math.min(options.length - 1, n));
    [...list!.children].forEach((o, k) => o.classList.toggle("at", k === at));
    if (look) list!.children[at].scrollIntoView({ block: "nearest" });
  };
  const take = (n: number) => {
    close();
    if (options[n][0] === value) return;
    value = options[n][0];
    show();
    b.dispatchEvent(new Event("change", { bubbles: true }));
  };
  const open = () => {
    list = make("own-list");
    list.setAttribute("role", "listbox");
    list.append(...options.map(([v, t], k) => {
      const o = make("", t);
      o.setAttribute("role", "option");
      o.setAttribute("aria-selected", String(v === value));
      o.onpointermove = () => at === k || mark(k, false);
      o.onclick = () => take(k);
      return o;
    }));
    // The button keeps the focus, and nothing behind the list hears the click.
    list.onpointerdown = (e) => (e.preventDefault(), e.stopPropagation());
    list.onmousedown = (e) => e.preventDefault();
    list.addEventListener("click", (e) => e.stopPropagation());
    const r = b.getBoundingClientRect();
    list.style.minWidth = `${r.width}px`;
    place(list, r.left, r.top, r.bottom);
    b.setAttribute("aria-expanded", "true");
    mark(Math.max(0, options.findIndex((o) => o[0] === value)));
    for (const t of ["pointerdown", "wheel", "resize"]) addEventListener(t, away, true);
  };
  b.onclick = () => (list ? close() : open());
  b.onblur = close;
  b.onkeydown = (e) => {
    const step = { ArrowDown: at + 1, ArrowUp: at - 1, Home: 0, End: options.length - 1 }[e.key];
    if (e.key === "Tab" || e.ctrlKey || e.altKey || e.metaKey) return close();
    if (e.key === "Escape" && !list) return;
    if (e.key === "Escape") close();
    else if (e.key === "Enter" || e.key === " ") list ? take(at) : open();
    else if (step !== undefined) list ? mark(step) : open();
    else if (e.key.length === 1) {
      clearTimeout(timer);
      timer = setTimeout(() => (typed = ""), 700);
      typed += e.key.toLowerCase();
      const n = options.findIndex((o) => o[1].toLowerCase().startsWith(typed));
      if (n >= 0) list ? mark(n) : take(n);
    } else return;
    e.preventDefault();
    e.stopPropagation();
  };
  show();
  return b;
}

/** A heading that opens and closes what is added after it. */
export function fold(cls: string, head: string | HTMLElement, open = false, changed?: (open: boolean) => void) {
  const box = make(`fold ${cls}`) as HTMLElement as HTMLElement & { open: boolean };
  const h = typeof head === "string" ? make("", head) : head;
  h.classList.add("fold-head");
  h.setAttribute("role", "button");
  h.tabIndex = 0;
  const set = (v: boolean) => (box.classList.toggle("open", (open = v)), h.setAttribute("aria-expanded", String(v)));
  Object.defineProperty(box, "open", { get: () => open, set });
  const flip = () => (set(!open), changed?.(open));
  h.addEventListener("click", (e) => (e.target as HTMLElement).closest("button") || flip());
  h.addEventListener("keydown", (e) => {
    if (e.target !== h || (e.key !== "Enter" && e.key !== " ")) return;
    e.preventDefault();
    e.stopPropagation();
    flip();
  });
  box.append(h);
  set(open);
  return box;
}

/* Right click in a text field, or on text that is selected */

let tools: HTMLElement | null = null;
const shut = (e?: Event) => {
  if (e?.target instanceof Node && tools?.contains(e.target)) return;
  tools?.remove();
  tools = null;
  for (const t of ["pointerdown", "wheel", "resize", "blur", "keydown"]) removeEventListener(t, shut, true);
};
addEventListener("contextmenu", (e) => {
  const t = e.target as HTMLElement;
  const field = t.closest?.<HTMLInputElement>("input:not([type=checkbox], [type=radio], [type=range]), textarea");
  const some = field ? field.selectionStart !== field.selectionEnd : !!getSelection()?.toString();
  shut();
  if ((!field && (!some || e.defaultPrevented)) || document.querySelector(".menu")) return;
  e.preventDefault();
  const box = (tools = make("own-list own-menu"));
  box.setAttribute("role", "menu");
  const add = (label: string, on: boolean, run: () => unknown) => {
    if (!on) return;
    const o = make("", label);
    o.setAttribute("role", "menuitem");
    o.onclick = () => (shut(), run());
    box.append(o);
  };
  const free = !!field && !field.readOnly && !field.disabled;
  add("Cut", free && some, () => document.execCommand("cut"));
  add("Copy", some, () => document.execCommand("copy"));
  add("Paste", free, async () => {
    const text = await invoke<string | null>("clip_plain");
    field!.focus();
    if (text) document.execCommand("insertText", false, text);
  });
  add("Select all", !!field?.value, () => field!.select());
  if (!box.childElementCount) return shut();
  // The field keeps its selection.
  box.onmousedown = (d) => d.preventDefault();
  place(box, e.clientX, e.clientY, e.clientY - 6);
  for (const n of ["pointerdown", "wheel", "resize", "blur", "keydown"]) addEventListener(n, shut, true);
});

/* Tips: what `title` says, in Glide's look */

let over: HTMLElement | null = null;
let text = "";
let tip: HTMLElement | null = null;
let soon = 0;
let lately = 0;
function hide() {
  clearTimeout(soon);
  if (tip) (lately = Date.now()), tip.remove();
  tip = null;
}
function leave() {
  hide();
  if (over && !over.title) over.title = text;
  over = null;
}
addEventListener("pointerover", (e) => {
  const t = e.target instanceof Element ? e.target.closest<HTMLElement>("[title]") : null;
  if (over && over.contains(e.target as Node) && (!t || t === over || !over.contains(t))) return;
  leave();
  if (!t?.title || e.pointerType === "touch") return;
  over = t;
  text = t.title;
  t.removeAttribute("title"); // or the browser shows its own as well; comes back on leaving
  soon = setTimeout(() => {
    if (!over?.isConnected) return leave();
    const r = over.getBoundingClientRect();
    const big = r.height > 60;
    tip = make("own-tip", over.title || text);
    tip.setAttribute("role", "tooltip");
    place(tip, r.width > 160 ? spot[0] : r.left, big ? spot[1] - 12 : r.top, big ? spot[1] + 14 : r.bottom);
  }, Date.now() - lately < 300 ? 60 : 550);
});
let spot = [0, 0];
addEventListener("pointermove", (e) => (spot = [e.clientX, e.clientY]), { passive: true });
for (const t of ["pointerdown", "keydown", "wheel", "blur"]) addEventListener(t, hide, { capture: true, passive: true });
document.documentElement.addEventListener("pointerleave", leave);