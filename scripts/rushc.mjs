import { execFileSync } from "child_process";
import { createHash } from "crypto";
import { existsSync } from "fs";
import { mkdir, mkdtemp, readFile, rename, rm, writeFile } from "fs/promises";
import { join, resolve } from "path";

const root = resolve(import.meta.dirname, "..");
const pin = join(root, "rushc.json");
let compiler = process.env.RUSHC;

if (!compiler && existsSync(pin)) {
    const { version, archives } = JSON.parse(await readFile(pin, "utf8"));
    const arch = { x64: "x86_64", arm64: "aarch64" }[process.arch];
    const platform = { win32: "pc-windows-msvc", darwin: "apple-darwin", linux: "unknown-linux-gnu" }[process.platform];
    if (!arch || !platform) throw new Error(`Unsupported Rushc target ${process.platform} ${process.arch}`);

    const name = `rushc-${arch}-${platform}.tar.gz`;
    const hash = archives?.[name];
    if (!/^v[\w.-]+$/.test(version) || !/^[a-f0-9]{64}$/.test(hash)) throw new Error(`Invalid Rushc pin for ${name}`);

    const cache = join(root, "target", "rushc-tools");
    const install = join(cache, hash);
    const exe = process.platform === "win32" ? ".exe" : "";
    compiler = join(install, "bin", "rushc" + exe);
    if (!existsSync(install)) {
        console.log(`Downloading Rushc ${version}`);
        const response = await fetch(`https://github.com/Equicord/rushc/releases/download/${version}/${name}`, { signal: AbortSignal.timeout(120000) });
        if (!response.ok) throw new Error(`Cannot download ${name} (HTTP ${response.status})`);
        const data = new Uint8Array(await response.arrayBuffer());
        if (createHash("sha256").update(data).digest("hex") !== hash) throw new Error(`Checksum mismatch for ${name}`);

        await mkdir(cache, { recursive: true });
        const dir = await mkdtemp(join(cache, "download-"));
        try {
            const archive = join(dir, name);
            const bundle = join(dir, "bundle");
            await writeFile(archive, data);
            await mkdir(bundle);
            execFileSync("tar", ["-xzf", archive, "-C", bundle], { stdio: "inherit" });
            for (const file of ["bin/rushc" + exe, "bin/cargo" + exe, "lib/rustlib/src/rust/library/core/src/lib.rs"]) {
                if (!existsSync(join(bundle, file))) throw new Error(`${name} is missing ${file}`);
            }
            try {
                await rename(bundle, install);
            } catch (error) {
                if (!existsSync(install)) throw error;
            }
        } finally {
            await rm(dir, { recursive: true, force: true });
        }
    }
    process.env.RUSHC_SYSROOT = install;
}

try {
    execFileSync(compiler || "rushc", ["native", "--manifest-path", "Cargo.toml", "--locked", ...process.argv.slice(2)], { cwd: root, stdio: "inherit" });
} catch (error) {
    if (error.code === "ENOENT") console.error("Rushc was not found. Set RUSHC to the compiler path.");
    else if (error.status == null) console.error(error.message);
    process.exitCode = error.status || 1;
}
