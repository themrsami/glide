/** Ask AI: the panel beside the files. The work itself happens in ai.rs. */
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { confirm, pane, parent, prefs, real, save, title } from "./files";
import { $, base, button, el, num, toast } from "./jobs";
import { when } from "./names";

interface Provider { id: string; name: string; kind: string; base: string; models: string[]; hint: string }
interface State { providers: Provider[]; provider: string; model: string; picked: boolean; outside: boolean }
interface Change { change: number; what: string; path?: string; dir?: boolean; count?: number; rows?: (string | [string, string])[]; before?: string | null; after?: string | null; undone?: boolean }
type News =
  | { type: "text" | "think" | "tool" | "error"; text: string }
  | { type: "run"; tag: string; name: string; args: Record<string, unknown> }
  | { type: "ran"; tag: string; ok: boolean; text: string }
  | { type: "ask"; ask: number; kind: string; title: string; detail: string }
  | ({ type: "change" } & Change)
  | { type: "done"; used: [number, number] };

/** What a chat showed, so it can be shown again. */
type Taped = { type: "me"; text: string; folder: string } | { type: "stop" } | News;
interface Kept { id: string; title: string; folder: string; time: number }
const LAST = "ask-chat";

/** Where each provider answers, and where its keys are made. */
const KNOWN: [id: string, name: string, kind: string, base: string, keys: string, looks?: RegExp][] = [
  ["deepseek", "DeepSeek", "openai", "https://api.deepseek.com", "https://platform.deepseek.com/api_keys"],
  ["anthropic", "Claude", "anthropic", "https://api.anthropic.com", "https://platform.claude.com/settings/keys", /^sk-ant-/],
  ["openai", "OpenAI", "openai", "https://api.openai.com/v1", "https://platform.openai.com/api-keys", /^sk-(proj|svcacct)-/],
  ["gemini", "Gemini", "openai", "https://generativelanguage.googleapis.com/v1beta/openai", "https://aistudio.google.com/apikey", /^AIza/],
  ["openrouter", "OpenRouter", "openai", "https://openrouter.ai/api/v1", "https://openrouter.ai/keys", /^sk-or-/],
  ["xai", "Grok", "openai", "https://api.x.ai/v1", "https://console.x.ai", /^xai-/],
  ["moonshot", "Kimi", "openai", "https://api.moonshot.ai/v1", "https://platform.moonshot.ai/console/api-keys"],
  ["zai", "GLM", "openai", "https://api.z.ai/api/paas/v4", "https://z.ai/manage-apikey/apikey-list"],
  ["qwen", "Qwen", "openai", "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", "https://modelstudio.console.alibabacloud.com"],
  ["mistral", "Mistral", "openai", "https://api.mistral.ai/v1", "https://console.mistral.ai/api-keys"],
  ["groq", "Groq", "openai", "https://api.groq.com/openai/v1", "https://console.groq.com/keys", /^gsk_/],
  ["ollama", "Ollama", "openai", "http://localhost:11434/v1", ""],
  ["lmstudio", "LM Studio", "openai", "http://localhost:1234/v1", ""],
  ["other", "Another one", "openai", "", ""],
];

