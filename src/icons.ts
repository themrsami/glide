/** Glide's own icons for files and folders. Nothing here comes from Windows. */
const ext = (n: string) => /\.([^. ]+)$/.exec(n)?.[1].toLowerCase() ?? "";

/** Signs, drawn around the middle of a page (24.5, 27.5). */
const SIGN = {
  none: '<path d="M18 27.500h.1M24.500 27.500h.1M31 27.500h.1"/>',
  lines: '<path d="M17 21.500h15M17 27.500h15M17 33.500h9"/>',
  grid: '<rect x="15.500" y="20" width="18" height="15" rx="2"/><path d="M15.500 25h18M15.500 30h18M22 20v15"/>',
  slides: '<rect x="15" y="19.500" width="19" height="12" rx="2"/><path d="M24.500 31.500V36M20 36h9"/>',
  mark: '<path d="M19 19h11v16l-5.500-4.200L19 35z"/>',
  code: '<path d="m19.500 22-5 5.500 5 5.500M29.500 22l5 5.500-5 5.500M26.500 20.500l-4 14"/>',
  braces: '<path d="M21 20c-3 0-3 1.800-3 4s-.3 3-2.800 3.500c2.500.5 2.800 1.300 2.800 3.500s0 4 3 4M28 20c3 0 3 1.800 3 4s.3 3 2.800 3.500c-2.500.5-2.800 1.300-2.800 3.500s0 4-3 4"/>',
  web: '<circle cx="24.500" cy="27.500" r="8.200"/><path d="M16.500 27.500h16M24.500 19.300c-4.800 5-4.800 11.400 0 16.400 4.800-5 4.800-11.400 0-16.400z"/>',
  drop: '<path d="M24.500 18.500c4 5 6.200 7.700 6.200 10.800a6.200 6.200 0 0 1-12.400 0c0-3.100 2.200-5.800 6.200-10.800z"/>',
  down: '<path d="M14.500 33V22l5 6 5-6v11M32 22v10.500M28.500 29.500l3.500 3.500 3.500-3.500"/>',
  term: '<path d="m16 22 5.500 5.500L16 33M25.500 34h8"/>',
  knobs: '<path d="M16 22.500h17M16 32.500h17"/><circle class="s" cx="21" cy="22.500" r="2.800"/><circle class="s" cx="28" cy="32.500" r="2.800"/>',
  photo: '<path d="m13.500 35.500 7-8.500 4.800 5.500 3-3.300 6.200 6.300"/><circle class="s" cx="30" cy="21.500" r="2.400"/>',
  play: '<path class="s" d="M19.500 20.500v14l12-7z"/>',
  sound: '<path d="M15.500 25.500v4M20 21.500v12M24.500 24v7M29 19v17M33.500 25v5"/>',
  letters: '<path d="m14 34.500 5.500-14 5.500 14M16 30h7M35 34.500v-8.500M35 30.300a4 4.200 0 1 1-8 0 4 4.200 0 1 1 8 0z"/>',
  key: '<circle cx="20" cy="27.500" r="4.200"/><path d="M24.200 27.500h10v4M30 27.500v3"/>',
  book: '<path d="M24.500 22c-3-2-6-2.300-9-2v13c3-.3 6 0 9 2 3-2 6-2.300 9-2V20c-3-.3-6 0-9 2zM24.500 22v13"/>',
  mail: '<rect x="15" y="20.500" width="19" height="14" rx="2"/><path d="m15.500 22.500 9 6.500 9-6.500"/>',
  date: '<rect x="15.500" y="20.500" width="18" height="14.500" rx="2"/><path d="M15.500 26h18M20.500 18v4M28.500 18v4"/>',
  cube: '<path d="m24.500 18 8.200 4.700v9.600L24.500 37l-8.200-4.700v-9.600zM16.500 22.800l8 4.700 8-4.700M24.500 27.500V37"/>',
  fetch: '<path d="M24.500 19v11.500M19.500 26l5 5 5-5M16.500 36h16"/>',
  curve: '<path d="M17 33.500c.5-8 6-13 15-13.500"/><rect class="s" x="14.500" y="31.500" width="5" height="5" rx="1"/><rect class="s" x="29.500" y="17.500" width="5" height="5" rx="1"/>',
  words: '<rect x="14.500" y="20.500" width="20" height="13.500" rx="2.500"/><path d="M18.500 29.800h5M27 29.800h3.500"/>',
  disk: '<ellipse cx="24.500" cy="21" rx="7.500" ry="3"/><path d="M17 21v12.500c0 1.700 3.300 3 7.500 3s7.500-1.300 7.500-3V21M17 27.200c0 1.700 3.300 3 7.500 3s7.500-1.300 7.500-3"/>',
  people: '<circle cx="24.500" cy="23.500" r="3.600"/><path d="M17.500 35.500c.5-4 3-6 7-6s6.500 2 7 6"/>',
};
type Sign = keyof typeof SIGN;
type Shape = "page" | "parcel" | "disc" | "app" | "setup" | "link";
type Kind = [hue: string, sign: Sign, shape?: Shape];

