/** Columns of the details view, and what Windows says about files for those that need asking. */
import { invoke } from "@tauri-apps/api/core";
import type { Item } from "./files";

export interface Column { name: string; width: number; /** Names of Windows properties. */ props?: string[]; date?: boolean; right?: boolean }
export const COLUMNS: Record<string, Column> = {
  time: { name: "Modified", width: 150 },
  kind: { name: "Type", width: 120 },
  size: { name: "Size", width: 92, right: true },
  made: { name: "Created", width: 150 },
  where: { name: "Original location", width: 280 },
  pixels: { name: "Dimensions", width: 120, props: ["System.Image.HorizontalSize", "System.Image.VerticalSize", "System.Video.FrameWidth", "System.Video.FrameHeight"] },
  length: { name: "Length", width: 90, props: ["System.Media.Duration"] },
  taken: { name: "Date taken", width: 150, props: ["System.Photo.DateTaken"], date: true },
  title: { name: "Title", width: 200, props: ["System.Title"] },
  artist: { name: "Artist", width: 160, props: ["System.Music.Artist"] },
  album: { name: "Album", width: 160, props: ["System.Music.AlbumTitle"] },
  author: { name: "Author", width: 150, props: ["System.Author"] },
  pages: { name: "Pages", width: 80, props: ["System.Document.PageCount"] },
  words: { name: "Tags in the file", width: 150, props: ["System.Keywords"] },
  camera: { name: "Camera", width: 150, props: ["System.Photo.CameraModel"] },
  bits: { name: "Bit rate", width: 100, props: ["System.Audio.EncodingBitrate"] },
  frames: { name: "Frame rate", width: 130, props: ["System.Video.FrameRate"] },
  version: { name: "File version", width: 120, props: ["System.FileVersion"] },
  company: { name: "Company", width: 160, props: ["System.Company"] },
  owner: { name: "Owner", width: 170, props: ["System.FileOwner"] },
  seen: { name: "Last opened", width: 150, props: ["System.DateAccessed"], date: true },
};
export const asked = (id: string) => !!COLUMNS[id]?.props;

/** Text and a number to sort by. */
export type Cell = [string, number];
const kept = new Map<string, Cell>();
const key = (i: Item, id: string) => `${id}|${i.time}|${i.path}`;
export const cell = (i: Item, id: string) => kept.get(key(i, id));

/** Asks Windows about files it was not asked about yet. `came` runs as answers arrive. */
export async function read(items: Item[], ids: string[], came: () => void) {
  const want = ids.filter(asked);
  const left = items.filter((i) => !i.dir && !i.bin && !i.path.startsWith("glide:") && want.some((id) => !kept.has(key(i, id))));
  if (!want.length || !left.length) return;
  if (kept.size > 200_000) kept.clear();
  const names = [...new Set(want.flatMap((id) => COLUMNS[id].props!))];
  const work = async () => {
    for (let some = left.splice(0, 40); some.length; some = left.splice(0, 40)) {
      const r = await invoke<Cell[][]>("columns", { paths: some.map((i) => i.path), names }).catch(() => [] as Cell[][]);
      some.forEach((i, n) => {
        const at = (p: string): Cell => r[n]?.[names.indexOf(p)] ?? ["", 0];
        for (const id of want) {
          const v = COLUMNS[id].props!.map(at);
          const [w, h] = v[0][1] ? [v[0][1], v[1]?.[1]] : [v[2]?.[1], v[3]?.[1]];
          kept.set(key(i, id), id === "pixels" ? (w && h ? [`${w} × ${h}`, w * h] : ["", 0]) : v[0]);
        }
      });
      came();
    }
  };
  await Promise.all([work(), work(), work()]);
}

let pen: CanvasRenderingContext2D | null = null;
/** How wide the longest of these texts is on the screen. */
export function widest(texts: Iterable<string>, font: string) {
  pen ??= document.createElement("canvas").getContext("2d")!;
  pen.font = font;
  let w = 0;
  for (const t of texts) if (t) w = Math.max(w, pen.measureText(t).width);
  return Math.ceil(w);
}
