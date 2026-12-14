import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import type { Plugin } from "vite";
import { defineConfig } from "vitest/config";

/** The folders of `pdfjs-dist` its worker reads from, and what Jerry ships of each. */
const PDFJS_DATA: Record<string, RegExp> = {
  // Character maps of Asian fonts a PDF names but doesn't carry.
  cmaps: /\.bcmap$|^LICENSE/,
  iccs: /\.icc$|^LICENSE/,
  // The two standard fonts Windows has no match for; the others come from Windows.
  standard_fonts: /^Foxit(Symbol|Dingbats)\.pfb$|^LICENSE_FOXIT$/,
  // JBIG2, JPEG 2000 and ICC. Without quickjs: scripts in a PDF never run.
  wasm: /^(jbig2|openjpeg|qcms_bg)\.wasm$|^LICENSE_(?!.*QUICKJS)/,
};

/** Puts pdf.js's data files at `/pdfjs/` in the build; the dev server has them in node_modules. */
function pdfjsData(): Plugin {
  return {
    name: "jerry:pdfjs-data",
    apply: "build",
    async generateBundle() {
      const main = await this.resolve("pdfjs-dist/package.json");
      if (!main) {
        throw new Error("pdfjs-dist isn't installed");
      }
      const root = main.id.replace(/[\\/]package\.json$/, "");
      for (const [folder, wanted] of Object.entries(PDFJS_DATA)) {
        for (const file of await this.fs.readdir(`${root}/${folder}`)) {
          if (wanted.test(file)) {
            this.emitFile({
              type: "asset",
              fileName: `pdfjs/${folder}/${file}`,
              source: await this.fs.readFile(`${root}/${folder}/${file}`),
            });
          }
        }
      }
    },
  };
}

// Tauri loads the dev server at a fixed port (src-tauri/tauri.conf.json → build.devUrl).
export default defineConfig({
  plugins: [react(), tailwindcss(), pdfjsData()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**", "**/target/**"] },
  },
  build: {
    // WebView2 is evergreen Chromium.
    target: "chrome120",
  },
  test: {
    environment: "jsdom",
    setupFiles: ["./vitest.setup.ts"],
    include: ["src/**/*.test.{ts,tsx}"],
    benchmark: { include: ["src/**/*.bench.ts"] },
  },
});
