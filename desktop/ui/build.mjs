import { join } from "node:path";
import { build, transform } from "esbuild";
import { cp, mkdir, readFile, rm } from "node:fs/promises";
import { compile, compileModule } from "svelte/compiler";

const svelte = {
  name: "svelte",
  setup(on) {
    on.onLoad({ filter: /\.svelte$/ }, async ({ path }) => {
      const { js, warnings } = compile(await readFile(path, "utf8"), { filename: path, css: "injected", dev: false });
      return { contents: js.code, loader: "js", warnings: warnings.map((w) => ({ text: `${w.code}: ${w.message}`, location: w.start && { file: path, line: w.start.line, column: w.start.column } })) };
    });
    on.onLoad({ filter: /\.svelte\.ts$/ }, async ({ path }) => {
      const stripped = await transform(await readFile(path, "utf8"), { loader: "ts" });
      const { js } = compileModule(stripped.code, { filename: path, dev: false });
      return { contents: js.code, loader: "js" };
    });
  },
};

await rm("dist", { recursive: true, force: true });
await mkdir("dist", { recursive: true });
await build({
  entryPoints: ["src/main.ts"],
  bundle: true,
  format: "esm",
  target: "es2022",
  minify: true,
  conditions: ["svelte", "browser"],
  mainFields: ["svelte", "browser", "module", "main"],
  outfile: "dist/app.js",
  plugins: [svelte],
  logLevel: "warning",
});
await build({ entryPoints: ["src/styles/app.css"], bundle: true, minify: true, outfile: "dist/app.css", logLevel: "warning" });
await cp("index.html", "dist/index.html");
await cp("public", "dist", { recursive: true, filter: (path) => path !== join("public", "fonts") });
