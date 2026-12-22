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
export default defineConfig({
  clearScreen: false,
  plugins: [pdf],
  server: { port: 1427, strictPort: true, watch: { ignored: ["**/src-tauri/**", "**/engine/**", "**/target/**"] } },
  build: { cssTarget: "chrome130", target: "edge120", rollupOptions: { input: ["index.html", "files.html", "viewer.html", "clips.html", "bar.html"] } },
});