const host = $("ask");
const svg = (d: string) => `<svg viewBox="0 0 16 16">${d}</svg>`;
const icon = (label: string, d: string, run: () => unknown) => {
  const b = button("", "icon", run);
  b.innerHTML = svg(d);
  b.title = label;
  b.setAttribute("aria-label", label);
  return b;
};
const CHEVRON = '<path d="m5 6.500 3 3 3-3"/>';
const web = (url: string) => invoke("open_path", { path: url, verb: null }).catch((e) => toast(String(e)));
const short = (m: string) => m.replace(/^models\//, "");

let state: State;
let id = "";
let busy = false;
let log: HTMLElement;
/** The settings lie over the chat, so it is still there afterwards. */
let desk: HTMLElement;
let box: HTMLTextAreaElement;
let send: HTMLButtonElement;
let place: HTMLElement;
let name: HTMLButtonElement;

/* The panel */

export async function toggle(on = host.hidden) {
  prefs.ask = on;
  save();
  if (!on) {
    host.hidden = true;
    $("b-ask").classList.remove("on");
    return pane().scroll.focus();
  }
  $("b-ask").classList.add("on");
  host.style.width = `${prefs.askWidth}px`;
  host.hidden = false;
  if (!state) {
    state = await invoke<State>("ai_state");
    build();
    // New models of the providers show up by themselves.
    invoke<State>("ai_refresh", { force: false }).then((s) => {
      const was = state.model;
      state = s;
      names();
      if (s.model !== was && was) toast(`Now using ${short(s.model)}, the newest of ${s.providers.find((p) => p.id === s.provider)?.name}`);
    });
  }
  box?.focus();
}

function build() {
  const grip = el("i", "grip");
  grip.onpointerdown = (d) => {
    const was = host.offsetWidth;
    grip.setPointerCapture(d.pointerId);
    grip.onpointermove = (m) => (host.style.width = `${(prefs.askWidth = Math.max(300, Math.min(host.parentElement!.offsetWidth - 240, was + d.clientX - m.clientX)))}px`);
    grip.onpointerup = () => ((grip.onpointermove = null), save());
  };
  const head = el("div", "ask-head");
  name = button("", "ask-model cut", () => pick());
  name.title = "Choose the model";
  head.append(name, el("span", "grow"),
    icon("New chat", '<path d="M8 3.500v9M3.500 8h9"/>', fresh),
    icon("Chats", '<path d="M13.500 8A5.500 5.500 0 1 1 11.600 3.800M13.500 2.500v3h-3M8 5v3.200l2.200 1.300"/>', () => (desk.hidden || desk.dataset.at !== "chats" ? chats() : state.providers.length ? chat() : setup())),
    icon("AI settings", '<path d="M2 4.500h6M12 4.500h2M2 11.500h2M8 11.500h6"/><circle cx="10" cy="4.500" r="1.800"/><circle cx="6" cy="11.500" r="1.800"/>', () => (desk.hidden || desk.dataset.at || !state.providers.length ? ((desk.dataset.at = ""), setup()) : chat())),
    icon("Close (Ctrl+I)", '<path d="m4 4 8 8M12 4l-8 8"/>', () => toggle(false)));
  log = el("div", "ask-log");
  log.tabIndex = -1;
  desk = el("div", "ask-log");
  const foot = el("div", "ask-foot");
  place = el("div", "ask-place cut");
  box = document.createElement("textarea");
  box.rows = 1;
  box.setAttribute("aria-label", "Message");
  box.oninput = fit;
  box.onkeydown = (e) => {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) e.preventDefault(), go();
  };
  send = icon("Send", '<path d="M8 12.500v-9M4.500 7 8 3.500 11.500 7"/>', () => (busy ? stop() : go())) as HTMLButtonElement;
  send.classList.add("ask-send");
  const row = el("div", "ask-box");
  row.append(box, send);
  foot.append(place, row);
  host.replaceChildren(grip, head, log, desk, foot);
  // Letters typed here are not shortcuts for the files.
  host.onkeydown = (e) => {
    e.stopPropagation();
    if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "i") return e.preventDefault(), toggle(false);
    if (e.key === "Escape") busy ? stop() : pane().scroll.focus();
    if (/^(f5|f7)$/i.test(e.key) || (e.ctrlKey && /^[rgjufps]$/i.test(e.key))) e.preventDefault();
  };
  const last = localStorage.getItem(LAST);
  fresh();
  if (last && state.providers.length) reopen(last, true);
}
const fit = () => ((box.style.height = "0"), (box.style.height = `${Math.min(200, box.scrollHeight)}px`));
const where = () => {
  if (!place) return;
  const p = pane();
  const n = p.selected.length;
  place.textContent = !real(p.path) ? "Open a folder to work in it" : `In ${title(p.path)}${n ? `, ${n === 1 ? p.selected[0].name : `${num.format(n)} items`} selected` : ""}`;
};
addEventListener("glide:place", where);

