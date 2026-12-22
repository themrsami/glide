// Answers what Glide's page asks its Rust side, with files that don't exist.
(() => {
  const q = new URLSearchParams(location.search);
  const me = "C:\\Users\\Alex", day = 864e5, today = Date.now();
  const n = (list, dir) => list.map(([name, size, age]) => ({ path: `${dir}\\${name}`, name, size: size ?? 0, time: today - (age ?? 3) * day - name.length * 37e5, flags: size == null ? 1 : 0 }));
  const photo = ["Aurora ridge", "Blue hour", "Coast road", "Dunes at noon", "Early frost", "First light", "Glacier lake", "Harbour fog", "Island ferry", "Juniper hill", "Kestrel valley", "Last snow", "Morning tide", "North ridge", "Open water", "Pine shadows", "Quiet bay", "River bend"];
  const tree = {
    [me]: n([["Desktop"], ["Documents"], ["Downloads"], ["Music"], ["Pictures"], ["Projects"], ["Videos"]], me),
    [`${me}\\Pictures`]: n([["Iceland"], ["Family"], ["Screenshots"]], `${me}\\Pictures`),
    [`${me}\\Pictures\\Iceland`]: n(photo.map((p, i) => [`${p}.jpg`, 3.1e6 + i * 417e3, 30 + i / 3]), `${me}\\Pictures\\Iceland`),
    [`${me}\\Documents`]: n([["Contracts"], ["Invoices", null, 1], ["Recipes", null, 20], ["Budget 2027.xlsx", 88400, 0.2], ["Cover letter.docx", 31200, 6], ["Garden plan.pdf", 2.4e6, 12], ["House insurance.pdf", 812e3, 41], ["Lecture notes.md", 18200, 1.4], ["Pitch deck.pptx", 9.6e6, 2], ["Reading list.txt", 1900, 9], ["Travel checklist.docx", 24800, 15], ["Workshop agenda.pdf", 356e3, 4]], `${me}\\Documents`),
    [`${me}\\Projects\\weather-app`]: n([[".github"], ["public"], ["src", null, 0.1], ["tests"], [".gitignore", 120, 60], ["index.html", 1400, 12], ["LICENSE", 1080, 60], ["package.json", 1720, 0.4], ["README.md", 5300, 0.6], ["tsconfig.json", 640, 31], ["vite.config.ts", 910, 8]], `${me}\\Projects\\weather-app`),
    [`${me}\\Downloads`]: n([["Fonts"], ["Concert tickets.pdf", 210e3, 0.3], ["drone-footage.mp4", 1.92e9, 1], ["holiday-photos.zip", 846e6, 2], ["Invoice 1042.pdf", 98e3, 3], ["podcast-episode.mp3", 61e6, 5], ["Setup guide.docx", 44e3, 8], ["wallpaper.png", 7.2e6, 9]], `${me}\\Downloads`),
  };
  const every = Object.values(tree).flat();
  const cols = (l) => ({ paths: l.map((x) => x.path), sizes: l.map((x) => x.size), times: l.map((x) => x.time), flags: l.map((x) => x.flags) });
  const place = (name, icon) => ({ name, path: `${me}\\${name}`, icon });
  const settings = { isDefault: true, openFolders: true, taskbar: null, theme: q.get("theme") ?? "light", accent: q.get("accent") ?? "petrol", viewer: true, policy: "ask", verify: false, autoClose: true, clipboard: true, winV: false, photoWords: true, history: true, historyIn: null, dock: true };
  const answers = {
    load: () => [{ jobs: [], autoShown: false }, settings],
    places: () => [[place("Desktop", "desktop"), place("Downloads", "downloads"), place("Documents", "documents"), place("Pictures", "pictures"), place("Music", "music"), place("Videos", "videos"), { name: "Home", path: me, icon: "home" }], [{ name: "Windows (C:)", path: "C:\\", total: 1e12, free: 412e9, removable: false }, { name: "Media (D:)", path: "D:\\", total: 2e12, free: 1.31e12, removable: false }]],
    list: ({ path }) => { const l = tree[path] ?? []; return { path, names: l.map((x) => x.name), sizes: l.map((x) => x.size), times: l.map((x) => x.time), flags: l.map((x) => x.flags), writable: true }; },
    folder_sizes: ({ paths }) => paths.map((p) => [(p.length * 7919 % 97) * (p.includes("Projects") ? 9e3 : 4e6) + 24e3, 120]),
    recent: () => cols(every.filter((x) => x.size).sort((a, b) => b.time - a.time).slice(0, 6)),
    search: ({ query }) => { const w = query.toLowerCase().split(" "); const l = every.filter((x) => w.every((y) => x.name.toLowerCase().includes(y))); return { ...cols(l), total: l.length, micros: 4200, indexing: false, indexed: 0 }; },
    disk_map: () => {
      const b = (name, gb, parts = []) => ({ name, size: gb * 1e9, files: Math.round(gb * 640) + 1, dir: true, parts });
      return [b("Videos", 142, [b("Drone", 81), b("Birthdays", 38), b("Screen recordings", 23)]), b("Pictures", 96, [b("Iceland", 44), b("Family", 37), b("Screenshots", 15)]), b("Projects", 58, [b("weather-app", 31), b("game-jam", 18), b("website", 9)]), b("Music", 34, [b("Albums", 25), b("Podcasts", 9)]), b("Downloads", 27, [b("Fonts", 9)]), b("Documents", 12, [b("Contracts", 5), b("Invoices", 4)]), b("Desktop", 5)];
    },
    ai_state: () => ({ providers: [{ id: "deepseek", name: "DeepSeek", kind: "openai", base: "", models: ["deepseek-chat"], hint: "saved" }], provider: "deepseek", model: "deepseek-chat", picked: true, outside: false }),
    photo_words: () => [], tags: () => [], present: ({ paths }) => paths.map(() => true), unfinished: () => [], ssh_hosts: () => [], menu_open: () => [], take_open: () => [], take_reveal: () => [], clip_read: () => null, clip_seq: () => 1,
  };
  // ?press=ctrl-k presses keys once the page is ready.
  addEventListener("load", () => setTimeout(() => (q.get("press") ?? "").split(",").filter(Boolean).forEach((k) => {
    const held = k.split("-"), key = held.pop();
    document.body.dispatchEvent(new KeyboardEvent("keydown", { key, ctrlKey: held.includes("ctrl"), altKey: held.includes("alt"), shiftKey: held.includes("shift"), bubbles: true }));
  }), 1200));
  let id = 1;
  window.__TAURI_INTERNALS__ = { metadata: { currentWindow: { label: "files" }, currentWebview: { label: "files", windowLabel: "files" } }, transformCallback: () => id++, unregisterCallback: () => {}, convertFileSrc: (p) => `/thumb?p=${encodeURIComponent(p)}`, invoke: async (c, a) => answers[c]?.(a ?? {}) ?? null };
  window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
  const view = (grid, tile = 188) => ({ grid, tile, sort: "name", down: false, group: "" });
  const pics = `${me}\\Pictures\\Iceland`, docs = `${me}\\Documents`, app = `${me}\\Projects\\weather-app`, down = `${me}\\Downloads`;
  const tabs = { home: [["glide:home"], [pics]], map: [[`glide:map|${me}`], [docs]], photos: [[docs], [pics], [app]], split: [[docs, down], [pics]], list: [[docs], [pics], [app]], code: [[app], [docs]] }[q.get("scene") ?? "photos"];
  localStorage.setItem("files", JSON.stringify({ tabs, tab: q.get("scene") === "photos" ? 1 : 0, held: 0, views: { [pics.toLowerCase()]: view(true) }, pins: [app, pics] }));
})();