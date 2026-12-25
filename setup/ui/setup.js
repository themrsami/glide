// Outside the installer (a browser, for looking at the page) nothing is changed on the PC.
const asked = new URLSearchParams(location.search);
let onStep = () => {};
const wait = (ms) => new Promise((ok) => setTimeout(ok, ms));
const pretend = {
  info: async () => ({ removes: asked.has("remove"), version: "0.17.1", old: asked.get("old"), dir: "C:\\Users\\You\\AppData\\Local\\Glide", standard: true, size: 27e6 }),
  folders: async () => ["Documents", "Games", "Pictures", "Programs", "Projects", "Tools", "Videos", "Work"].map((n) => [n, `D:\\${n}`]),
  run: async () => { for (let i = 1; i <= 20; i++) await wait(70), onStep({ text: "Copying files", part: i / 20 }); },
};
const T = window.__TAURI__;
const invoke = T ? T.core.invoke : (c) => (pretend[c] ?? pretend.run)();
T?.event.listen("step", (e) => onStep(e.payload));
const win = T?.window.getCurrentWindow();

function h(tag, props = {}, ...inside) {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...inside);
  return e;
}
const main = document.querySelector("main");
const show = (...parts) => main.replaceChildren(h("div", { className: "page" }, ...parts));
const top = h("nav", {}, h("button", { className: "min", ariaLabel: "Minimize", onclick: () => win?.minimize() }), h("button", { className: "close", ariaLabel: "Close", onclick: () => busy || win?.close() }));
document.body.append(top);
addEventListener("contextmenu", (e) => e.preventDefault());
let busy = false;

const i = await invoke("info");
document.title = i.removes ? "Remove Glide" : "Glide Setup";
const logo = h("img", { src: "icon.svg", alt: "", draggable: false });
document.querySelector("aside").append(h("i", { className: "trail" }), h("i", { className: "trail two" }), logo, h("b", {}, "Glide"), h("span", {}, `Version ${i.version}`));

function toggle(name, note, on) {
  const box = h("input", { type: "checkbox", checked: on });
  box.setAttribute("role", "switch");
  return [h("label", { className: "option" }, h("span", {}, h("b", {}, name), h("small", {}, note)), box), box];
}
async function work(head, run, after) {
  busy = true;
  document.body.classList.add("busy");
  const bar = h("i"), text = h("small", {}, "Getting ready"), n = h("strong", {}, "0");
  show(h("h1", {}, head), h("div", { className: "count" }, n, "%"), h("div", { className: "bar" }, bar), text);
  onStep = (s) => {
    bar.style.scale = `${s.part} 1`;
    n.textContent = Math.round(s.part * 100);
    text.textContent = s.text;
  };
  try {
    await run();
    await wait(350);
    after();
  } catch (e) {
    show(h("h1", {}, "That did not work"), h("p", {}, String(e)), h("footer", {}, h("button", { className: "main", onclick: start }, "Try again")));
  }
  busy = false;
  document.body.classList.remove("busy");
}

/** Glide's own page for choosing a folder. */
function choose(from, done) {
  const up = h("button", { onclick: () => go(above(dir)) }, "Up"), at = h("span", { className: "path" }), list = h("div", { className: "folders" });
  const use = h("button", { className: "main", onclick: () => done(dir) }, "Choose");
  let dir = null;
  // Above a drive comes the list of drives.
  const above = (d) => {
    const p = d.replace(/[\\/]+$/, "").replace(/[\\/]?[^\\/]*$/, "");
    return !p || /^\\+$/.test(p) ? null : /^[a-z]:$/i.test(p) ? `${p}\\` : p;
  };
  const go = async (d) => {
    const all = await invoke("folders", { dir: d }).catch(() => []);
    dir = d;
    at.textContent = d ?? "This PC";
    up.disabled = use.disabled = !d;
    list.replaceChildren(...all.map(([name, path]) => h("button", { onclick: () => go(path) }, name)));
    if (!all.length) list.append(h("small", {}, "No folders in here. You can still choose this one."));
    list.scrollTop = 0;
  };
  show(h("h1", {}, "Where should Glide go?"), h("div", { className: "where" }, at, up), list, h("footer", {}, h("button", { onclick: () => done(null) }, "Back"), use));
  go(from);
}
function install() {
  let dir = i.dir;
  const path = h("span", { className: "path" }, dir);
  const pick = h("button", { onclick: () => choose(dir.replace(/[\\/][^\\/]*[\\/]?$/, "").replace(/^[a-z]:$/i, "$&\\"), (d) => {
    if (d) path.textContent = dir = /[\\/]glide[\\/]?$/i.test(d) ? d : `${d.replace(/[\\/]$/, "")}\\Glide`;
    home();
  }) }, "Change");
  const [a, standard] = toggle("Open folders in Glide", "From the taskbar, Win+E and other programs", i.standard);
  const [b, desktop] = toggle("Desktop shortcut", "The Start menu gets one either way", !i.old);
  const go = () => work(i.old ? "Updating Glide" : "Installing Glide", () => invoke("install", { dir, desktop: desktop.checked, standard: standard.checked }), () =>
    show(h("i", { className: "tick" }), h("h1", {}, "Glide is ready"), h("p", {}, "Press Ctrl+K in Glide to find every action."), h("footer", {}, h("button", { onclick: () => win?.close() }, "Close"), h("button", { className: "main", onclick: () => invoke("launch", { dir }) }, "Open Glide"))));
  const home = () => show(h("h1", {}, i.old ? "Update Glide" : "A faster home for your files"), h("p", {}, i.old ? `Version ${i.old} is installed. Your settings and tabs stay.` : "No administrator rights needed. It takes a few seconds."), a, b, h("div", { className: "where" }, path, pick), h("footer", {}, h("small", {}, `${Math.round(i.size / 1e6)} MB, free and open source`), h("button", { className: "main", onclick: go }, i.old ? "Update" : "Install")));
  home();
}
function remove() {
  const [a, data] = toggle("Delete my Glide data too", "Settings, tags, clipboard history and the earlier versions of files that Glide kept", false);
  show(h("h1", {}, "Remove Glide?"), h("p", {}, "Folders open in File Explorer again. Your own files are not touched."), a, h("footer", {}, h("button", { onclick: () => win?.close() }, "Keep Glide"), h("button", { className: "main danger", onclick: () => work("Removing Glide", () => invoke("uninstall", { data: data.checked }), () => show(h("i", { className: "tick" }), h("h1", {}, "Glide is gone"), h("p", {}, "Thank you for trying it."), h("footer", {}, h("button", { className: "main", onclick: () => win?.close() }, "Close")))) }, "Remove")));
}
const start = () => (i.removes ? remove() : install());
start();