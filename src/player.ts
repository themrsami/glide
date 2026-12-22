/** Glide's own player. The graphics card still does the decoding; everything
 *  you see and press is drawn here. Nothing plays until it is asked to. */
import { button, el, toast } from "./jobs";

export interface Player {
  root: HTMLElement;
  media: HTMLVideoElement;
  playing: () => boolean;
  /** Returns whether the key was used. */
  key: (e: KeyboardEvent) => boolean;
}
interface Options { src: string; film: boolean; art: string; spot: string; compact: boolean }

const I = {
  play: '<path class="solid" d="M5 3.200v9.600l8-4.800z"/>',
  pause: '<path class="solid" d="M4 3h3v10H4zM9 3h3v10H9z"/>',
  back: '<path d="M8 3.500a4.700 4.700 0 1 1-4.600 3.700M8 1.300 5.700 3.500 8 5.700"/>',
  fwd: '<path d="M8 3.500a4.700 4.700 0 1 0 4.600 3.700M8 1.300l2.300 2.200L8 5.700"/>',
  loud: '<path d="M2.500 6.200v3.600H5L8.200 12.500v-9L5 6.200zM10.500 6a2.800 2.800 0 0 1 0 4M12.300 4.200a5.400 5.400 0 0 1 0 7.600"/>',
  mute: '<path d="M2.500 6.200v3.600H5L8.200 12.500v-9L5 6.200zM10.800 6.300l3.400 3.400M14.200 6.300l-3.400 3.400"/>',
  loop: '<path d="M3 8V6.500a2 2 0 0 1 2-2h7M10 2.500l2 2-2 2M13 8v1.500a2 2 0 0 1-2 2H4M6 13.500l-2-2 2-2"/>',
  text: '<rect x="2" y="3.500" width="12" height="9" rx="1.800"/><path d="M4.500 9.700h3M9.500 9.700h2M4.500 7h2M8.500 7h3"/>',
  shot: '<rect x="2" y="4.500" width="12" height="8.500" rx="1.800"/><circle cx="8" cy="8.700" r="2.200"/><path d="m6 4.500.7-1.500h2.600l.7 1.500"/>',
  mini: '<rect x="2" y="3.500" width="12" height="9" rx="1.800"/><rect class="solid" x="8" y="8" width="4" height="2.800" rx=".6"/>',
  full: '<path d="M3 6V3h3M10 3h3v3M13 10v3h-3M6 13H3v-3"/>',
};
const svg = (d: string) => `<svg viewBox="0 0 16 16">${d}</svg>`;
const clock = (s: number) => {
  s = Math.floor(Number.isFinite(s) ? s : 0);
  const h = Math.floor(s / 3600);
  const m = Math.floor(s / 60) % 60;
  return `${h ? `${h}:${String(m).padStart(2, "0")}` : m}:${String(s % 60).padStart(2, "0")}`;
};
const SPEEDS = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 3];

/** Frees the decoder at once instead of when memory is next tidied. */
export function release(host: ParentNode) {
  for (const m of host.querySelectorAll<HTMLMediaElement>("video, audio")) {
    m.pause();
    m.removeAttribute("src");
    m.load();
  }
}