const KIND: Record<string, Kind> = {};
const add = (names: string, ...k: Kind) => names.split(" ").forEach((n) => (KIND[n] = k));
add("txt log rtf nfo", "ink", "lines");
add("doc docx docm odt pages dot dotx", "slate", "lines");
add("xls xlsx xlsm xlsb ods csv tsv numbers", "moss", "grid");
add("ppt pptx pptm pps ppsx odp key", "clay", "slides");
add("pdf xps oxps", "brick", "mark");
add("md markdown mdown mdx rst", "ink", "down");
add("epub mobi azw azw3 fb2 cbz cbr", "plum", "book");
add("html htm xhtml mhtml webmanifest", "clay", "web");
add("css scss sass less styl", "slate", "drop");
add("js mjs cjs jsx", "ochre", "code");
add("ts mts cts tsx", "slate", "code");
add("vue svelte astro php rb pl lua r jl dart ex exs erl hs ml clj scala groovy vb vbs fs", "plum", "code");
add("py pyw ipynb", "moss", "code");
add("rs c h cpp hpp cc cs java kt kts swift m mm go zig asm s wat", "teal", "code");
add("json jsonc json5 xml yaml yml toml proto graphql gql plist resx xaml csproj sln lock", "ochre", "braces");
add("ini cfg conf config env properties reg inf editorconfig gitignore gitattributes npmrc sys dll drv ocx cpl", "ink", "knobs");
add("bat cmd ps1 psm1 sh bash zsh fish", "ink", "term");
add("sql db sqlite sqlite3 mdb accdb dbf bak parquet", "teal", "disk");
add("jpg jpeg jfif png gif webp bmp heic heif avif tif tiff ico cur psd psb raw dng cr2 cr3 nef arw orf rw2 xcf tga dds hdr exr", "teal", "photo");
add("svg ai eps cdr fig sketch xd indd afdesign afphoto", "plum", "curve");
add("mp4 mkv mov avi webm wmv m4v mpg mpeg m2ts vob flv 3gp ogv", "plum", "play");
add("mp3 wav flac m4a aac ogg opus wma aiff aif mid midi amr", "brick", "sound");
add("ttf otf woff woff2 ttc fon eot", "ink", "letters");
add("srt vtt ass ssa sub", "ink", "words");
add("eml msg pst ost mbox", "slate", "mail");
add("ics", "brick", "date");
add("vcf contact", "moss", "people");
add("pem crt cer pfx p12 pub asc gpg sig kdbx", "ochre", "key");
add("obj stl fbx blend glb gltf step stp dwg dxf skp 3mf ply max", "clay", "cube");
add("crdownload part partial download torrent tmp", "ink", "fetch");
add("zip 7z rar tar gz tgz xz bz2 cab jar apk war zst lz4 lzma z", "clay", "none", "parcel");
add("iso img vhd vhdx vmdk dmg bin cue nrg wim", "ink", "none", "disc");
add("exe com scr appx msix app", "teal", "none", "app");
add("msi msu msp msixbundle appxbundle", "teal", "none", "setup");
add("lnk url website appref-ms", "slate", "none", "link");

