/** The PDF viewer: pages, search, contents, forms, and marking up. */
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import * as lib from "pdfjs-dist";
import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import "pdfjs-dist/web/pdf_viewer.css";
import { pick as pickFiles } from "./picker";
import { button, el, num, toast } from "./jobs";
import { organise } from "./pages";
import { signature } from "./sign";
import { passwordForm } from "./lock";
import { askText, editPage, removeMarks } from "./parts";
import { saveFile, stamp } from "./save";
import { ASSETS, scans } from "./scan";
import { onRelease, tool, type Extra, type Seen } from "./view";

// The viewer part looks for the library here while it loads.
(globalThis as unknown as { pdfjsLib: unknown }).pdfjsLib = lib;
const parts = import("pdfjs-dist/web/pdf_viewer.mjs");
lib.GlobalWorkerOptions.workerSrc = workerUrl;

const MODE = lib.AnnotationEditorType;
const SET = lib.AnnotationEditorParamsType;
const HIGHLIGHTS = { yellow: "#f6e58d", green: "#b9dfa6", blue: "#a9d3e8", rose: "#f0b8bd", sand: "#e8c99b" };
const INKS = ["#1d2b2d", "#2c5b60", "#3f5677", "#9a4636", "#8f6330"];

/** Reads only the parts of the file that are needed, so a huge one opens at once. */
async function reader(path: string, time: number) {
  const url = `${convertFileSrc(path)}?t=${time}`;
  const part = async (from: number, to: number) => {
    const r = await fetch(url, { headers: { Range: `bytes=${from}-${to - 1}` } });
    if (!r.ok) throw new Error("This file can't be read");
    return { bytes: new Uint8Array(await r.arrayBuffer()), total: Number(/\/(\d+)$/.exec(r.headers.get("content-range") ?? "")?.[1] ?? 0) };
  };
  const first = await part(0, 65536);
  const length = first.total || first.bytes.length;
  const range = new lib.PDFDataRangeTransport(length, first.bytes);
  range.requestDataRange = async (from, to) => {
    const out = new Uint8Array(to - from);
    let at = 0;
    // One answer holds about a megabyte at most.
    while (at < out.length) {
      const { bytes } = await part(from + at, to);
      if (!bytes.length) return;
      out.set(bytes.subarray(0, out.length - at), at);
      at += bytes.length;
    }
    range.onDataRange(from, out);
  };
  return range;
}

/** A signature in a usual size. As a drawing around the picture it stays sharp. */
async function small(url: string) {
  const img = new Image();
  img.src = url;
  await img.decode();
  const w = Math.min(170, (70 * img.naturalWidth) / img.naturalHeight);
  const h = (w * img.naturalHeight) / img.naturalWidth;
  return new File([`<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}"><image width="${w}" height="${h}" href="${url}"/></svg>`], "Signature.svg", { type: "image/svg+xml" });
}

/** The page, how far down it, and the zoom if it was changed. Older versions kept the page alone. */
type Place = number | [page: number, down: number, zoom: string];
type Places = Record<string, Place>;
const places = (): Places => JSON.parse(localStorage.getItem("pdf-pages") ?? "{}");
function keepPlace(path: string, page: number, down: number, zoom: string) {
  const { [path]: _, ...rest } = places();
  // Only the last hundred documents are remembered.
  localStorage.setItem("pdf-pages", JSON.stringify(Object.fromEntries([...Object.entries(rest).slice(-99), ...(page > 1 || down > 0.02 || zoom ? [[path, [page, down, zoom]]] : [])])));
}

