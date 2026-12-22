/** The editor for text and code, with a preview beside it for pages, pictures and Markdown. */
import { invoke } from "@tauri-apps/api/core";
import { autocompletion, closeBrackets, closeBracketsKeymap, completionKeymap } from "@codemirror/autocomplete";
import { defaultKeymap, history, historyKeymap, indentWithTab, toggleComment } from "@codemirror/commands";
import { bracketMatching, foldGutter, foldKeymap, HighlightStyle, indentOnInput, indentUnit, LanguageSupport, StreamLanguage, syntaxHighlighting, type StreamParser } from "@codemirror/language";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { Compartment, EditorState, type Extension } from "@codemirror/state";
import { drawSelection, EditorView, highlightActiveLine, highlightActiveLineGutter, keymap, lineNumbers, rectangularSelection } from "@codemirror/view";
import { tags as t } from "@lezer/highlight";
import { base, button, el, num, toast } from "./jobs";
import { choose, type Saved } from "./save";
import { ext, onAgain, onRelease, type Extra, type Seen } from "./view";

interface Text { text: string; enc: string; eol: string; time: number; readonly: boolean; foreign: boolean }

const look = HighlightStyle.define([
  { tag: [t.keyword, t.modifier, t.operatorKeyword, t.controlKeyword], color: "light-dark(#2c5b60, #8cbcb7)", fontWeight: "600" },
  { tag: [t.tagName, t.heading], color: "light-dark(#2c5b60, #8cbcb7)", fontWeight: "600" },
  { tag: [t.string, t.special(t.string), t.inserted], color: "light-dark(#4f6a2e, #a9c088)" },
  { tag: [t.attributeName, t.propertyName], color: "light-dark(#3f5677, #9bb1d0)" },
  { tag: [t.number, t.bool, t.null, t.atom, t.typeName, t.className, t.unit, t.color], color: "light-dark(#8f6330, #d9b182)" },
  { tag: [t.function(t.variableName), t.function(t.propertyName), t.definition(t.function(t.variableName))], color: "light-dark(#6d4767, #c9a3c2)" },
  { tag: [t.regexp, t.escape, t.deleted, t.invalid], color: "light-dark(#9a4636, #dd9c8e)" },
  { tag: [t.comment, t.meta], color: "var(--dim)", fontStyle: "italic" },
  { tag: t.strong, fontWeight: "700" },
  { tag: t.emphasis, fontStyle: "italic" },
  { tag: [t.link, t.url], color: "var(--accent)", textDecoration: "underline" },
]);