function fresh() {
  if (id) invoke("ai_end", { chat: id });
  id = Math.random().toString(36).slice(2);
  tape = [];
  localStorage.removeItem(LAST);
  works(false);
  if (!state.providers.length) return setup();
  const none = el("div", "ask-none");
  none.append(el("strong", "", "What should I do here?"));
  for (const t of ["Sort this folder into subfolders by kind", "Explain the selected files in a few lines", "Find everything about invoices in here", "Give these files clear names"]) none.append(button(t, "ask-idea", () => ((box.value = t), box.focus())));
  none.append(el("p", "", "I work in the open folder. Changes are shown and can be taken back. Commands and other folders need your word first."));
  log.replaceChildren(none);
  chat();
}
function chat() {
  desk.dataset.at = "";
  desk.hidden = true;
  log.hidden = false;
  names();
  box.focus();
}
function names() {
  const p = state.providers.find((x) => x.id === state.provider);
  name.replaceChildren(el("span", "cut", p ? short(state.model) : "Ask AI"));
  if (p) name.insertAdjacentHTML("beforeend", svg(CHEVRON));
  name.disabled = !p;
  host.querySelector<HTMLElement>(".ask-foot")!.hidden = !p;
  box.placeholder = p ? `Ask ${p.name}` : "";
  where();
}
function works(on: boolean) {
  busy = on;
  if (!send) return;
  send.innerHTML = svg(on ? '<rect x="4.500" y="4.500" width="7" height="7" rx="1.500" fill="currentColor"/>' : '<path d="M8 12.500v-9M4.500 7 8 3.500 11.500 7"/>');
  send.title = on ? "Stop (Esc)" : "Send (Enter)";
  send.setAttribute("aria-label", send.title);
  host.classList.toggle("busy", on);
}

/* Chats that stay */

let tape: Taped[] = [];
/** An old chat is being shown: nothing in it happens again. */
let playing = false;
let live = new Set<number>();
function record(n: Taped) {
  if (n.type === "tool" || n.type === "ask") return;
  const last = tape.at(-1);
  if ((n.type === "text" || n.type === "think") && last?.type === n.type) return void ((last as { text: string }).text += n.text);
  const c = { ...n };
  // Very large files are named, not kept twice.
  if (c.type === "change" && (c.before?.length ?? 0) + (c.after?.length ?? 0) > 4e5) c.before = c.after = null;
  tape.push(c);
}
function keepChat() {
  const me = tape[0];
  if (me?.type !== "me") return;
  localStorage.setItem(LAST, id);
  const name = me.text.trim().split("\n", 1).join("").slice(0, 120);
  invoke("ai_keep", { chat: id, title: name, folder: me.folder, tape }).catch((e) => toast(String(e)));
}
async function reopen(to: string, quiet = false) {
  if (busy) await stop();
  const r = await invoke<{ tape: Taped[]; live: number[] }>("ai_open", { chat: to }).catch((e) => (quiet || toast(String(e)), null));
  // Something may have been written while it was being read.
  if (!r || (quiet && tape.length)) return;
  id = to;
  tape = r.tape;
  live = new Set(r.live);
  localStorage.setItem(LAST, id);
  log.replaceChildren();
  playing = true;
  tape.forEach(play);
  if (!/^(done|error|stop)$/.test(tape.at(-1)?.type ?? "done")) end();
  playing = false;
  chat();
  log.scrollTop = log.scrollHeight;
}
async function chats() {
  const l = await invoke<Kept[]>("ai_chats");
  const page = el("div", "ask-chats");
  const rows = el("div", "ask-olds");
  const find = Object.assign(document.createElement("input"), { placeholder: "Find a chat", className: "filter" });
  find.setAttribute("aria-label", "Find a chat");
  const list = () => {
    const words = find.value.toLowerCase().split(/\s+/);
    rows.replaceChildren(...l.filter((k) => words.every((w) => `${k.title} ${k.folder}`.toLowerCase().includes(w))).map((k) => {
      const r = el("div", k.id === id ? "ask-old on" : "ask-old");
      const b = button("", "", () => reopen(k.id));
      b.append(el("span", "cut", k.title), el("span", "dim cut", [k.folder && title(k.folder), when(k.time)].filter(Boolean).join(", ")));
      b.title = k.title;
      r.append(b, icon("Delete this chat", '<path d="m4 4 8 8M12 4l-8 8"/>', async () => {
        await invoke("ai_drop", { chat: k.id });
        if (k.id === id) fresh();
        chats();
      }));
      return r;
    }));
  };
  find.oninput = list;
  list();
  page.append(el("strong", "", "Chats"), ...(l.length > 6 ? [find] : []), l.length ? rows : el("p", "dim", "Your chats will be listed here."), el("p", "dim", "They stay on this PC, encrypted for your Windows account."));
  if (l.length > 1) {
    const all = button("Delete all chats", "btn", async () => {
      if (!all.dataset.sure) return void ((all.dataset.sure = "1"), (all.textContent = `Delete all ${num.format(l.length)} for good?`));
      await invoke("ai_drop", { chat: null });
      fresh();
      chats();
    });
    page.append(all);
  }
  desk.replaceChildren(page);
  desk.dataset.at = "chats";
  desk.hidden = false;
  log.hidden = true;
}

