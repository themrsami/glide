/** Keeps what the camera wrote (date, place, lens) when a JPEG is saved again. */

const EXIF = [0x45, 0x78, 0x69, 0x66, 0, 0];

/** The camera's part of a JPEG: upright now, and without the small preview,
 *  which would still show the picture as it was before. */
export function camera(jpeg: Uint8Array): Uint8Array | null {
  const v = new DataView(jpeg.buffer, jpeg.byteOffset, jpeg.byteLength);
  if (v.byteLength < 4 || v.getUint16(0) !== 0xffd8) return null;
  for (let at = 2; at + 10 < v.byteLength; ) {
    const mark = v.getUint16(at);
    if (mark >> 8 !== 0xff || mark === 0xffda) return null;
    const long = v.getUint16(at + 2);
    if (mark === 0xffe1 && EXIF.every((b, k) => jpeg[at + 4 + k] === b)) {
      const out = jpeg.slice(at, at + 2 + long);
      try {
        clean(new DataView(out.buffer, 10));
        return out;
      } catch {
        return null; // damaged, so better none than a wrong one
      }
    }
    at += 2 + long;
  }
  return null;
}
function clean(v: DataView) {
  const le = v.getUint16(0) === 0x4949;
  const u16 = (p: number) => v.getUint16(p, le);
  const u32 = (p: number) => v.getUint32(p, le);
  const first = u32(4);
  const n = u16(first);
  for (let k = 0; k < n; k++) {
    const e = first + 2 + k * 12;
    if (u16(e) === 0x0112) v.setUint16(e + 8, 1, le);
  }
  const link = first + 2 + n * 12;
  const second = u32(link);
  v.setUint32(link, 0, le);
  if (!second) return;
  let [from, long] = [0, 0];
  const m = u16(second);
  for (let k = 0; k < m; k++) {
    const e = second + 2 + k * 12;
    if (u16(e) === 0x0201) from = u32(e + 8);
    if (u16(e) === 0x0202) long = u32(e + 8);
  }
  for (let k = from; from && k < Math.min(from + long, v.byteLength); k++) v.setUint8(k, 0);
}
/** Puts that part into a new JPEG. */
export function withCamera(jpeg: Uint8Array, part: Uint8Array | null) {
  if (!part) return jpeg;
  const out = new Uint8Array(jpeg.length + part.length);
  out.set(jpeg.subarray(0, 2));
  out.set(part, 2);
  out.set(jpeg.subarray(2), 2 + part.length);
  return out;
}
