/** Words for kinds of files and for dates. */
import { size } from "./jobs";
import { AUDIO, ext, IMAGE, isFilm, type Seen } from "./view";

const KINDS: Record<string, string> = { pdf: "PDF document", docx: "Word document", doc: "Word document", xlsx: "Excel workbook", xls: "Excel workbook", pptx: "PowerPoint deck", txt: "Text", md: "Markdown", exe: "Application", lnk: "Shortcut", msi: "Installer", dll: "Library", zip: "ZIP archive", ts: "TypeScript file", mts: "TypeScript file", tsx: "TypeScript file", js: "JavaScript file", mjs: "JavaScript file", jsx: "JavaScript file", html: "Web page", htm: "Web page", css: "Style sheet", json: "JSON file", py: "Python file", rs: "Rust file" };
export function kindOf(i: Pick<Seen, "name" | "path" | "dir" | "film">) {
  if (i.dir && /^\\\\[^\\]+$/.test(i.path)) return "Computer";
  if (i.dir) return "Folder";
  const e = ext(i.name);
  if (isFilm(i)) return `${e.toUpperCase()} video`;
  return KINDS[e] ?? (IMAGE.has(e) ? `${e.toUpperCase()} image` : AUDIO.has(e) ? `${e.toUpperCase()} audio` : e ? `${e.toUpperCase()} file` : "File");
}

const hm = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
const dmy = new Intl.DateTimeFormat(undefined, { day: "numeric", month: "short", year: "numeric" });
export const when = (t: number) => {
  if (t <= 0) return "";
  const d = new Date(t);
  return d.toDateString() === new Date().toDateString() ? `Today, ${hm.format(d)}` : dmy.format(d);
};
export const about = (i: Seen) => [kindOf(i), i.dir ? "" : size(i.size), when(i.time)].filter(Boolean).join(", ");