export async function pdf(box: HTMLElement, i: Seen, full: boolean): Promise<Extra> {
  const { EventBus, PDFViewer, PDFLinkService, PDFFindController, GenericL10n } = await parts;
  box.classList.add("fill", "pdf");
  const [range, time] = await Promise.all([reader(i.path, i.time), stamp(i.path)]);
  const task = lib.getDocument({
    range,
    rangeChunkSize: 1 << 18,
    disableAutoFetch: true,
    disableStream: true,
    ...ASSETS,
    enableXfa: true,
  });
  let gone = false;
  onRelease(box, () => ((gone = true), task.destroy()));
  const doc = await open();

  /** Asks for the password in place, as often as it takes. */
  function open() {
    let typed = "";
    let verdict: { ok: (x?: unknown) => void; no: (e: string) => void } | null = null;
    return new Promise<lib.PDFDocumentProxy>((ok, no) => {
      task.onPassword = async (give: (p: string) => void, reason: number) => {
        if (verdict) return verdict.no("That password isn't right"), (verdict = null), void (retry = give);
        retry = give;
        const known = reason === lib.PasswordResponses.NEED_PASSWORD && (await invoke<string | null>("key_of", { path: i.path }));
        if (known) return give(known);
        const f = passwordForm(i.path, () => f.box.remove(), undefined, (p) => new Promise((yes, bad) => {
          typed = p;
          verdict = { ok: yes, no: bad };
          retry(p);
        }));
        box.replaceChildren(f.box);
        if (full) f.field.focus();
      };
      let retry: (p: string) => void = () => {};
      task.promise.then((d) => {
        if (typed) invoke("key_keep", { path: i.path, password: typed });
        verdict?.ok();
        ok(d);
      }, no);
    });
  }
  if (gone) return {};
  let heard: (page: number, left: number) => void = () => {};
  const scan = full ? scans(doc, () => gone, (p, left) => heard(p, left)) : null;

  const bus = new EventBus();
  const links = new PDFLinkService({ eventBus: bus, externalLinkTarget: 2 });
  const find = new PDFFindController({ eventBus: bus, linkService: links });
  const scroll = el("div", "pdf-scroll") as HTMLDivElement;
  const sheet = el("div", "pdfViewer") as HTMLDivElement;
  scroll.append(sheet);
  scroll.tabIndex = -1;
  const body = el("div", "pdf-body");
  const main = el("div", "pdf-main");
  main.append(scroll);
  body.append(main);
  const view = new PDFViewer({
    container: scroll,
    viewer: sheet,
    eventBus: bus,
    linkService: links,
    findController: find,
    removePageBorders: true,
    l10n: new GenericL10n(undefined as never),
    annotationMode: full ? lib.AnnotationMode.ENABLE_FORMS : lib.AnnotationMode.ENABLE,
    annotationEditorMode: full ? MODE.NONE : MODE.DISABLE,
    annotationEditorHighlightColors: Object.entries(HIGHLIGHTS).map((x) => x.join("=")).join(","),
  });
  links.setViewer(view);
  box.replaceChildren(body);
  const ready = new Promise<void>((ok) => bus.on("pagesinit", () => ok(), { once: true }));
  view.setDocument(doc);
  links.setDocument(doc, null);
  await ready;
  let fitted = "page-width";
  const fit = (to: string) => (view.currentScaleValue = fitted = to);
  // A page as wide as a big window would show three lines at a time.
  const wide = () => {
    view.currentScaleValue = fitted;
    if (full && fitted === "page-width" && view.currentScale > 1.15) view.currentScale = 1.15;
  };
  wide();
  const was = places()[i.path] ?? 1;
  const [page0, down0, zoom0] = typeof was === "number" ? [was, 0, ""] : was;
  if (full && zoom0) {
    if (zoom0 === "page-fit") fit(zoom0);
    else (fitted = ""), (view.currentScale = Number(zoom0) || 1);
  }
  const at = Math.min(page0, doc.numPages);
  if (at > 1) view.currentPageNumber = at;
  /** The top edge of the window, counted from the top of a page in heights of it. */
  const lies = (n: number) => {
    const [s, p] = [scroll.getBoundingClientRect(), view.getPageView(n - 1).div.getBoundingClientRect()];
    return p.height ? { down: (s.top - p.top) / p.height, height: p.height } : null;
  };
  const start = page0 === at && down0 ? lies(at) : null;
  if (start) scroll.scrollTop += (down0 - start.down) * start.height;
  let width = scroll.clientWidth;
  const sizes = new ResizeObserver(() => {
    if (scroll.clientWidth === width || !scroll.clientWidth) return;
    width = scroll.clientWidth;
    if (fitted) wide();
  });
  sizes.observe(scroll);

  const zoom = (factor: number, origin?: [number, number]) => {
    fitted = "";
    view.updateScale({ drawingDelay: 250, scaleFactor: factor, ...(origin ? { origin } : {}) });
  };
  scroll.addEventListener("wheel", (e) => {
    if (!e.ctrlKey) return;
    e.preventDefault();
    zoom(Math.exp(-e.deltaY / 400), [e.clientX, e.clientY]);
  }, { passive: false });
  const meta = `${num.format(doc.numPages)} ${doc.numPages === 1 ? "page" : "pages"}`;

  if (!full) {
    const count = el("div", "pdf-count");
    const tell = () => (count.textContent = `${view.currentPageNumber} of ${doc.numPages}`);
    tell();
    bus.on("pagechanging", tell);
    main.append(count);
    onRelease(box, () => ((gone = true), sizes.disconnect(), view.setDocument(null as never), task.destroy()));
    return { meta };
  }

  /* The bar above the pages */

  const bar = el("div", "pdf-bar");
  const page = el("input", "pdf-page") as HTMLInputElement;
  page.setAttribute("aria-label", "Page");
  page.value = String(view.currentPageNumber);
  page.onfocus = () => page.select();
  page.onkeydown = (e) => {
    if (e.key !== "Enter") return;
    const n = Number(page.value);
    if (n >= 1 && n <= doc.numPages) view.currentPageNumber = Math.round(n);
    else page.value = String(view.currentPageNumber);
    scroll.focus();
  };
  const percent = button("", "btn flat pdf-zoom", () => fit(fitted === "page-width" ? "page-fit" : "page-width"));
  percent.title = "Switch between page width and whole page";
  const scaled = () => (percent.textContent = `${Math.round(view.currentScale * 100)}%`);
  scaled();
  bus.on("scalechanging", scaled);
  bus.on("pagechanging", () => {
    page.value = String(view.currentPageNumber);
    mark();
  });

  /* Pages and contents at the side */

  const side = el("div", "pdf-side");
  side.hidden = true;
  const thumbs = el("div", "pdf-thumbs");
  const tree = el("div", "pdf-tree");
  tree.hidden = true;
  const drawn = new IntersectionObserver((l) => l.forEach(async (x) => {
    if (!x.isIntersecting) return;
    drawn.unobserve(x.target);
    const p = await doc.getPage(Number((x.target as HTMLElement).dataset.page));
    const v = p.getViewport({ scale: 1 });
    const c = x.target.querySelector("canvas")!;
    const to = p.getViewport({ scale: (124 * devicePixelRatio) / v.width });
    c.width = to.width;
    c.height = to.height;
    await p.render({ canvas: c, viewport: to }).promise.catch(() => {});
  }), { root: thumbs, rootMargin: "300px" });
  const mark = () => {
    thumbs.querySelector(".here")?.classList.remove("here");
    const b = thumbs.children[view.currentPageNumber - 1];
    b?.classList.add("here");
    if (!side.hidden) b?.scrollIntoView({ block: "nearest" });
  };
  const showSide = async () => {
    side.hidden = !side.hidden;
    sideTool.classList.toggle("on", !side.hidden);
    if (side.childElementCount) return mark();
    const first = await doc.getPage(1);
    const shape = first.getViewport({ scale: 1 });
    thumbs.append(...Array.from({ length: doc.numPages }, (_, k) => {
      const b = button("", "", () => (view.currentPageNumber = k + 1));
      b.dataset.page = String(k + 1);
      const c = document.createElement("canvas");
      c.style.aspectRatio = `${shape.width} / ${shape.height}`;
      b.append(c, el("span", "dim", num.format(k + 1)));
      drawn.observe(b);
      return b;
    }));
    const outline = await doc.getOutline();
    if (outline?.length) {
      const add = (l: typeof outline, depth: number) => l.forEach((o) => {
        const b = button(o.title, "cut", () => (o.url ? invoke("open_path", { path: o.url, verb: "" }) : o.dest && links.goToDestination(o.dest)));
        b.style.paddingLeft = `${10 + depth * 14}px`;
        b.title = o.title;
        tree.append(b);
        add(o.items, depth + 1);
      });
      add(outline, 0);
      const tabs = el("div", "pdf-tabs");
      const pick = (t: HTMLElement) => {
        thumbs.hidden = t !== thumbs;
        tree.hidden = t !== tree;
        a.classList.toggle("on", t === thumbs);
        b.classList.toggle("on", t === tree);
      };
      const a = button("Pages", "on", () => pick(thumbs));
      const b = button("Contents", "", () => pick(tree));
      tabs.append(a, b);
      side.append(tabs);
    }
    side.append(thumbs, tree);
    mark();
  };
  const sideTool = tool("Pages and contents", '<rect x="2.500" y="3" width="11" height="10" rx="1.500"/><path d="M6.500 3v10"/>', showSide);
  body.prepend(side);

  /* Search */

  const seek = el("div", "pdf-find");
  seek.hidden = true;
  const word = el("input") as HTMLInputElement;
  word.placeholder = "Find in this document";
  word.spellcheck = false;
  const hits = el("span", "dim");
  hits.setAttribute("role", "status");
  const search = (type: string, back = false) =>
    bus.dispatch("find", { source: seek, type, query: word.value, caseSensitive: false, entireWord: false, highlightAll: true, findPrevious: back, matchDiacritics: false });
  let typing = 0;
  word.oninput = () => (clearTimeout(typing), (typing = setTimeout(() => search(""), 120)));
  word.onkeydown = (e) => {
    if (e.key === "Enter") e.preventDefault(), search("again", e.shiftKey);
    if (e.key === "Escape") e.stopPropagation(), shut();
  };
  const told = (c: { current: number; total: number }) => hits.textContent = (!word.value ? "" : c.total ? `${num.format(c.current)} of ${num.format(c.total)}` : reading ? "" : "Nothing found") + (word.value && reading ? `  Reading scans, ${num.format(reading)} left` : "");
  let reading = 0;
  bus.on("updatefindmatchescount", (e: { matchesCount: { current: number; total: number } }) => told(e.matchesCount));
  bus.on("updatefindcontrolstate", (e: { matchesCount: { current: number; total: number } }) => told(e.matchesCount));
  const shut = () => {
    if (seek.hidden) return false;
    seek.hidden = true;
    bus.dispatch("findbarclose", { source: seek });
    scroll.focus();
    return true;
  };
  const seekOpen = () => {
    seek.hidden = false;
    const t = getSelection()?.toString().trim();
    if (t && t.length < 80 && !t.includes("\n")) word.value = t;
    word.focus();
    word.select();
    if (word.value) search("");
  };
  seek.append(word, hits,
    tool("Previous (Shift+Enter)", '<path d="m4 10 4-4 4 4"/>', () => search("again", true)),
    tool("Next (Enter)", '<path d="m4 6 4 4 4-4"/>', () => search("again")),
    tool("Close (Esc)", '<path d="m4 4 8 8M12 4l-8 8"/>', shut));
  main.append(seek);

  /* Scanned pages */

  const chip = el("div", "pdf-scan");
  chip.hidden = true;
  const tint = button("", "link", () => {
    localStorage.setItem("scan-plain", box.classList.toggle("plain") ? "1" : "");
    tinted();
  });
  const tinted = () => (tint.textContent = box.classList.contains("plain") ? "Show highlight" : "Hide highlight");
  box.classList.toggle("plain", !!localStorage.getItem("scan-plain"));
  tinted();
  let dismissed = false;
  const chipSays = () => (chip.hidden = dismissed || !scan!.scanned.has(view.currentPageNumber));
  chip.append(el("span", "", "Scanned page. Its text can be selected."), button("Copy all", "link", () => copyText()), tint,
    tool("Close", '<path d="m4 4 8 8M12 4l-8 8"/>', () => ((dismissed = true), chipSays())));
  main.append(chip);
  heard = (_, left) => {
    reading = left;
    chipSays();
    if (!left && !seek.hidden && hits.textContent?.includes("Reading")) hits.textContent = hits.textContent.replace(/\s*Reading.*/, "") || "Nothing found";
  };
  bus.on("textlayerrendered", (e: { pageNumber: number; source: { div: HTMLElement } }) => e.source.div.classList.toggle("scan", scan!.scanned.has(e.pageNumber)));
  bus.on("pagechanging", chipSays);
  async function copyText() {
    const t = await scan!.text(view.currentPageNumber);
    if (!t) return toast("No text found on this page");
    await navigator.clipboard.writeText(t);
    toast("Text copied");
  }

  /* Marking up */

  let dirty = false;
  const changed = (on: boolean) => {
    if (on !== dirty) box.dispatchEvent(new CustomEvent("dirty", { detail: on, bubbles: true }));
    dirty = on;
    save.disabled = !on;
    save.classList.toggle("primary", on);
  };
  const watch = () => ((doc.annotationStorage as { onSetModified: unknown }).onSetModified = () => changed(true));
  const options = el("div", "pdf-options");
  options.hidden = true;
  const send = (type: number, value: unknown) => bus.dispatch("switchannotationeditorparams", { source: box, type, value });
  const dots = (colours: string[], type: number, first: string) => colours.map((c) => {
    const b = button("", `swatch${c === first ? " on" : ""}`, () => {
      options.querySelectorAll(".swatch").forEach((x) => x.classList.toggle("on", x === b));
      send(type, c);
    });
    b.style.background = c;
    b.setAttribute("aria-label", `Colour ${c}`);
    return b;
  });
  const slider = (label: string, type: number, min: number, max: number, v: number) => {
    const l = el("label", "", label);
    const s = el("input") as HTMLInputElement;
    Object.assign(s, { type: "range", min, max, value: v });
    s.oninput = () => send(type, Number(s.value));
    l.append(s);
    return l;
  };
  let mode: number = MODE.NONE;
  const editors = new Map<number, HTMLButtonElement>();
  const use = (m: number) => {
    mode = m === mode ? MODE.NONE : m;
    view.annotationEditorMode = { mode };
    editors.forEach((b, k) => b.classList.toggle("on", k === mode));
    options.hidden = mode === MODE.NONE;
    const say = (t: string) => el("span", "dim", t);
    if (mode === MODE.HIGHLIGHT) options.replaceChildren(...dots(Object.values(HIGHLIGHTS), SET.HIGHLIGHT_COLOR, HIGHLIGHTS.yellow), say("Select text, or draw over a scan"));
    if (mode === MODE.FREETEXT) options.replaceChildren(...dots(INKS, SET.FREETEXT_COLOR, INKS[0]), slider("Size", SET.FREETEXT_SIZE, 6, 48, 12), say("Click on the page and type"));
    if (mode === MODE.INK) options.replaceChildren(...dots(INKS, SET.INK_COLOR, INKS[0]), slider("Width", SET.INK_THICKNESS, 1, 16, 2), say("Draw on the page"));
    if (mode === MODE.STAMP) options.replaceChildren(
      button("Sign", "btn primary", async () => {
        const url = await signature();
        if (url) send(SET.CREATE, { bitmapFile: await small(url) });
      }),
      button("Add a picture", "btn", () => send(SET.CREATE, null)), say("Then drag it into place"));
    // The editors start with colours of their own, so ours are set once they are there.
    if (mode === MODE.INK) setTimeout(() => send(SET.INK_COLOR, INKS[0]), 60);
    if (mode === MODE.FREETEXT) setTimeout(() => send(SET.FREETEXT_COLOR, INKS[0]), 60);
  };
  // A drawing or a note counts from its first stroke or letter, not only once it is finished.
  let pressed = false;
  scroll.addEventListener("pointerdown", () => (pressed = mode === MODE.INK), true);
  scroll.addEventListener("pointermove", () => pressed && !dirty && changed(true), true);
  scroll.addEventListener("pointerup", () => (pressed = false), true);
  scroll.addEventListener("input", (e) => (e.target as HTMLElement).closest(".freeTextEditor") && changed(true), true);
  const editor = (m: number, label: string, svg: string) => {
    const b = tool(label, svg, () => use(m));
    editors.set(m, b);
    return b;
  };

  async function store(copy = false) {
    // Leaving the editor finishes what is being typed or drawn.
    if (mode !== MODE.NONE) use(mode);
    await new Promise((ok) => setTimeout(ok, 50));
    save.disabled = true;
    try {
      const data = await doc.saveDocument();
      const out = await saveFile(i.path, data, { time: known, copy });
      if (!out) return changed(true), false;
      if (!copy) known = out.time;
      changed(copy ? dirty : false);
      toast(copy ? `${out.name} made` : "Saved");
      return true;
    } catch (e) {
      changed(true);
      toast(String((e as Error)?.message ?? e));
      return false;
    } finally {
      watch();
    }
  }
  let known = time;
  const save = button("Save", "btn flat", () => store());
  save.title = "Save (Ctrl+S). Ctrl+Shift+S saves a copy";
  watch();
  changed(false);

  /** Windows prints pictures of the pages, with marks and filled in forms. */
  async function print() {
    const out = el("div", "pdf-print");
    const note = `Preparing ${meta}`;
    toast(note);
    const urls: string[] = [];
    try {
      const store = doc.annotationStorage.print;
      for (let k = 1; k <= doc.numPages && !gone; k++) {
        const p = await doc.getPage(k);
        const one = p.getViewport({ scale: 1 });
        const scale = Math.min(200 / 72, 3600 / Math.max(one.width, one.height));
        const v = p.getViewport({ scale });
        const c = document.createElement("canvas");
        c.width = v.width;
        c.height = v.height;
        await p.render({ canvas: c, viewport: v, intent: "print", annotationMode: lib.AnnotationMode.ENABLE_STORAGE, printAnnotationStorage: store }).promise;
        const img = new Image();
        img.src = URL.createObjectURL(await new Promise<Blob>((ok) => c.toBlob((b) => ok(b!), "image/jpeg", 0.92)));
        urls.push(img.src);
        await img.decode();
        out.append(img);
        c.width = 0;
      }
      if (gone) return;
      document.body.append(out);
      window.print();
    } catch (e) {
      toast(`Printing didn't work: ${(e as Error)?.message ?? e}`);
    } finally {
      out.remove();
      urls.forEach((u) => URL.revokeObjectURL(u));
    }
  }

  /** This page as a picture, with its marks. `scale` is dots to a point. */
  const paper = async (scale: number) => {
    const p = await doc.getPage(view.currentPageNumber);
    const one = p.getViewport({ scale: 1 });
    const v = p.getViewport({ scale: Math.min(scale, 5000 / Math.max(one.width, one.height)) });
    const c = document.createElement("canvas");
    c.width = v.width;
    c.height = v.height;
    await p.render({ canvas: c, viewport: v, intent: "print", annotationMode: lib.AnnotationMode.ENABLE_STORAGE, printAnnotationStorage: doc.annotationStorage.print }).promise;
    return { pic: c, scale: v.scale };
  };
  const drawn2 = async (scale: number) => {
    const { pic } = await paper(scale);
    return new Uint8Array(await (await new Promise<Blob>((ok) => pic.toBlob((b) => ok(b!)))).arrayBuffer());
  };
  const more = tool("More", '<path d="M3.500 8h.1M8 8h.1M12.500 8h.1"/>', () => {
    if (list.isConnected) return list.remove();
    main.append(list);
    setTimeout(() => addEventListener("pointerdown", (e) => list.contains(e.target as Node) || list.remove(), { once: true, capture: true }));
  });
  const list = el("div", "pdf-more");
  const entry = (text: string, run: () => unknown) => list.append(button(text, "", async () => {
    list.remove();
    try {
      await run();
    } catch (e) {
      toast(String((e as Error)?.message ?? e).split("LOCKED|")[0] || "That file needs its password. Open it once first");
    }
  }));
  const again = () => box.dispatchEvent(new CustomEvent("again", { bubbles: true }));
  const settled = async () => !dirty || (await store());
  const change = async () => {
    if ((await settled()) && (await editPage(doc, i, view.currentPageNumber))) again();
  };
  /** This page in the photo editor, with all of its tools. Saving puts it back into the document. */
  const retouch = async () => {
    if (!(await settled())) return;
    const n = view.currentPageNumber;
    const [{ pic, scale }, { editPhoto }] = await Promise.all([paper(300 / 72), import("./photo")]);
    if (gone) return;
    const host = el("div", "stagebox");
    const was = { ...extra };
    let saved = false;
    const close = () => {
      host.remove();
      box.style.display = "";
      Object.assign(extra, was);
      saved ? again() : scroll.focus();
    };
    box.after(host);
    box.style.display = "none";
    const store = async (jpeg: Uint8Array, copy: boolean) => {
      const name = await invoke<string>("page_picture", jpeg, { headers: { "x-path": encodeURIComponent(i.path), "x-page": String(n), "x-scale": String(scale), "x-copy": copy ? "1" : "" } });
      saved ||= !copy;
      return name;
    };
    await editPhoto(host, i, extra, close, undefined, { name: `${i.name}, page ${num.format(n)}`, pic, store }).catch((e) => (close(), Promise.reject(e)));
  };
  const ways = el("div", "pdf-more pdf-ways");
  const way = (name: string, about: string, run: () => Promise<unknown>) => {
    const b = button(name, "", () => (ways.remove(), run().catch((e) => toast(String((e as Error)?.message ?? e)))));
    b.append(el("span", "dim", about));
    ways.append(b);
  };
  way("Words and objects", "Change, move or delete them. Text stays text", change);
  way("Like a photo", "Read and change any text, Urdu too, Heal, Clone, Remove, Hide, Draw", retouch);
  const edit = button("Edit", "btn flat", () => {
    if (ways.isConnected) return ways.remove();
    ways.style.right = `${Math.max(8, main.getBoundingClientRect().right - edit.getBoundingClientRect().right)}px`;
    main.append(ways);
    ways.querySelector("button")!.focus();
    setTimeout(() => addEventListener("pointerdown", (e) => ways.contains(e.target as Node) || edit.contains(e.target as Node) || ways.remove(), { once: true, capture: true }));
  });
  edit.title = "Change what is on this page (E)";
  entry("Remove a watermark", async () => {
    if ((await settled()) && (await removeMarks(i))) again();
  });
  entry("Organise pages", async () => {
    if (!(await settled())) return;
    // Pages are moved by Glide itself, which knows the password from here.
    const done = await organise(doc, i, () => pickFiles({ multiple: true, filters: [{ name: "PDF", extensions: ["pdf"] }] }) as Promise<string[] | null>);
    if (done) again();
  });
  entry("Two pages side by side", () => ((view.spreadMode = view.spreadMode ? 0 : 1), (fitted = "page-width"), wide()));
  entry("Save this page as a picture", async () => toast(`${(await saveFile(i.path, await drawn2(200 / 72), { ext: "png" }))!.name} made`));
  entry("Copy the text of this page", async () => {
    await copyText();
  });
  entry("Make the scan searchable", async () => {
    if (!(await settled())) return;
    const words = await scan!.all((n) => toast(`Reading page ${num.format(n)} of ${num.format(doc.numPages)}`));
    if (gone) return;
    if (!words.length) return toast("This document has its text already");
    await invoke("page_words", { path: i.path, words, copy: false });
    toast("Any program can search it now. The old version is in the Recycle Bin");
    again();
  });
  const stamped = async (text: string | null) => {
    if (!(await settled())) return;
    await invoke("page_stamp", { path: i.path, text, copy: false });
    toast(text ? "Watermark added" : "Pages numbered");
    again();
  };
  entry("Add page numbers", () => stamped(null));
  entry("Add a watermark", async () => {
    const t = await askText("Add a watermark", "Text across every page", "Add");
    if (t) await stamped(t);
  });
  entry("Save its photos to a folder", async () => toast(`${await invoke<string>("page_pictures", { path: i.path })} made`));
  entry("Save a copy", () => store(true));

  const dark = tool("Dark pages", '<path d="M12.800 9.600A5.300 5.300 0 0 1 6.400 3.200a5.300 5.300 0 1 0 6.400 6.400z"/>', () => {
    const on = box.classList.toggle("night");
    dark.classList.toggle("on", on);
    localStorage.setItem("pdf-night", on ? "1" : "");
  });
  if (localStorage.getItem("pdf-night")) box.classList.add("night"), dark.classList.add("on");
  const group = (...l: HTMLElement[]) => {
    const g = el("div", "row");
    g.append(...l);
    return g;
  };
  bar.append(
    group(sideTool, page, el("span", "dim", `of ${num.format(doc.numPages)}`)),
    group(tool("Zoom out (Ctrl+-)", '<path d="M3.500 8h9"/>', () => zoom(1 / 1.15)), percent, tool("Zoom in (Ctrl++)", '<path d="M3.500 8h9M8 3.500v9"/>', () => zoom(1.15)),
      tool("Turn right", '<path d="M12.800 8.500a4.900 4.900 0 1 1-1.400-4L13 6M13 2.800V6H9.800"/>', () => (view.pagesRotation = (view.pagesRotation + 90) % 360)), dark),
    group(
      editor(MODE.HIGHLIGHT, "Highlight", '<path d="m5 9 5.500-5.500 2.500 2.500L7.500 11.500H5zM3 13.500h10"/>'),
      editor(MODE.FREETEXT, "Write text", '<path d="M3.500 5V3.500h9V5M8 3.500v9M6.300 12.500h3.400"/>'),
      editor(MODE.INK, "Draw", '<path d="M2.500 10.500c2-5 4-7 5-6s-2.500 6-1 6.500 2.500-3 3.500-2.500-.5 2.500.5 2.500 1.500-.5 3-1.500"/>'),
      editor(MODE.STAMP, "Sign or add a picture", '<rect x="2.500" y="3.500" width="11" height="9" rx="1.500"/><path d="m3 11 3-3 2 2 2.500-2.500L13 10"/>')),
    group(tool("Find (Ctrl+F)", '<circle cx="7" cy="7" r="4"/><path d="m10 10 3.500 3.500"/>', seekOpen), tool("Print (Ctrl+P)", '<path d="M4.500 6V2.500h7V6M4.500 11.500h-2V6h11v5.500h-2M4.500 9.500h7v4h-7z"/>', print), more, edit, save),
  );
  box.prepend(bar, options);

  const last = () => {
    const n = view.currentPageNumber;
    keepPlace(i.path, n, Number((lies(n)?.down ?? 0).toFixed(4)), fitted === "page-width" ? "" : fitted || view.currentScale.toFixed(3));
  };
  onRelease(box, () => {
    gone = true;
    last();
    sizes.disconnect();
    drawn.disconnect();
    view.setDocument(null as never);
    task.destroy();
  });

  const turn = (d: number) => (view.currentPageNumber = Math.max(1, Math.min(doc.numPages, view.currentPageNumber + d)));
  const extra: Extra = {
    meta,
    own: true,
    dirty: () => dirty,
    save: () => store(),
    back: () => (ways.isConnected ? (ways.remove(), true) : shut()) || (mode !== MODE.NONE && (use(mode), true)),
    key: (e) => {
      const k = e.key.toLowerCase();
      if (e.ctrlKey) {
        if (k === "f") return seekOpen(), true;
        if (k === "p") return void print(), true;
        if (k === "s") return void (e.shiftKey ? store(true) : dirty && store()), true;
        if (k === "+" || k === "=") return zoom(1.15), true;
        if (k === "-") return zoom(1 / 1.15), true;
        if (k === "0") return fit("page-width"), wide(), true;
        // Undo and redo belong to the marks on the page.
        return /^[zy]$/.test(k);
      }
      // While marking up, keys act on the marks and never on the file.
      if (mode !== MODE.NONE) return /^(delete|backspace| |arrow.*)$/.test(k);
      const step = { arrowdown: 70, arrowup: -70, pagedown: scroll.clientHeight * 0.9, pageup: -scroll.clientHeight * 0.9 }[k];
      if (step) return scroll.scrollBy(0, step), true;
      if (k === "arrowright") return turn(1), true;
      if (k === "arrowleft") return turn(-1), true;
      if (k === "home") return (view.currentPageNumber = 1), true;
      if (k === "end") return (view.currentPageNumber = doc.numPages), true;
      if (k === "e") return edit.click(), true;
      return false;
    },
  };
  return extra;
}
