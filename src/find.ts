/** Finding words in a document that is shown as a page, such as Word and Markdown. */
import { el, num } from "./jobs";
import { tool } from "./view";

const BLOCK = "p, li, td, th, h1, h2, h3, h4, h5, h6, pre, blockquote, div, article, section";

/** Where the words are. They may run over several pieces of text, as Word cuts them up, but not from one paragraph into the next. */
function look(page: HTMLElement, words: string): Range[] {
  const parts: { node: Text; at: number }[] = [];
  let text = "";
  let last: Element | null = null;
  const walk = document.createTreeWalker(page, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) {
    const node = walk.currentNode as Text;
    const on = node.parentElement!;
    if (on.closest("style, script")) continue;
    const block = on.closest(BLOCK);
    if (block !== last) (text += "\0"), (last = block);
    parts.push({ node, at: text.length });
    text += node.data;
  }
  const what = new RegExp(words.trim().split(/\s+/).map((w) => w.replace(/[\\^$.*+?()[\]{}|/]/g, "\\$&")).join("\\s+"), "giu");
  const out: Range[] = [];
  let k = 0;
  for (const m of text.matchAll(what)) {
    const end = m.index + m[0].length;
    while (k + 1 < parts.length && parts[k + 1].at <= m.index) k++;
    let z = k;
    while (z + 1 < parts.length && parts[z + 1].at < end) z++;
    const r = document.createRange();
    r.setStart(parts[k].node, m.index - parts[k].at);
    r.setEnd(parts[z].node, end - parts[z].at);
    out.push(r);
  }
  return out;
}

/** A field above the page. `leave` gives the keys back to the page. */
export function finder(page: () => HTMLElement | null, leave: () => void) {
  const bar = el("div", "pdf-find");
  const word = el("input") as HTMLInputElement;
  word.placeholder = "Find in this document";
  word.setAttribute("aria-label", word.placeholder);
  word.spellcheck = false;
  const says = el("span", "dim");
  says.setAttribute("role", "status");
  let hits: Range[] = [];
  let at = 0;
  let typing = 0;
  let sought = "";
  const show = () => {
    const now = hits[at];
    CSS.highlights.set("found", new Highlight(...hits));
    CSS.highlights.set("found-now", new Highlight(...(now ? [now] : [])));
    says.textContent = !word.value.trim() ? "" : hits.length ? `${num.format(at + 1)} of ${num.format(hits.length)}` : "Nothing found";
    const p = page();
    if (!now || !p) return;
    const [r, b] = [now.getBoundingClientRect(), p.getBoundingClientRect()];
    // Word pages are drawn smaller to fit, and scrolling counts in their own size.
    if (r.top < b.top + 50 || r.bottom > b.bottom - 20) p.scrollTop += (r.top - b.top - b.height / 3) / (p.currentCSSZoom || 1);
  };
  const seek = () => {
    clearTimeout(typing);
    sought = word.value;
    const p = page();
    hits = p && word.value.trim() ? look(p, word.value) : [];
    // Goes on from what is on screen, not from the first page.
    const top = p?.getBoundingClientRect().top ?? 0;
    at = Math.max(0, hits.findIndex((r) => r.getBoundingClientRect().bottom > top));
    show();
  };
  const step = (d: number) => {
    // The page may have been drawn again since.
    if (word.value !== sought || !hits[at]?.startContainer.isConnected) return seek();
    at = (at + d + hits.length) % hits.length;
    show();
  };
  const shut = () => {
    if (!bar.isConnected) return false;
    clearTimeout(typing);
    bar.remove();
    hits = [];
    CSS.highlights.delete("found");
    CSS.highlights.delete("found-now");
    leave();
    return true;
  };
  word.oninput = () => (clearTimeout(typing), (typing = setTimeout(seek, 120)));
  word.onkeydown = (e) => {
    if (e.key === "Enter") e.preventDefault(), step(e.shiftKey ? -1 : 1);
    if (e.key === "Escape") e.stopPropagation(), shut();
  };
  bar.append(word, says,
    tool("Previous (Shift+Enter)", '<path d="m4 10 4-4 4 4"/>', () => step(-1)),
    tool("Next (Enter)", '<path d="m4 6 4 4 4-4"/>', () => step(1)),
    tool("Close (Esc)", '<path d="m4 4 8 8M12 4l-8 8"/>', shut));
  return {
    shut,
    open() {
      const p = page();
      if (!p) return;
      const chosen = getSelection()?.toString().trim();
      p.closest(".stagebox")!.append(bar);
      if (chosen && chosen.length < 80 && !chosen.includes("\n")) word.value = chosen;
      word.focus();
      word.select();
      seek();
    },
  };
}