/** The models of all providers, with a box to find one. */
function pick() {
  const old = host.querySelector(".ask-pick");
  if (old) return old.remove();
  const p = el("div", "ask-pick");
  const find = el("input") as HTMLInputElement;
  find.placeholder = "Find a model";
  const list = el("div");
  const draw = () => {
    const q = find.value.toLowerCase().split(/\s+/).filter(Boolean);
    list.replaceChildren(...state.providers.flatMap((x) => {
      const l = x.models.filter((m) => q.every((w) => `${x.name} ${m}`.toLowerCase().includes(w))).slice(0, 120);
      return l.length ? [el("div", "label", x.name), ...l.map((m, i) => {
        const b = button(short(m), "cut", async () => {
          p.remove();
          state = await invoke<State>("ai_choose", { provider: x.id, model: m, outside: state.outside });
          names();
          box.focus();
        });
        b.setAttribute("aria-checked", String(x.id === state.provider && m === state.model));
        if (i === 0 && m === x.models[0]) b.append(el("span", "ask-best", "Newest best"));
        return b;
      })] : [];
    }));
    if (!list.childElementCount) list.append(el("div", "label", "Nothing found"));
  };
  find.oninput = draw;
  find.onkeydown = (e) => {
    if (e.key === "Enter") list.querySelector("button")?.click();
    if (e.key === "Escape") e.stopPropagation(), p.remove(), box.focus();
  };
  draw();
  const again = button("Check for new models", "link", async () => {
    again.textContent = "Asking the providers";
    state = await invoke<State>("ai_refresh", { force: true });
    again.textContent = "Check for new models";
    names();
    draw();
  });
  const follow = el("p", "dim", state.picked ? "The model was picked by hand, so it stays. Pick the first one to follow the newest again." : "Glide uses the newest best model by itself, unless you pick another.");
  p.append(find, list, follow, again);
  host.append(p);
  find.focus();
  list.querySelector('[aria-checked="true"]')?.scrollIntoView({ block: "center" });
  const away = (e: PointerEvent) => p.contains(e.target as Node) || name.contains(e.target as Node) || (p.remove(), removeEventListener("pointerdown", away, true));
  addEventListener("pointerdown", away, true);
}

/* Settings */