export function player(o: Options): Player {
  const root = el("div", `player${o.film ? "" : " sound"}${o.compact ? " compact" : ""}`);
  const v = document.createElement(o.film ? "video" : "audio") as HTMLVideoElement;
  v.crossOrigin = "anonymous"; // lets a frame be copied
  v.preload = "metadata";
  v.volume = Number(localStorage.getItem("volume") ?? 1);
  // The thumbnail covers the gap until the first frame is there.
  const art = new Image();
  art.className = "art";
  art.src = o.art;
  art.onerror = () => art.remove();
  v.addEventListener("loadeddata", () => o.film && art.remove());
  // Skipping through a list should not open every file on the way.
  const load = () => {
    if (!v.hasAttribute("src") && root.isConnected) v.src = o.src;
  };
  setTimeout(load, 140);

  const b = (label: string, icon: string, run: () => unknown, cls = "") => {
    const x = button("", `pb ${cls}`, run);
    x.innerHTML = svg(icon);
    x.title = label;
    x.setAttribute("aria-label", label);
    x.tabIndex = -1;
    return x;
  };
  let raf = 0;
  let timer = 0;
  const saved = Number(localStorage.getItem(o.spot));
  let started = false;
  const play = (from = saved) => {
    load();
    if (!started) {
      started = true;
      if (from > 5) {
        const go = () => from < v.duration - 5 && (v.currentTime = from);
        v.readyState ? go() : v.addEventListener("loadedmetadata", go, { once: true });
      }
    }
    v.play().catch(() => {});
  };
  const toggle = () => (v.paused ? play() : v.pause());
  const skip = (s: number) => (wake(), seek(v.currentTime + s));

  /* Seeking: one jump at a time, always ending on the latest position asked for. */
  let want: number | null = null;
  const seek = (t: number) => {
    want = Math.max(0, Math.min(v.duration || 0, t));
    started = true;
    if (!v.seeking) v.currentTime = want;
    draw();
  };
  v.addEventListener("seeked", () => {
    if (want !== null && Math.abs(want - v.currentTime) > 0.05) v.currentTime = want;
    else want = null;
    draw();
  });

  const centre = el("div", "centre");
  const big = b("Play (Space)", I.play, () => play(), "huge");
  centre.append(big);
  if (saved > 5 && !o.compact) {
    const row = el("div", "row");
    row.append(button(`Continue from ${clock(saved)}`, "pill", () => play()), button("Start over", "pill", () => play(0)));
    centre.append(row);
  }

  const bar = el("div", "bar2");
  const rail = el("div", "rail");
  rail.setAttribute("role", "slider");
  rail.setAttribute("aria-label", "Position");
  const [held, done, knob, tip] = [el("i", "held"), el("i", "done2"), el("i", "knob"), el("span", "tip2")];
  rail.append(held, done, knob, tip);
  const at = (e: PointerEvent) => {
    const r = rail.getBoundingClientRect();
    return Math.max(0, Math.min(1, (e.clientX - r.left) / r.width));
  };
  rail.onpointerdown = (e) => {
    if (e.button) return;
    e.stopPropagation();
    rail.setPointerCapture(e.pointerId);
    rail.classList.add("held2");
    seek(at(e) * v.duration);
  };
  rail.onpointermove = (e) => {
    const k = at(e);
    tip.textContent = clock(k * v.duration);
    tip.style.left = `${k * 100}%`;
    if (rail.hasPointerCapture(e.pointerId)) seek(k * v.duration);
  };
  rail.onpointerup = () => rail.classList.remove("held2");

  const go = b("Play or pause (Space)", I.play, toggle);
  const time = el("span", "time");
  const speaker = b("Mute (M)", I.loud, () => (v.muted = !v.muted));
  const vol = el("input", "vol") as HTMLInputElement;
  Object.assign(vol, { type: "range", min: "0", max: "1", step: "0.02", tabIndex: -1 });
  vol.setAttribute("aria-label", "Volume");
  vol.oninput = () => ((v.muted = false), (v.volume = Number(vol.value)));
  const louder = (d: number) => ((v.muted = false), (v.volume = Math.max(0, Math.min(1, v.volume + d))), wake());
  v.onvolumechange = () => {
    localStorage.setItem("volume", String(v.volume));
    const now = v.muted ? 0 : v.volume;
    vol.value = String(now);
    vol.style.setProperty("--v", `${now * 100}%`);
    speaker.innerHTML = svg(now ? I.loud : I.mute);
  };

  const pace = button("1×", "pb words2", () => speeds.toggleAttribute("hidden"));
  pace.title = "Speed ( [ and ] )";
  pace.tabIndex = -1;
  const speeds = el("div", "speeds");
  speeds.hidden = true;
  const setSpeed = (s: number) => {
    v.defaultPlaybackRate = v.playbackRate = s;
    pace.textContent = `${s}×`;
    [...speeds.children].forEach((c, k) => c.classList.toggle("on", SPEEDS[SPEEDS.length - 1 - k] === s));
    wake();
  };
  speeds.append(...[...SPEEDS].reverse().map((s) => button(s === 1 ? "Normal" : `${s}×`, "", () => (setSpeed(s), (speeds.hidden = true)))));
  const faster = (d: number) => setSpeed(SPEEDS[Math.max(0, Math.min(SPEEDS.length - 1, SPEEDS.indexOf(v.playbackRate) + d))]);
  setSpeed(1);

  const loop = b("Repeat (L)", I.loop, () => loop.classList.toggle("on", (v.loop = !v.loop)));
  const subs = b("Subtitles (C)", I.text, () => {
    const t = v.textTracks[0];
    if (t) subs.classList.toggle("on", (t.mode = t.mode === "showing" ? "hidden" : "showing") === "showing");
  });
  subs.hidden = true;
  v.textTracks.onaddtrack = () => ((subs.hidden = false), subs.classList.add("on"));
  const frame = async () => {
    const c = document.createElement("canvas");
    [c.width, c.height] = [v.videoWidth, v.videoHeight];
    c.getContext("2d")!.drawImage(v, 0, 0);
    const blob = await new Promise<Blob>((ok, no) => c.toBlob((x) => (x ? ok(x) : no())));
    await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
    toast("Frame copied");
  };
  const full = () => root.dispatchEvent(new CustomEvent("expand", { bubbles: true }));
  const row = el("div", "row");
  const film = o.film
    ? [b("Copy this frame", I.shot, () => frame().catch(() => toast("This frame can't be copied")), "extra"), b("Small floating window", I.mini, () => (document.pictureInPictureElement ? document.exitPictureInPicture() : v.requestPictureInPicture().catch(() => toast("Press play first"))), "extra"), b(o.compact ? "Open large" : "Full screen (F)", I.full, full)]
    : [];
  row.append(go, b("Back 10 seconds (J)", I.back, () => skip(-10), "extra"), b("Forward 10 seconds", I.fwd, () => skip(10), "extra"), time, el("span", "grow"), speaker, vol, pace, subs, loop, ...film);
  bar.append(rail, row, speeds);

  /* Drawing */
  const draw = () => {
    const t = want ?? v.currentTime;
    const k = v.duration ? t / v.duration : 0;
    done.style.width = knob.style.left = `${k * 100}%`;
    time.textContent = `${clock(t)} / ${clock(v.duration)}`;
    rail.setAttribute("aria-valuetext", clock(t));
    for (let i = 0; i < v.buffered.length; i++) if (v.buffered.start(i) <= t + 0.5 && v.buffered.end(i) >= t) held.style.width = `${(v.buffered.end(i) / v.duration) * 100}%`;
  };
  const tick = () => {
    if (!root.classList.contains("idle")) draw();
    raf = v.paused || !root.isConnected ? 0 : requestAnimationFrame(tick);
  };
  function wake() {
    root.classList.remove("idle");
    clearTimeout(timer);
    timer = setTimeout(() => !v.paused && speeds.hidden && o.film && !root.classList.contains("trimming") && root.classList.add("idle"), 2300);
  }
  let kept = 0;
  v.ontimeupdate = () => {
    if (v.duration > 120 && Math.abs(v.currentTime - kept) > 4) localStorage.setItem(o.spot, String((kept = v.currentTime)));
  };
  v.onended = () => localStorage.removeItem(o.spot);
  v.onplay = v.onpause = () => {
    root.classList.toggle("on", !v.paused);
    root.classList.add("begun");
    go.innerHTML = svg(v.paused ? I.play : I.pause);
    wake();
    if (!raf) raf = requestAnimationFrame(tick);
  };
  v.addEventListener("durationchange", draw);
  root.onpointermove = wake;
  root.onpointerleave = () => !v.paused && o.film && !root.classList.contains("trimming") && root.classList.add("idle");
  root.onclick = (e) => {
    if ((e.target as HTMLElement).closest("button, .bar2")) return;
    if (!speeds.hidden) speeds.hidden = true;
    else toggle();
  };
  root.ondblclick = (e) => (e.target as HTMLElement).closest("button, .bar2") || (o.film && full());
  root.addEventListener("wheel", (e) => louder(-Math.sign(e.deltaY) * 0.05), { passive: true });
  root.append(v, art, centre, bar);
  v.dispatchEvent(new Event("volumechange"));
  draw();

  return {
    root,
    media: v,
    playing: () => !v.paused && !v.ended,
    key: (e) => {
      if (e.ctrlKey || e.altKey) return false;
      const k = e.key.toLowerCase();
      if (k === " " || k === "k") toggle();
      else if (k === "arrowleft") skip(e.shiftKey ? -30 : -5);
      else if (k === "arrowright") skip(e.shiftKey ? 30 : 5);
      else if (k === "arrowup") louder(0.05);
      else if (k === "arrowdown") louder(-0.05);
      else if (k === "j") skip(-10);
      else if (k === "m") v.muted = !v.muted;
      else if (k === "l") loop.click();
      else if (k === "c") subs.click();
      else if (k === "home") seek(0);
      else if (k === "," || k === ".") v.pause(), skip(k === "." ? 1 / 30 : -1 / 30);
      else if (k === "[" || k === "]") faster(k === "]" ? 1 : -1);
      else return false;
      return true;
    },
  };
}
