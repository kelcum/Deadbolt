import { execFileSync } from "child_process";
import { existsSync } from "fs";
import { readFile } from "fs/promises";
import { join, resolve } from "path";
import { installPinned } from "./pinned.mjs";

const root = resolve(import.meta.dirname, "..");
const pin = join(root, "rushc.json");
let compiler = process.env.RUSHC;

if (!compiler && existsSync(pin)) {
    const { version, archives } = JSON.parse(await readFile(pin, "utf8"));
    const arch = { x64: "x86_64", arm64: "aarch64" }[process.arch];
    const platform = { win32: "pc-windows-msvc", darwin: "apple-darwin", linux: "unknown-linux-gnu" }[process.platform];
    if (!arch || !platform) throw new Error(`Unsupported Rushc target ${process.platform} ${process.arch}`);

    const name = `rushc-${arch}-${platform}.tar.gz`;
    const exe = process.platform === "win32" ? ".exe" : "";
    const install = await installPinned({
        repo: "Equicord/rushc",
        version,
        name,
        hash: archives?.[name],
        cache: join(root, "target", "rushc-tools"),
        files: ["bin/rushc" + exe, "bin/cargo" + exe, "lib/rustlib/src/rust/library/core/src/lib.rs"],
    });
    compiler = join(install, "bin", "rushc" + exe);
    process.env.RUSHC_SYSROOT = install;
}

try {
    execFileSync(compiler || "rushc", ["native", "--manifest-path", "Cargo.toml", "--locked", ...process.argv.slice(2)], { cwd: root, stdio: "inherit" });
} catch (error) {
    if (error.code === "ENOENT") console.error("Rushc was not found. Set RUSHC to the compiler path.");
    else if (error.status == null) console.error(error.message);
    process.exitCode = error.status || 1;
}