function setup() {
  const page = el("div", "ask-setup");
  if (state.providers.length) {
    page.append(button("Back to the chat", "link", chat), el("strong", "", "Your providers"));
    for (const p of state.providers) {
      const r = el("div", "ask-have");
      const t = el("div");
      t.append(el("b", "", p.name), el("div", "dim", `${num.format(p.models.length)} models${p.hint ? `, key ends in ${p.hint}` : ""}`));
      r.append(t, button("Remove", "link", async () => {
        if (!(await confirm(`Remove ${p.name}?`, "Its key is deleted from this PC. You can add it again later.", "Remove"))) return;
        state = await invoke<State>("ai_forget", { id: p.id });
        setup();
      }));
      page.append(r);
    }
    const out = el("label", "ask-out");
    const c = el("input") as HTMLInputElement;
    c.type = "checkbox";
    c.setAttribute("role", "switch");
    c.checked = state.outside;
    c.onchange = async () => (state = await invoke<State>("ai_choose", { provider: state.provider, model: state.model, outside: c.checked }));
    const t = el("span");
    t.append(el("b", "", "Use other folders without asking"), el("div", "dim", "Commands and files with passwords still ask."));
    out.append(t, c);
    page.append(out);
  }
  page.append(el("strong", "", state.providers.length ? "Add another" : "Choose who answers"));
  const grid = el("div", "ask-who");
  const form = el("div", "ask-form");
  let now = KNOWN[0];
  const key = el("input") as HTMLInputElement;
  key.type = "password";
  key.autocomplete = "off";
  key.spellcheck = false;
  const at = el("input") as HTMLInputElement;
  at.spellcheck = false;
  const why = el("p", "bad");
  const get = button("", "link", () => web(now[4]));
  const note = el("p", "dim");
  const local = () => /^http:\/\/(localhost|127\.|192\.168\.|10\.)/.test(at.value);
  const yes = button("Connect", "btn primary", async () => {
    why.textContent = "";
    yes.disabled = true;
    yes.textContent = "Connecting";
    try {
      let who = now[1];
      let key_ = now[0];
      if (key_ === "other") (who = new URL(at.value).host), (key_ = `other ${who}`);
      state = await invoke<State>("ai_connect", { id: key_, name: who, kind: now[2], base: at.value, key: key.value });
      key.value = "";
      log.childElementCount ? chat() : fresh();
      toast(`${who} is ready with ${short(state.model)}`);
    } catch (e) {
      why.textContent = e instanceof TypeError ? "Enter the address of the provider" : String(e);
    }
    yes.disabled = false;
    yes.textContent = "Connect";
  });
  const more = el("label", "label", "Address");
  more.append(at);
  const choose = (k: (typeof KNOWN)[0]) => {
    now = k;
    [...grid.children].forEach((b, i) => b.setAttribute("aria-checked", String(KNOWN[i] === k)));
    at.value = k[3];
    at.placeholder = "https://";
    key.placeholder = local() ? "No key needed" : `Key from ${k[0] === "other" ? "your provider" : k[1]}`;
    key.hidden = k[0] === "ollama" || k[0] === "lmstudio";
    get.textContent = `Get a key from ${k[1]}`;
    get.hidden = !k[4];
    more.hidden = !!k[4];
    note.textContent = key.hidden ? "Runs on this PC. Nothing leaves it." : "The key is encrypted by Windows and stays on this PC. What the AI reads in your files is sent to this provider.";
    why.textContent = "";
  };
  grid.append(...KNOWN.map((k) => button(k[1], "", () => (choose(k), (key.hidden ? at : key).focus()))));
  key.oninput = () => {
    const k = KNOWN.find((x) => x[5]?.test(key.value.trim()));
    if (k && k !== now) choose(k);
  };
  for (const i of [key, at]) i.onkeydown = (e) => e.key === "Enter" && yes.click();
  form.append(key, more, why, note, yes, get);
  page.append(grid, form);
  choose(now);
  desk.replaceChildren(page);
  desk.hidden = false;
  log.hidden = true;
  names();
  host.querySelector<HTMLElement>(".ask-foot")!.hidden = true;
}

/* Talking */

let part: HTMLElement | null = null;
let written = "";
let drawing = 0;
/** One place for all thoughts about a question; a gap where a step came between. */
let think: HTMLElement | null = null;
let gap = false;
let steps = new Map<string, HTMLElement>();
let made: { n: number; e: HTMLElement }[] = [];
let wait: HTMLElement | null = null;

