import { readdirSync, readFileSync } from "node:fs";
import { defineConfig, type Plugin } from "vite";

/** Fonts, letter tables and decoders that some PDFs need. Also keeps the
 *  library's styles off Glide's own dialogs. */
const pdf: Plugin = {
  name: "pdf",
  transform: (code, id) => (id.includes("pdf_viewer.css") ? code.replace(/\.(dialog|sidebar|toggle-button)\b/g, ".pdfjs-$1") : undefined),
  generateBundle() {
    const from = "node_modules/pdfjs-dist/";
    for (const dir of ["cmaps", "standard_fonts", "wasm", "iccs"])
      for (const f of readdirSync(from + dir)) if (!/quickjs|nowasm/i.test(f)) this.emitFile({ type: "asset", fileName: `pdf/${dir}/${f}`, source: readFileSync(`${from}${dir}/${f}`) });
  },
};
/** What reads Urdu in pictures. */
export const ocr: Plugin = {
  name: "ocr",
  generateBundle() {
    for (const [n, f] of Object.entries(READER)) this.emitFile({ type: "asset", fileName: `ocr/${n}`, source: readFileSync(f) });
  },
  configureServer(server) {
    server.middlewares.use("/ocr", (req, res, next) => {
      const f = READER[req.url!.slice(1).split("?")[0]];
      if (!f) return next();
      res.setHeader("Content-Type", f.endsWith(".js") ? "text/javascript" : "application/octet-stream");
      res.end(readFileSync(f));
    });
  },
};
const READER: Record<string, string> = { "worker.js": "node_modules/tesseract.js/dist/worker.min.js", "core.js": "node_modules/tesseract.js-core/tesseract-core-simd-lstm.wasm.js", "urd.traineddata": "ocr/urd.traineddata" };
export default defineConfig({
  clearScreen: false,
  plugins: [pdf, ocr],
  server: { port: 1427, strictPort: true, watch: { ignored: ["**/src-tauri/**", "**/engine/**", "**/target/**"] } },
  build: { cssTarget: "chrome130", target: "edge120", rollupOptions: { input: ["index.html", "files.html", "viewer.html", "clips.html", "bar.html", "tray.html"] } },
});