const old = async (p: Promise<unknown>, name: string): Promise<Extension> => new LanguageSupport(StreamLanguage.define(((await p) as Record<string, StreamParser<unknown>>)[name]));
const LANGS: [ends: string, name: string, load: () => Promise<Extension>][] = [
  ["html htm xhtml vue svelte astro", "HTML", async () => (await import("@codemirror/lang-html")).html()],
  ["css less", "CSS", async () => (await import("@codemirror/lang-css")).css()],
  ["scss sass", "SCSS", () => old(import("@codemirror/legacy-modes/mode/css"), "sCSS")],
  ["js mjs cjs jsx", "JavaScript", async () => (await import("@codemirror/lang-javascript")).javascript({ jsx: true })],
  ["ts mts cts", "TypeScript", async () => (await import("@codemirror/lang-javascript")).javascript({ typescript: true })],
  ["tsx", "TypeScript", async () => (await import("@codemirror/lang-javascript")).javascript({ typescript: true, jsx: true })],
  ["json jsonc json5 webmanifest map", "JSON", async () => (await import("@codemirror/lang-json")).json()],
  ["md markdown mdown mdx", "Markdown", async () => (await import("@codemirror/lang-markdown")).markdown()],
  ["py pyw", "Python", async () => (await import("@codemirror/lang-python")).python()],
  ["rs", "Rust", async () => (await import("@codemirror/lang-rust")).rust()],
  ["c h cpp hpp cc cxx ino", "C++", async () => (await import("@codemirror/lang-cpp")).cpp()],
  ["java", "Java", async () => (await import("@codemirror/lang-java")).java()],
  ["go", "Go", async () => (await import("@codemirror/lang-go")).go()],
  ["php", "PHP", async () => (await import("@codemirror/lang-php")).php()],
  ["sql", "SQL", async () => (await import("@codemirror/lang-sql")).sql()],
  ["xml svg xaml csproj resx plist xsl", "XML", async () => (await import("@codemirror/lang-xml")).xml()],
  ["yaml yml", "YAML", async () => (await import("@codemirror/lang-yaml")).yaml()],
  ["cs", "C#", () => old(import("@codemirror/legacy-modes/mode/clike"), "csharp")],
  ["kt kts", "Kotlin", () => old(import("@codemirror/legacy-modes/mode/clike"), "kotlin")],
  ["dart", "Dart", () => old(import("@codemirror/legacy-modes/mode/clike"), "dart")],
  ["swift", "Swift", () => old(import("@codemirror/legacy-modes/mode/swift"), "swift")],
  ["rb", "Ruby", () => old(import("@codemirror/legacy-modes/mode/ruby"), "ruby")],
  ["lua", "Lua", () => old(import("@codemirror/legacy-modes/mode/lua"), "lua")],
  ["sh bash zsh", "Shell", () => old(import("@codemirror/legacy-modes/mode/shell"), "shell")],
  ["ps1 psm1", "PowerShell", () => old(import("@codemirror/legacy-modes/mode/powershell"), "powerShell")],
  ["toml lock", "TOML", () => old(import("@codemirror/legacy-modes/mode/toml"), "toml")],
  ["ini cfg conf properties env editorconfig reg inf", "Settings", () => old(import("@codemirror/legacy-modes/mode/properties"), "properties")],
  ["diff patch", "Diff", () => old(import("@codemirror/legacy-modes/mode/diff"), "diff")],
];
const langOf = (n: string) => LANGS.find((l) => l[0].split(" ").includes(ext(n)));

const PARSER: Record<string, string> = { html: "html", htm: "html", vue: "vue", css: "css", less: "less", scss: "scss", js: "babel", mjs: "babel", cjs: "babel", jsx: "babel", ts: "typescript", mts: "typescript", cts: "typescript", tsx: "typescript", json: "json", jsonc: "json", json5: "json5", md: "markdown", markdown: "markdown", yaml: "yaml", yml: "yaml", svg: "html", xml: "html" };
async function pretty(text: string, e: string, tab: string) {
  const [{ format }, ...plugins] = await Promise.all([import("prettier/standalone"), import("prettier/plugins/html"), import("prettier/plugins/postcss"), import("prettier/plugins/babel"), import("prettier/plugins/typescript"), import("prettier/plugins/estree"), import("prettier/plugins/markdown"), import("prettier/plugins/yaml")]);
  return format(text, { parser: PARSER[e], plugins: plugins as never, printWidth: 100, useTabs: tab === "\t", tabWidth: tab === "\t" ? 4 : tab.length });
}
/** How this file is indented already. */
function tabOf(text: string) {
  const count: Record<string, number> = {};
  let was = 0;
  for (const l of text.split("\n", 2000)) {
    if (/^\t/.test(l)) count["\t"] = (count["\t"] ?? 0) + 1;
    const n = /^ */.exec(l)![0].length;
    if (l.trim() && [2, 3, 4, 8].includes(n - was)) count[" ".repeat(n - was)] = (count[" ".repeat(n - was)] ?? 0) + 1;
    if (l.trim()) was = n;
  }
  return Object.entries(count).sort((a, b) => b[1] - a[1])[0]?.[0] ?? "  ";
}

const draftKey = (p: string) => `draft:${p.toLowerCase()}`;
const folder = (p: string) => p.slice(0, p.lastIndexOf("\\")).toLowerCase();
const trusted = (): string[] => JSON.parse(localStorage.getItem("run-scripts") ?? "[]");