const near = () => log.scrollHeight - log.scrollTop - log.clientHeight < 80;
function put(e: HTMLElement) {
  const low = near();
  wait?.remove();
  log.append(e);
  if (busy && wait) log.append(wait);
  if (low) log.scrollTop = log.scrollHeight;
  return e;
}
async function go() {
  const text = box.value.trim();
  if (!text || busy) return;
  const p = pane();
  if (!desk.hidden) chat();
  log.querySelector(".ask-none")?.remove();
  box.value = "";
  fit();
  works(true);
  wait = el("div", "ask-wait", "Thinking");
  const me: Taped = { type: "me", text, folder: real(p.path) ? p.path : "" };
  record(me);
  play(me);
  log.scrollTop = log.scrollHeight;
  try {
    await invoke("ai_send", { chat: id, folder: real(p.path) ? p.path : null, selected: p.selected.map((i) => i.path), text });
    keepChat();
  } catch (e) {
    record({ type: "error", text: String(e) });
    end(String(e));
  }
}
async function stop() {
  await invoke("ai_stop", { chat: id });
  record({ type: "stop" });
  end("Stopped", true);
}
function end(why = "", calm = false) {
  flush();
  wait?.remove();
  wait = null;
  works(false);
  log.querySelectorAll(".ask-q").forEach((q) => q.remove());
  log.querySelectorAll(".ask-step.live").forEach((s) => s.classList.remove("live"));
  if (why) put(el("div", calm ? "ask-note" : "ask-bad", why));
  if (made.length > 1) {
    const l = made;
    const b = put(button(`Undo all ${num.format(l.length)} changes`, "btn ask-all", async () => {
      b.remove();
      // The latest first, as later steps may stand on earlier ones.
      for (const m of [...l].reverse()) if (!(await back(m.n, m.e))) return;
      toast("All taken back");
    }));
  }
  if (!playing) keepChat();
}

let parse: ((t: string) => string) | null = null;
async function flush() {
  cancelAnimationFrame(drawing);
  drawing = 0;
  if (!part) return;
  const [p, t] = [part, written];
  if (!parse) {
    const [{ marked }, { default: purify }] = await Promise.all([import("marked"), import("dompurify")]);
    // No pictures: loading one would tell its server what was read here.
    parse = (x) => purify.sanitize(marked.parse(x, { async: false }), { FORBID_TAGS: ["style", "form", "input", "button", "img", "svg", "video", "audio", "picture", "source", "iframe"], FORBID_ATTR: ["style", "class", "id"] });
  }
  const low = near();
  p.innerHTML = parse(t);
  for (const a of p.querySelectorAll("a")) a.title = a.getAttribute("href") ?? "";
  for (const c of p.querySelectorAll("pre")) c.append(icon("Copy", '<rect x="5.500" y="5.500" width="8" height="8" rx="1.500"/><path d="M10.500 3.200A1.200 1.200 0 0 0 9.500 2.500H4A1.500 1.500 0 0 0 2.500 4v5.500c0 .5.3.9.7 1"/>', () => (navigator.clipboard.writeText(c.querySelector("code")?.textContent ?? ""), toast("Copied"))));
  if (low) log.scrollTop = log.scrollHeight;
}
host.addEventListener("click", (e) => {
  const a = (e.target as HTMLElement).closest("a");
  if (!a) return;
  e.preventDefault();
  if (/^https?:/i.test(a.href)) web(a.href);
});

const S = (v: unknown) => String(v ?? "");
const at = (v: unknown) => (!v || v === "." ? "the folder" : base(S(v)));
const DOES: Record<string, (a: Record<string, unknown>) => string> = {
  list_folder: (a) => `Looked into ${at(a.path)}`,
  find_files: (a) => `Looked for names with “${S(a.pattern)}”`,
  search_text: (a) => `Searched for “${S(a.query)}” in ${at(a.path)}`,
  read_file: (a) => `Read ${at(a.path)}`,
  write_file: (a) => `Write ${at(a.path)}`,
  edit_file: (a) => `Change ${at(a.path)}`,
  make_folder: (a) => `Make the folder ${at(a.path)}`,
  move_items: () => "Move and rename",
  copy_item: (a) => `Copy ${at(a.from)}`,
  delete_items: () => "Delete",
  run_command: (a) => `Command: ${S(a.command).split("\n")[0]}`,
};
const MAKES = /^(write_file|edit_file|make_folder|move_items|copy_item|delete_items)$/;

