/** Terminals at the bottom of the window. */
import { Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { Terminal } from "@xterm/xterm";
import type { FitAddon } from "@xterm/addon-fit";
import { $, button, call, el, toast } from "./jobs";
import { isSsh, place as sshPlace, SSH } from "./ssh";
import { menu, pane, prefs, real, save, title } from "./files";

interface Shell { id: number; name: string; kind: string; at: string; host: string | null; term: Terminal; fit: FitAddon; box: HTMLElement; over: boolean }
let list: Shell[] = [];
let now: Shell | null = null;
let kinds: [string, string][] = [];
const root = () => $("term");

/** Quiet colours that fit the rest, for light and for dark. */
function colours() {
  // xterm wants plain colours, so the browser works them out.
  const probe = document.body.appendChild(el("i"));
  const plain = (name: string) => {
    probe.style.color = `var(${name})`;
    return `#${getComputedStyle(probe).color.match(/[\d.]+/g)!.slice(0, 3).map((n) => Math.round(+n).toString(16).padStart(2, "0")).join("")}`;
  };
  const [ink, back, accent, dim] = ["--ink", "--card", "--accent", "--dim"].map(plain);
  probe.remove();
  const light = parseInt(back.slice(1, 3), 16) > 128;
  const set = light
    ? ["#3a4446", "#a8473a", "#3f7a4d", "#8a6a1f", "#33658f", "#7d4f86", "#2b7676", "#6d7779"]
    : ["#5d696b", "#dd8d80", "#93c79d", "#d9bd7c", "#8fb7dc", "#c9a0d0", "#86c5c3", "#c5cfcd"];
  const names = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
  const theme: Record<string, string> = { brightBlack: dim, background: back, foreground: ink, cursor: accent, cursorAccent: back, selectionBackground: `${accent}44` };
  names.forEach((n, k) => {
    theme[n] = set[k];
    theme[`bright${n[0].toUpperCase()}${n.slice(1)}`] ??= n === "white" ? ink : set[k];
  });
  return theme;
}

function place() {
  if (!now || root().hidden) return;
  now.fit.fit();
}

const quote: Record<string, (p: string) => string | null> = {
  // PowerShell also ends a text at the curly kinds of quote.
  ps: (p) => `Set-Location -LiteralPath '${p.replace(/['\u2018\u2019\u201a\u201b]/g, "$&$&")}'`,
  // Command Prompt fills in %names% even between quotes.
  cmd: (p) => (p.includes("%") ? null : `cd /d "${p}"`),
  sh: (p) => `cd '${p.replace(/'/g, "'\\''")}'`,
};
/** Whether the folder shown is one this shell can go to. */
const fits = (s: Shell) => (s.host ? isSsh(pane().path) && sshPlace(pane().path)[0] === s.host : real(pane().path));
function come() {
  const to = pane().path;
  if (!now || !fits(now)) return;
  const line = now.host ? quote.sh(sshPlace(to)[1]) : quote[now.kind]?.(to);
  if (!line) return void open(to);
  invoke("term_write", { id: now.id, text: `${line}\r` });
  now.at = to;
  now.term.focus();
  head();
}

function head() {
  const tabs = list.map((s) => {
    const t = el("div", `term-tab${s === now ? " on" : ""}`);
    const x = button("", "icon", () => end(s));
    x.innerHTML = '<svg viewBox="0 0 16 16"><path d="m4.500 4.500 7 7M11.500 4.500l-7 7"/></svg>';
    x.setAttribute("aria-label", `Close ${s.name}`);
    const b = button("", "cut", () => show(s));
    b.append(title(s.at));
    b.title = `${s.name}, opened in ${s.at}`;
    t.append(b, x);
    return t;
  });
  const add = button("", "icon", () => {
    const r = add.getBoundingClientRect();
    if (kinds.length < 2) return void open();
    menu(r.left, r.top - 8 - kinds.length * 34, kinds.map(([n], k) => [n, "", () => open(undefined, k)]));
  });
  add.innerHTML = '<svg viewBox="0 0 16 16"><path d="M8 3.500v9M3.500 8h9"/></svg>';
  add.title = "New terminal";
  add.setAttribute("aria-label", "New terminal");
  const here = pane().path;
  const go = button(`Go to ${title(here)}`, "btn flat", come);
  go.hidden = !now || now.over || !fits(now) || here.toLowerCase() === now.at.toLowerCase();
  const hide = button("", "icon", toggleTerm);
  hide.innerHTML = '<svg viewBox="0 0 16 16"><path d="m4 6 4 4 4-4"/></svg>';
  hide.title = "Hide (Ctrl+`)";
  hide.setAttribute("aria-label", "Hide the terminal");
  root().querySelector(".term-head")!.replaceChildren(...tabs, add, el("span", "grow"), go, hide);
}

function show(s: Shell | null) {
  now = s;
  list.forEach((x) => (x.box.hidden = x !== s));
  head();
  if (!s) return;
  place();
  s.term.focus();
}
function end(s: Shell) {
  if (!s.over) invoke("term_close", { id: s.id });
  s.term.dispose();
  s.box.remove();
  list = list.filter((x) => x !== s);
  if (s !== now) return head();
  if (list.length) show(list[list.length - 1]);
  else (now = null), close();
}
function close() {
  root().hidden = true;
  $("b-term").classList.remove("on");
  pane().scroll.focus();
}

async function open(dir?: string, shell = prefs.shell ?? 0, host: string | null = null) {
  if (!dir && isSsh(pane().path)) [host, dir] = sshPlace(pane().path);
  const at = host ? `${SSH}${host}|${dir}` : (dir ?? (real(pane().path) ? pane().path : "C:\\"));
  const [{ Terminal }, { FitAddon }] = await Promise.all([import("@xterm/xterm"), import("@xterm/addon-fit"), import("@xterm/xterm/css/xterm.css")]);
  if (!kinds.length) kinds = await invoke("term_shells");
  if (!kinds[shell]) shell = 0;
  prefs.shell = shell;
  save();
  const box = el("div", "term-box");
  root().append(box);
  const term = new Terminal({ fontFamily: '"Cascadia Mono", Consolas, monospace', fontSize: 13, lineHeight: 1.15, cursorBlink: true, scrollback: 10_000, theme: colours(), allowProposedApi: false });
  const fit = new FitAddon();
  term.loadAddon(fit);
  const s: Shell = { id: 0, name: host ?? kinds[shell][0], kind: kinds[shell][1], at, host, term, fit, box, over: false };
  list.push(s);
  list.forEach((x) => (x.box.hidden = x !== s));
  now = s;
  term.open(box);
  fit.fit();
  term.attachCustomKeyEventHandler((e) => {
    if (e.type !== "keydown") return true;
    const k = e.key.toLowerCase();
    if (e.ctrlKey && e.key === "`") return toggleTerm(), e.preventDefault(), false;
    // Ctrl+C copies when something is selected, and stops the program otherwise.
    if (e.ctrlKey && k === "c" && (e.shiftKey || term.hasSelection())) return navigator.clipboard.writeText(term.getSelection()), term.clearSelection(), e.preventDefault(), false;
    if (e.ctrlKey && k === "v") return false; // the page pastes it
    return true;
  });
  // The shortcuts of the file list stay out of it.
  box.addEventListener("keydown", (e) => e.stopPropagation());
  box.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    e.stopPropagation();
    menu(e.clientX, e.clientY, [
      ["Copy", "Ctrl+C", () => navigator.clipboard.writeText(term.getSelection()), !term.hasSelection()],
      ["Paste", "Ctrl+V", () => invoke<string | null>("clip_plain").then((t) => (t && term.paste(t), term.focus()))],
      ["Clear", "", () => term.clear()],
    ]);
  });
  const out = new Channel<ArrayBuffer>();
  out.onmessage = (d) => {
    if (d.byteLength) return term.write(new Uint8Array(d));
    s.over = true;
    // "exit" closes it, as in any terminal.
    if (list.includes(s)) end(s);
  };
  try {
    s.id = await call<number>("term_open", { dir: host ? dir : at, host, shell, cols: term.cols, rows: term.rows, out });
  } catch {
    s.over = true;
    return end(s);
  }
  // Typing is sent in order, however fast it is.
  let line = Promise.resolve<unknown>(0);
  term.onData((text) => (line = line.then(() => invoke("term_write", { id: s.id, text })).catch(() => {})));
  term.onResize(({ cols, rows }) => invoke("term_size", { id: s.id, cols, rows }));
  invoke("term_size", { id: s.id, cols: term.cols, rows: term.rows });
  head();
  term.focus();
}