/** Null when the file isn't text that can be edited. `show` draws Markdown. */
export async function code(box: HTMLElement, i: Seen, full: boolean, show: (host: HTMLElement, text: string) => Promise<unknown>): Promise<Extra | null> {
  const opened = await invoke<Text | null>("text_open", { path: i.path });
  if (!opened) return null;
  const file: Text = opened;
  const e = ext(i.name);
  const kind = /^x?html?$/.test(e) ? "page" : e === "svg" ? "picture" : /^(md|markdown|mdown)$/.test(e) ? "paper" : "";
  const lang = langOf(i.name);
  const disk = () => file.text.replace(/\r\n/g, "\n");
  const draft = JSON.parse(localStorage.getItem(draftKey(i.path)) ?? "null") as { text: string; time: number } | null;
  const start = draft && draft.text !== disk() ? draft.text : disk();
  let dirty = start !== disk();
  // The file may have changed since the draft was begun. Saving then asks first.
  if (dirty && draft) file.time = draft.time;
  const tab = tabOf(start);

  box.classList.add("fill", "codebox");
  const bar = el("div", "code-bar");
  const body = el("div", "code-body");
  const foot = el("div", "code-foot dim");
  const write = el("div", "code-edit");
  body.append(write);
  box.replaceChildren(bar, body, foot);

  const state = el("span", "dim unsaved");
  const save = button("Save", "btn flat", () => store());
  save.title = "Save (Ctrl+S)";
  const undoAll = button("Discard", "btn flat", () => reset());
  undoAll.title = "Go back to the file as it was saved";
  const place = el("span");
  const tell = () => {
    state.textContent = dirty ? "Not saved" : "";
    save.disabled = !dirty;
    save.classList.toggle("primary", dirty);
    undoAll.hidden = !dirty;
  };
  let timer = 0;
  const keep = () => {
    clearTimeout(timer);
    timer = 0;
    try {
      if (dirty) localStorage.setItem(draftKey(i.path), JSON.stringify({ text: view.state.doc.toString(), time: file.time }));
      else localStorage.removeItem(draftKey(i.path));
    } catch {
      state.textContent = "Not saved. Too large to keep for later";
    }
  };
  const wrap = new Compartment();
  const words = new Compartment();
  let wrapped = localStorage.getItem("wrap") !== "";
  let quiet = false;
  const view = new EditorView({
    parent: write,
    state: EditorState.create({
      doc: start,
      extensions: [
        lineNumbers(), foldGutter(), highlightActiveLine(), highlightActiveLineGutter(), drawSelection(), rectangularSelection(), history(), indentOnInput(), bracketMatching(), closeBrackets(),
        autocompletion(), highlightSelectionMatches(), search({ top: true }), syntaxHighlighting(look), indentUnit.of(tab), EditorState.tabSize.of(tab === "\t" ? 4 : tab.length),
        EditorState.allowMultipleSelections.of(true), EditorState.readOnly.of(file.readonly), wrap.of(wrapped ? EditorView.lineWrapping : []), words.of([]),
        keymap.of([
          { key: "Mod-s", run: () => (store(), true) },
          { key: "Shift-Alt-f", run: () => (tidy(), true) },
          { key: "Mod-/", run: toggleComment },
          ...closeBracketsKeymap, ...completionKeymap, ...defaultKeymap, ...searchKeymap, ...historyKeymap, ...foldKeymap, indentWithTab,
        ]),
        EditorView.updateListener.of((u) => {
          if (u.docChanged && !quiet) {
            dirty = u.state.doc.toString() !== disk();
            tell();
            clearTimeout(timer);
            timer = setTimeout(() => (keep(), kind && shown !== "code" && draw()), 350);
          }
          if (u.selectionSet || u.docChanged) where();
        }),
      ],
    }),
  });
  function where() {
    const s = view.state.selection.main;
    const l = view.state.doc.lineAt(s.head);
    place.textContent = `Line ${num.format(l.number)}, column ${s.head - l.from + 1}${s.empty ? "" : `, ${num.format(s.to - s.from)} selected`}`;
  }
  const put = (text: string) => {
    const s = view.state.selection.main.head;
    view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text }, selection: { anchor: Math.min(s, text.length) } });
  };
  if (lang)
    lang[2]().then(async (l) => {
      const extra: Extension[] = [];
      if (/HTML|CSS/.test(lang[1])) {
        const { abbreviationTracker, emmetConfig, EmmetKnownSyntax } = await import("@emmetio/codemirror6-plugin");
        extra.push(emmetConfig.of({ syntax: lang[1] === "HTML" ? EmmetKnownSyntax.html : EmmetKnownSyntax.css } as never), abbreviationTracker());
      }
      if (box.isConnected) view.dispatch({ effects: words.reconfigure([...extra, l]) });
    });

  /* Saving */

  async function store(): Promise<boolean> {
    if (!dirty) return true;
    const text = view.state.doc.toString();
    const go = async (time: number): Promise<Saved | null> => {
      try {
        return await invoke<Saved>("text_save", { path: i.path, text, enc: file.enc, eol: file.eol, time });
      } catch (x) {
        if (x === "CHANGED") return (await choose(i.name, "Another program changed this file after you opened it. Saving replaces those changes.", [["Save anyway", "danger"]])) === null ? null : go(0);
        if (x !== "ENCODING") throw x;
        const a = await choose(i.name, "Some letters don't fit the old encoding of this file (ANSI). It can be saved as UTF-8, which nearly every program reads.", [["Save as UTF-8", "primary"]]);
        return a === null ? null : ((file.enc = "UTF-8"), go(time));
      }
    };
    try {
      const s = await go(file.time);
      if (!s) return false;
      file.time = s.time;
      file.text = text;
      // More may have been typed while it was saved.
      dirty = view.state.doc.toString() !== text;
      keep();
      tell();
      facts();
      return true;
    } catch (x) {
      toast(String(x));
      return false;
    }
  }
  async function reset() {
    const was = view.state.doc.toString();
    const now = await invoke<Text | null>("text_open", { path: i.path }).catch(() => null);
    if (now) Object.assign(file, now);
    put(disk());
    toast("Changes discarded", ["Undo", () => put(was)]);
  }
  async function tidy() {
    try {
      const text = view.state.doc.toString();
      const out = await pretty(text, e, tab);
      if (out !== text) put(out);
      else toast("Already tidy");
    } catch (x) {
      toast(`It has a mistake, so it can't be tidied: ${String((x as Error).message).split("\n")[0]}`);
    }
  }

  /* Code and preview */

  const side = el("div", "code-view");
  let shown: "code" | "view" | "both" = "code";
  const token = crypto.randomUUID().replace(/-/g, "");
  let turn = 0;
  let run = !file.foreign && trusted().includes(folder(i.path));
  async function draw() {
    const my = ++turn;
    const text = view.state.doc.toString();
    if (kind === "paper") {
      const at = side.querySelector(".paper")?.scrollTop ?? 0;
      const next = el("div", "code-paper");
      await show(next, text);
      if (my !== turn) return;
      side.replaceChildren(next);
      const p = side.querySelector(".paper");
      if (p) p.scrollTop = at;
    } else if (kind === "picture") {
      // As an image it can neither run scripts nor load anything.
      const img = new Image();
      img.src = URL.createObjectURL(new Blob([text], { type: "image/svg+xml" }));
      const good = await img.decode().then(() => true, () => false);
      if (my === turn) side.replaceChildren(good ? img : el("p", "dim pad2", "This drawing has a mistake and can't be shown"));
      setTimeout(() => URL.revokeObjectURL(img.src), 5000);
    } else {
      const name = await invoke<string>("live_put", { token, path: i.path, text, scripts: run });
      if (my !== turn) return;
      const f = document.createElement("iframe");
      f.title = `Preview of ${i.name}`;
      f.setAttribute("sandbox", run ? "allow-scripts" : "");
      f.referrerPolicy = "no-referrer";
      f.src = `http://live.localhost/${token}/${name.split("/").map(encodeURIComponent).join("/")}`;
      side.querySelector("iframe")?.remove();
      side.append(f);
    }
  }
  const tabs = el("div", "code-tabs");
  tabs.setAttribute("role", "tablist");
  const go = (to: typeof shown) => {
    shown = to;
    body.className = `code-body ${to}`;
    [...tabs.children].forEach((b) => b.setAttribute("aria-selected", String((b as HTMLElement).dataset.to === to)));
    if (to !== "code") draw();
    if (to !== "view" && full) view.focus();
  };
  if (kind) {
    for (const [to, text] of [["code", "Code"], ["view", "Preview"], ...(full ? [["both", "Both"]] : [])]) {
      const b = button(text, "", () => go(to as typeof shown));
      b.dataset.to = to;
      b.setAttribute("role", "tab");
      tabs.append(b);
    }
    body.append(side);
    if (kind === "page") {
      const note = el("div", "code-note");
      const set = () =>
        note.replaceChildren(
          el("span", "dim", run ? "Scripts run. They can read this project and go online" : "Scripts are off"),
          button(run ? "Turn off" : "Run scripts", "link", () => {
            run = !run;
            localStorage.setItem("run-scripts", JSON.stringify([...trusted().filter((x) => x !== folder(i.path)), ...(run ? [folder(i.path)] : [])].slice(-100)));
            set();
            draw();
          }),
        );
      set();
      side.append(note);
    }
  }
  const wrapBtn = button("Wrap", `btn flat${wrapped ? " on" : ""}`, () => {
    wrapped = !wrapped;
    localStorage.setItem("wrap", wrapped ? "1" : "");
    wrapBtn.classList.toggle("on", wrapped);
    view.dispatch({ effects: wrap.reconfigure(wrapped ? EditorView.lineWrapping : []) });
  });
  wrapBtn.title = "Break long lines";
  const tidyBtn = button("Tidy", "btn flat", tidy);
  tidyBtn.title = "Format the whole file (Shift+Alt+F)";
  bar.append(tabs, el("span", "grow"), state, undoAll, ...(full ? [wrapBtn] : []), ...(PARSER[e] && !file.readonly ? [tidyBtn] : []), file.readonly ? el("span", "dim", "Read-only") : save);
  function facts() {
    foot.replaceChildren(place, el("span", "grow"), el("span", "", [lang?.[1] ?? "Text", tab === "\t" ? "Tabs" : `${tab.length} spaces`, file.enc, file.eol === "\n" ? "LF" : "CRLF"].join("   ")));
  }
  facts();
  where();
  tell();
  go(kind && !dirty ? "view" : "code");
  if (dirty) toast(`Your unsaved changes to ${base(i.path)} are still here`);

  // Letters, arrows and Delete belong to the text, never to the files behind it.
  box.addEventListener("keydown", (x) => {
    if (!(x.target as HTMLElement).closest(".cm-editor")) return;
    const k = x.key.toLowerCase();
    if ((x.ctrlKey && /^(w|t|tab)$/.test(k)) || (x.altKey && k === "f4")) return;
    x.stopPropagation();
    if ((x.ctrlKey && /^[rpgjuos]$/.test(k)) || /^f\d+$/.test(k)) x.preventDefault();
  });
  onRelease(box, () => {
    turn++;
    if (timer) keep();
    view.destroy();
    if (kind === "page") invoke("live_drop", { token });
  });
  // The file was written. By us, that is known already; by others, it is read again.
  onAgain(box, async () => {
    const now = await invoke<Text | null>("text_open", { path: i.path }).catch(() => null);
    if (!now || now.time === file.time || !box.isConnected) return;
    if (dirty) return void (state.textContent = "Not saved. The file was changed by another program");
    Object.assign(file, now);
    quiet = true;
    put(disk());
    quiet = false;
    if (shown !== "code") draw();
  });
  return { meta: `${num.format(view.state.doc.lines)} ${view.state.doc.lines === 1 ? "line" : "lines"}`, key: (x) => x.ctrlKey && x.key.toLowerCase() === "s" && (store(), true) };
}