getCurrentWindow().listen<News & { chat: string }>("ai", ({ payload: n }) => {
  if (n.chat !== id || !busy) return;
  record(n);
  play(n);
  if (n.type === "change") keepChat();
});
function play(n: Taped) {
  if (n.type === "me") {
    flush();
    (part = think = null), (steps = new Map()), (made = []);
    put(el("div", "ask-me", n.text));
  } else if (n.type === "stop") end("Stopped", true);
  else if (n.type === "text") {
    if (!part) (part = put(el("article", "paper ask-it"))), (written = "");
    written += n.text;
    drawing ||= requestAnimationFrame(flush);
    if (wait) wait.textContent = "Writing";
  } else if (n.type === "think") {
    if (!n.text) return;
    if (!think) {
      flush();
      part = null;
      think = put(el("details", "ask-think"));
      think.append(el("summary", "", "Thoughts"), el("div"));
    } else if (gap) think.lastElementChild!.textContent += "\n\n";
    gap = false;
    think.lastElementChild!.textContent += n.text;
  } else if (n.type === "tool") {
    flush();
    part = null;
    gap = true;
    if (wait) wait.textContent = MAKES.test(n.text) ? "Preparing a change" : "Working";
  } else if (n.type === "run") {
    flush();
    part = null;
    const d = el("details", "ask-step live");
    const s = el("summary", "cut", DOES[n.name]?.(n.args) ?? n.name);
    s.title = S(n.args.path ?? n.args.command);
    d.append(s);
    steps.set(n.tag, put(d));
    if (wait) wait.textContent = "Working";
  } else if (n.type === "ran") {
    const d = steps.get(n.tag);
    d?.classList.remove("live");
    d?.classList.toggle("bad", !n.ok);
    d?.append(el("pre", "", n.text));
    if (d?.dataset.shown && n.ok) d.remove();
    if (wait) wait.textContent = "Thinking";
  } else if (n.type === "change") {
    const d = [...steps.values()].at(-1);
    if (d) d.dataset.shown = "1";
    change(n);
  } else if (n.type === "ask") question(n);
  else if (n.type === "error") end(n.text === "STOPPED" ? "" : n.text);
  else if (n.type === "done") {
    end();
    if (n.used[0]) put(el("div", "ask-note", `${num.format(n.used[0])} tokens read, ${num.format(n.used[1])} written`));
  }
}

function question(n: { ask: number; kind: string; title: string; detail: string }) {
  const q = el("div", "ask-q");
  const say = (answer: string) => (invoke("ai_answer", { chat: id, ask: n.ask, answer }), q.remove(), box.focus());
  const cmd = n.kind === "command";
  q.append(el("strong", "", cmd ? "Run this command?" : n.title));
  if (cmd) q.append(el("p", "", n.title));
  q.append(el("pre", "", n.detail));
  if (cmd) q.append(el("p", "dim", "A command can also change things outside this folder, and Glide can't undo it."));
  const row = el("div", "row");
  const no = button("Don't allow", "btn", () => say("no"));
  row.append(no);
  if (n.kind !== "secret") row.append(button(cmd ? "Allow all commands" : "Allow all other folders", "btn", () => say("always")));
  row.append(button(cmd ? "Run" : "Allow", "btn primary", () => say("yes")));
  q.append(row, ...(n.kind !== "secret" ? [el("p", "dim", "“All” lasts until you start a new chat.")] : []));
  put(q);
  log.scrollTop = log.scrollHeight;
  if (wait) wait.textContent = "Waiting for you";
  // Not on Allow: a key pressed while typing must not be taken for a yes.
  if (document.activeElement !== box || !box.value) no.focus();
}