export function toggleTerm() {
  const h = root();
  if (!h.hidden) {
    // Looking at the files: the first press goes to the terminal.
    if (!h.contains(document.activeElement)) return now?.term.focus();
    return close();
  }
  h.hidden = false;
  h.style.height = `${prefs.termHeight ?? 260}px`;
  $("b-term").classList.add("on");
  if (list.length) show(now ?? list[0]);
  else open().catch((e) => (close(), toast(String(e))));
}
/** Opens a terminal in a folder, beside those that are there. */
export const termOn = (host: string, dir: string) => termIn(dir || "~", host);
export function termIn(dir: string, host: string | null = null) {
  if (root().hidden) {
    root().hidden = false;
    root().style.height = `${prefs.termHeight ?? 260}px`;
    $("b-term").classList.add("on");
  }
  open(dir, undefined, host);
}

export function startTerm() {
  const h = root();
  const grip = el("div", "term-grip");
  h.append(grip, el("div", "term-head"));
  grip.onpointerdown = (e) => {
    grip.setPointerCapture(e.pointerId);
    const [y, was] = [e.clientY, h.offsetHeight];
    grip.onpointermove = (m) => {
      prefs.termHeight = Math.round(Math.max(110, Math.min(innerHeight - 240, was + y - m.clientY)));
      h.style.height = `${prefs.termHeight}px`;
    };
    grip.onpointerup = () => ((grip.onpointermove = null), save());
  };
  new ResizeObserver(() => requestAnimationFrame(place)).observe(h);
  addEventListener("glide:place", () => h.hidden || head());
const paint = () => setTimeout(() => list.forEach((s) => (s.term.options.theme = colours())), 60);
  addEventListener("look", paint);
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", paint);
  // The window only hides, and nothing may go on running unseen.
  getCurrentWindow().listen("closed", () => [...list].forEach(end));
}