const PAGE = '<path class="p" d="M14 3h13.800a4 4 0 0 1 2.800 1.200l8.200 8.200a4 4 0 0 1 1.200 2.800V40a5 5 0 0 1-5 5H14a5 5 0 0 1-5-5V8a5 5 0 0 1 5-5z"/><path class="f" d="M29 3.400a4 4 0 0 1 1.600.8l8.200 8.200a4 4 0 0 1 1 2.100h-7.300A3.500 3.500 0 0 1 29 11z"/>';
const SHAPE: Record<Exclude<Shape, "page">, string> = {
  parcel: '<path class="p" d="M6 18h36v21a6 6 0 0 1-6 6H12a6 6 0 0 1-6-6z"/><path class="p" d="M8 4h32a4 4 0 0 1 4 4v7a3 3 0 0 1-3 3H7a3 3 0 0 1-3-3V8a4 4 0 0 1 4-4z"/><path class="f" d="M4 15.500V15a3 3 0 0 0 3 3h34a3 3 0 0 0 3-3v2.500H4z"/><path class="g" d="M24 4v3M24 10.500v3M24 17v3"/><rect class="s" x="20" y="22" width="8" height="10" rx="2.500"/>',
  disc: '<circle class="p" cx="24" cy="24" r="21"/><path class="f" d="M24 3a21 21 0 0 1 18.200 10.500L30.500 20.200A7.500 7.500 0 0 0 24 16.500z"/><circle class="s" cx="24" cy="24" r="6.500"/><circle class="p" cx="24" cy="24" r="2.500"/>',
  app: '<rect class="p" x="4" y="4" width="40" height="40" rx="12"/><path class="g" d="M17.500 30.500l13-13M20 17h11v11"/>',
  setup: '<rect class="p" x="4" y="4" width="40" height="40" rx="12"/><path class="g" d="M24 13.500V28M17.500 22l6.500 6.500 6.500-6.500M15 35h18"/>',
  link: '<rect class="p" x="4" y="4" width="40" height="40" rx="12"/><path class="g" d="M21 27.500l6.500-6.500M22.500 17l2-2a6 6 0 0 1 8.500 8.500l-2 2M25.500 31l-2 2a6 6 0 0 1-8.500-8.500l2-2"/>',
};

/** An icon for this name. Large ones also carry the ending. */
export function fileIcon(name: string, px: number, film = false): string {
  const e = ext(name);
  const [hue, sign, shape = "page"]: Kind = film ? ["plum", "play"] : (KIND[e] ?? ["ink", "none"]);
  const label = px >= 48 && e && e.length <= 5 && /^[a-z0-9]+$/.test(e) && (shape === "page" || shape === "parcel");
  const body = shape === "page" ? PAGE + `<g class="g"${label ? ' transform="translate(0 -5)"' : ""}>${SIGN[sign]}</g>` : SHAPE[shape];
  return `<svg class="kind ${hue}" viewBox="0 0 48 48" aria-hidden="true">${body}${label ? `<text class="t" x="${shape === "page" ? 24.5 : 24}" y="41">${e.toUpperCase()}</text>` : ""}</svg>`;
}

const BADGE: Record<string, string> = {
  desktop: '<rect x="16" y="18" width="16" height="10" rx="1.500"/><path d="M20.500 32h7"/>',
  downloads: '<path d="M24 17.500V28M19.500 24l4.500 4.500 4.500-4.500M18 32h12"/>',
  documents: '<path d="M17 19.500h14M17 25h14M17 30.500h8"/>',
  pictures: '<path d="m15.500 31.500 6-7 4 4.500 2.500-2.500 4.500 5"/><circle class="s" cx="29.500" cy="20" r="1.900"/>',
  music: '<path d="M17 23v4M21 19.500v11M25 22v6M29 18v14M33 23.500v3.500"/>',
  videos: '<path class="s" d="M20 18.500v13l11-6.500z"/>',
  code: '<path d="m20 19.500-5 5.500 5 5.500M28 19.500l5 5.500-5 5.500"/>',
};
const CODE = /^(src|source|node_modules|\.git|\.github|\.vscode|target|dist|build|packages)$/i;
export function folderIcon(name: string, badge = ""): string {
  const b = BADGE[badge] ?? (CODE.test(name) ? BADGE.code : "");
  return `<svg class="folder" viewBox="0 0 48 40" aria-hidden="true"><path class="b" d="M3 8a5 5 0 0 1 5-5h9.500a5 5 0 0 1 3.600 1.500L24 7.500h16a5 5 0 0 1 5 5V20H3z"/><path d="M3 15.500A3.500 3.500 0 0 1 6.500 12h35a3.500 3.500 0 0 1 3.500 3.500V32a5 5 0 0 1-5 5H8a5 5 0 0 1-5-5z"/>${b ? `<g class="g">${b}</g>` : ""}</svg>`;
}