async function back(n: number, e: HTMLElement) {
  try {
    await invoke("ai_undo", { chat: id, change: n });
    e.classList.add("undone");
    e.querySelector(".ask-undo")?.replaceWith(el("span", "dim", "Taken back"));
    made = made.filter((m) => m.n !== n);
    for (const t of tape) if (t.type === "change" && t.change === n) t.undone = true;
    keepChat();
    return true;
  } catch (x) {
    toast(String(x));
    return false;
  }
}
const WORD: Record<string, string> = { written: "New", changed: "Changed", made: "New folder", copied: "Copied", moved: "Moved", deleted: "Deleted" };
function change(c: Change) {
  const d = el("details", "ask-change") as HTMLDetailsElement;
  const s = el("summary");
  const what = el("b", "", WORD[c.what]);
  const rows = el("div", "ask-rows");
  if (c.path) {
    const go = button(base(c.path), "link cut", () => pane().go(parent(c.path!)!, "new", base(c.path!)));
    go.title = c.path;
    s.append(what, go);
    if (c.after != null) {
      const [lines, plus, minus] = diff(c.before ?? "", c.after);
      s.append(el("span", "dim num", [plus && `+${num.format(plus)}`, minus && `−${num.format(minus)}`].filter(Boolean).join(" ")));
      rows.className = "ask-diff";
      rows.append(...lines);
      d.open = lines.length < 14;
    }
  } else {
    s.append(what, el("span", "cut", `${num.format(c.count!)} ${c.count === 1 ? "item" : "items"}`));
    for (const r of c.rows ?? []) {
      const x = el("div");
      if (typeof r === "string") x.textContent = r;
      else x.append(el("span", "dim", r[0]), " → ", r[1]);
      rows.append(x);
    }
    if (c.count! > (c.rows ?? []).length) rows.append(el("div", "dim", `and ${num.format(c.count! - c.rows!.length)} more`));
    d.open = (c.rows ?? []).length < 9;
  }
  const u = button("Undo", "link ask-undo", () => back(c.change, d));
  u.addEventListener("click", (e) => e.preventDefault());
  const can = !c.undone && (!playing || live.has(c.change));
  s.append(el("span", "grow"), ...(can ? [u] : c.undone ? [el("span", "dim", "Taken back")] : []));
  d.classList.toggle("undone", !!c.undone);
  d.append(s);
  if (rows.childElementCount) d.append(rows);
  else d.classList.add("bare");
  put(d);
  if (can) made.push({ n: c.change, e: d });
}

/** Changed lines with two lines around them. */
export function diff(a: string, b: string): [HTMLElement[], number, number] {
  // The line end at the end of a file is not a line of its own.
  const lines = (t: string) => (t ? t.replace(/\n$/, "").split("\n") : []);
  const [x, y] = [lines(a), lines(b)];
  let i = 0;
  while (i < x.length && i < y.length && x[i] === y[i]) i++;
  let k = 0;
  while (k < x.length - i && k < y.length - i && x[x.length - 1 - k] === y[y.length - 1 - k]) k++;
  const [p, q] = [x.slice(i, x.length - k), y.slice(i, y.length - k)];
  type L = [sign: " " | "+" | "-", text: string];
  const out: L[] = x.slice(0, i).map((t): L => [" ", t]);
  if (p.length * q.length < 4e6) {
    const w = q.length + 1;
    const best = new Uint32Array((p.length + 1) * w);
    for (let m = p.length - 1; m >= 0; m--) for (let n = q.length - 1; n >= 0; n--) best[m * w + n] = p[m] === q[n] ? best[(m + 1) * w + n + 1] + 1 : Math.max(best[(m + 1) * w + n], best[m * w + n + 1]);
    let [m, n] = [0, 0];
    while (m < p.length || n < q.length) {
      if (m < p.length && n < q.length && p[m] === q[n]) out.push([" ", p[m++]]), n++;
      else if (n >= q.length || (m < p.length && best[(m + 1) * w + n] >= best[m * w + n + 1])) out.push(["-", p[m++]]);
      else out.push(["+", q[n++]]);
    }
  } else out.push(...p.map((t): L => ["-", t]), ...q.map((t): L => ["+", t]));
  out.push(...x.slice(x.length - k).map((t): L => [" ", t]));
  const count = (s: string) => out.filter((l) => l[0] === s).length;
  const rows: HTMLElement[] = [];
  let gap = false;
  out.forEach(([s, t], n) => {
    if (rows.length > 300) return;
    if (s === " " && !out.slice(Math.max(0, n - 2), n + 3).some((l) => l[0] !== " ")) return void (gap = true);
    if (gap && rows.length) rows.push(el("div", "gap"));
    gap = false;
    rows.push(el("div", s === "+" ? "plus" : s === "-" ? "minus" : "", t || " "));
  });
  return [rows, count("+"), count("-")];
}
