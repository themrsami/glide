/** Sharing with a phone: the QR code, what is going on, and a small sign while it runs. */
import { invoke } from "@tauri-apps/api/core";
import { base, button, el, files, num, size, toast } from "./jobs";

interface Opened { urls: [name: string, url: string][]; codes: string[][]; folder: string; items: number }
interface Doing { devices: string[]; got: number; got_files: number; sent: number; sent_files: number; last: string; trouble: string }

let timer = 0;
let chip: HTMLElement | null = null;
let veil: HTMLElement | null = null;
let told = "";

function code(rows: string[]) {
  const n = rows.length;
  // Neighbouring dark squares are drawn as one, so no hairlines appear between them.
  const d = rows.map((r, y) => [...r.matchAll(/1+/g)].map((m) => `M${m.index} ${y}h${m[0].length}v1h-${m[0].length}z`).join("")).join("");
  return `<svg viewBox="-3 -3 ${n + 6} ${n + 6}" role="img" aria-label="QR code" shape-rendering="crispEdges"><rect x="-3" y="-3" width="${n + 6}" height="${n + 6}" rx="1.600" fill="#fff" shape-rendering="auto"/><path d="${d}" fill="#152022"/></svg>`;
}

/** A window opened while sharing goes on shows the sign too. */
export const resume = async () => {
  const o = await invoke<Opened | null>("share_open");
  if (o) watch(), small(o);
};

export async function share(paths: string[], dir: string) {
  try {
    open(await invoke<Opened>("share_start", { paths, dir }));
  } catch (e) {
    toast(String(e));
  }
}

const stop = async () => {
  clearInterval(timer);
  veil?.remove();
  chip?.remove();
  veil = chip = null;
  await invoke("share_stop");
};

function open(o: Opened) {
  veil?.remove();
  veil = el("div", "veil");
  const box = el("div", "dialog share");
  box.setAttribute("role", "dialog");
  box.setAttribute("aria-modal", "true");
  const pic = el("div", "share-code");
  const link = button("", "link", async () => (await navigator.clipboard.writeText(link.textContent!), toast("Address copied")));
  link.title = "Copy";
  const nets = el("div", "seg");
  const pick = (k: number) => {
    pic.innerHTML = code(o.codes[k]);
    link.textContent = o.urls[k][1];
    [...nets.children].forEach((b, i) => b.setAttribute("aria-checked", String(i === k)));
  };
  nets.append(...o.urls.slice(0, 3).map(([name], k) => button(name, "", () => pick(k))));
  nets.hidden = o.urls.length < 2;
  pick(0);
  const side = el("div", "share-side");
  const state = el("div", "share-state");
  const steps = el("ol");
  steps.append(
    el("li", "", "Put the phone and this PC in the same Wi-Fi, or join the phone's hotspot. No internet is needed."),
    el("li", "", "Point the phone's camera at the code and open the link."),
    el("li", "", o.items ? `Save ${o.items === 1 ? "the item" : `the ${num.format(o.items)} items`} on the phone, or send files back.` : "Choose photos, files or a folder on the phone."),
  );
  side.append(steps, state);
  const mid = el("div", "share-mid");
  const left = el("div", "share-left");
  left.append(pic, nets, link);
  mid.append(left, side);
  const row = el("div", "row");
  const hide = () => (veil?.remove(), (veil = null), small(o));
  row.append(el("p", "push", `Files from the phone go to ${base(o.folder)}`), button("Stop sharing", "btn", stop), button("Hide", "btn primary", hide));
  box.append(el("h2", "", o.items ? "Share with a phone" : "Receive from a phone"), mid, row);
  veil.append(box);
  veil.onkeydown = (e) => void (e.stopPropagation(), e.key === "Escape" && hide());
  document.body.append(veil);
  chip?.remove();
  chip = null;
  (row.lastElementChild as HTMLElement).focus();

  watch(state);
}
function watch(state?: HTMLElement) {
  clearInterval(timer);
  const marks: [number, number][] = [];
  const begun = performance.now();
  told = "";
  const look = async () => {
    const d = await invoke<Doing | null>("share_state");
    if (!d) return void stop();
    if (chip) chip.hidden = false;
    const now = performance.now();
    marks.push([now, d.got + d.sent]);
    while (marks.length > 2 && now - marks[0][0] > 3000) marks.shift();
    const speed = (marks.at(-1)![1] - marks[0][1]) / Math.max(0.3, (now - marks[0][0]) / 1000);
    const busy = speed > 2000;
    const lines = [
      d.devices.length ? `${d.devices.join(", ")} connected` : "Waiting for the phone",
      !d.devices.length && performance.now() - begun > 12000 ? "If the page doesn't open, allow Glide when Windows asks about the firewall, and check that both are in the same Wi-Fi." : "",
      d.got_files || d.got ? `${files(d.got_files)} received, ${size(d.got)}` : "",
      d.sent_files || d.sent ? `${files(d.sent_files)} sent, ${size(d.sent)}` : "",
      busy ? `${size(speed)}/s` : "",
    ].filter(Boolean);
    state?.replaceChildren(...lines.map((t, k) => el("div", k ? "dim" : "strong", t)), ...(busy && d.last ? [el("div", "dim cut", d.last)] : []));
    state?.classList.toggle("live", !!d.devices.length);
    if (chip) chip.firstElementChild!.textContent = busy ? `Phone, ${size(speed)}/s` : d.got_files ? `Phone, ${files(d.got_files)} received` : "Sharing with a phone";
    if (d.trouble && d.trouble !== told) toast((told = d.trouble));
  };
  look();
  timer = setInterval(look, 400);
}
function small(o: Opened) {
  chip?.remove();
  chip = el("div", "share-chip");
  const b = button("Sharing with a phone", "", () => open(o));
  const x = button("", "icon", stop);
  x.innerHTML = '<svg viewBox="0 0 16 16"><path d="m4 4 8 8M12 4l-8 8"/></svg>';
  x.title = "Stop sharing";
  x.setAttribute("aria-label", "Stop sharing");
  chip.append(b, x);
  document.body.append(chip);
}
