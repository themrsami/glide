// Glide's own page with made-up files, for screenshots and for working on the UI in a browser:
//   pnpm exec vite --config docs/demo/vite.config.ts   then open /files.html?scene=photos
import { readFileSync } from "node:fs";
import { defineConfig, type Plugin } from "vite";
import { ocr } from "../../vite.config";

const tag = (n: string, a: string, inner = "") => `\x3c${n} ${a}>${inner}\x3c/${n}>`;
/** A landscape drawn from the file's name, in place of a photo. */
function scenery(name: string) {
  let s = 7;
  for (const c of name) s = (s * 31 + c.charCodeAt(0)) >>> 0;
  const r = () => ((s = (s * 1664525 + 1013904223) >>> 0), s / 2 ** 32);
  for (let i = 0; i < 5; i++) r();
  const skies = [["#f7c59f", "#e8836b"], ["#cfe8ef", "#6fa8c7"], ["#fbe3b5", "#e7a15f"], ["#d9d3ee", "#8a7fb8"], ["#cdeee0", "#5fae9b"], ["#2c3e63", "#111a30"]];
  const [low, high] = skies[Math.floor(r() * skies.length)];
  const hue = [165, 195, 215, 150, 260, 25][Math.floor(r() * 6)];
  let out = tag("defs", "", tag("linearGradient", 'id="s" x2="0" y2="1"', tag("stop", `stop-color="${high}"`) + tag("stop", `offset="1" stop-color="${low}"`))) + tag("rect", 'width="600" height="400" fill="url(#s)"') + tag("circle", `cx="${90 + r() * 420}" cy="${70 + r() * 110}" r="${22 + r() * 26}" fill="#fff6dc" opacity=".92"`);
  for (let k = 0; k < 4; k++) {
    const [y, a, w, p] = [190 + k * 52, 46 - k * 7, 0.008 + r() * 0.012, r() * 7];
    let d = "M0 400";
    for (let x = 0; x <= 600; x += 12) d += `L${x} ${(y + Math.sin(x * w + p) * a + Math.sin(x * w * 2.7 + p * 2) * a * 0.35).toFixed(1)}`;
    out += tag("path", `d="${d}L600 400z" fill="hsl(${hue + k * 5} ${26 + k * 5}% ${58 - k * 13}%)"`);
  }
  return tag("svg", 'xmlns="http://www.w3.org/2000/svg" viewBox="0 0 600 400" width="600" height="400"', out);
}

const demo: Plugin = {
  name: "demo",
  transform: (code, id) => (id.includes("/src/view.ts") ? code.replace("http://thumb.localhost/", "/thumb") : undefined),
  transformIndexHtml: () => [{ tag: "script", children: readFileSync("docs/demo/backend.js", "utf8"), injectTo: "head-prepend" }],
  configureServer(server) {
    server.middlewares.use("/thumb", (req, res) => {
      const path = new URL(req.url!, "http://x").searchParams.get("p") ?? "";
      if (!/\.(jpe?g|png|heic|mp4|mov)$/i.test(path)) return void ((res.statusCode = 404), res.end());
      res.setHeader("Content-Type", "image/svg+xml");
      res.end(scenery(path.split("\\").pop()!));
    });
  },
};
export default defineConfig({ plugins: [demo, ocr], server: { port: 1460, strictPort: true, watch: { ignored: ["**/target/**"] } } });