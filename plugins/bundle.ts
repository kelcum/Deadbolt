import { build } from "esbuild";
import { existsSync } from "fs";
import { mkdir, readdir, rm } from "fs/promises";
import { join } from "path";
import { pathToFileURL } from "url";

const root = import.meta.dirname;
const out = join(root, "../dist/plugins");
const entries = await readdir(root, { withFileTypes: true });
const names = entries.filter(entry => entry.isDirectory() && existsSync(join(root, entry.name, "manifest.ts"))).map(entry => entry.name);

await rm(out, { recursive: true, force: true });
await mkdir(out, { recursive: true });

await Promise.all(names.map(async name => {
    const { default: manifest } = await import(pathToFileURL(join(root, name, "manifest.ts")).href);
    const header = [
        ["name", manifest.name],
        ["description", manifest.description],
        ["version", manifest.version ?? "1.0.0"],
        ...manifest.authors.map((author: { name: string; id?: string; }) => ["author", [author.name, author.id].filter(Boolean).join(" ")]),
        ["enabled", manifest.enabledByDefault ?? false],
    ];
    await build({
        entryPoints: [join(root, name, "src/index.ts")],
        outfile: join(out, `${name}.js`),
        bundle: true,
        format: "iife",
        target: "es2023",
        charset: "utf8",
        banner: { js: header.map(([field, value]) => `// @${field} ${value}`).join("\n") },
        logLevel: "warning",
    });
}));

console.log(`Bundled ${names.length} plugins`);
