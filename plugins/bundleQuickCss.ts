import { build } from "esbuild";
import { mkdir, readFile, writeFile } from "fs/promises";
import { join } from "path";

export async function bundleQuickCss(root: string) {
    const out = join(root, "../dist/quick-css");
    await mkdir(out, { recursive: true });
    const result = await build({
        absWorkingDir: root,
        entryPoints: {
            "editor": "quick-css/editor.js",
            "editor-worker": "node_modules/monaco-editor/esm/vs/editor/editor.worker.js",
            "css-worker": "node_modules/monaco-editor/esm/vs/language/css/css.worker.js",
        },
        outdir: out,
        write: false,
        bundle: true,
        format: "esm",
        minify: true,
        legalComments: "inline",
        charset: "utf8",
        loader: { ".ttf": "dataurl" },
        target: ["chrome109", "firefox115", "safari17"],
    });
    const files = result.outputFiles.map(({ path, contents }) => ({ path, contents }));
    for (const name of ["index.html", "LICENSE", "ThirdPartyNotices.txt"]) {
        const dir = name === "index.html" ? "quick-css" : "node_modules/monaco-editor";
        files.push({ path: join(out, name), contents: await readFile(join(root, dir, name)) });
    }
    await Promise.all(files.map(async ({ path, contents }) => {
        const previous = await readFile(path).catch(() => undefined);
        if (!previous?.equals(contents)) await writeFile(path, contents);
    }));
}
