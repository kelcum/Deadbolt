import { build } from "esbuild";
import { existsSync } from "fs";
import { mkdir, readdir, rm, writeFile } from "fs/promises";
import { join } from "path";
import { runInNewContext } from "vm";

const root = import.meta.dirname;
const out = join(root, "../dist/plugins");
const entries = await readdir(root, { withFileTypes: true });
const names = entries.filter(entry => entry.isDirectory() && existsSync(join(root, entry.name, "index.ts"))).map(entry => entry.name);

// Runs the bundle once against a stub equicord to read what it passes to definePlugin.
function metadata(dir: string, code: string): Equicord.Manifest {
    let found: Equicord.Manifest | undefined;
    const noop = () => noop;
    const stub = new Proxy({
        OptionType: { STRING: "string", NUMBER: "number", BOOLEAN: "boolean", SELECT: "select", SLIDER: "slider" },
        definePlugin: (plugin: Equicord.Manifest) => found = plugin,
        definePluginSettings: (def: object) => ({ def, store: {} }),
    }, { get: (target, key) => key in target ? target[key as keyof typeof target] : new Proxy(noop, { get: () => noop }) });
    runInNewContext(code, { equicord: stub, console: stub.log, setTimeout: noop, setInterval: noop, clearTimeout: noop, clearInterval: noop });
    if (!found) throw new Error(`${dir} never calls definePlugin`);
    if (!/^[A-Za-z0-9]+$/.test(found.name ?? "")) throw new Error(`${dir}: name must be letters and digits`);
    if (typeof found.description !== "string" || !Array.isArray(found.authors)) throw new Error(`${dir}: description and authors are required`);
    return found;
}

await rm(out, { recursive: true, force: true });
await mkdir(out, { recursive: true });

await Promise.all(names.map(async dir => {
    const result = await build({
        entryPoints: [join(root, dir, "index.ts")],
        bundle: true,
        write: false,
        format: "iife",
        target: "es2023",
        charset: "utf8",
        logLevel: "warning",
    });
    const code = result.outputFiles[0].text;
    const plugin = metadata(dir, code);
    const header = [
        ["name", plugin.name],
        ["description", plugin.description],
        ["version", plugin.version ?? "1.0.0"],
        ...plugin.authors.map(author => ["author", [author.name, author.id].filter(Boolean).join(" ")]),
        ...plugin.tags?.length ? [["tags", plugin.tags.join(", ")]] : [],
        ["enabled", plugin.enabledByDefault ?? false],
        ...plugin.required ? [["required", true]] : [],
        ...(plugin.patches ?? []).map(patch => ["patch", JSON.stringify(patch)]),
    ];
    await writeFile(join(out, `${dir}.js`), header.map(([field, value]) => `// @${field} ${value}\n`).join("") + code);
}));

console.log(`Bundled ${names.length} plugins`);
