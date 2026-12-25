import { execFileSync } from "child_process";
import { existsSync } from "fs";
import { readFile } from "fs/promises";
import { join, resolve } from "path";
import { installPinned } from "./pinned.mjs";

const root = resolve(import.meta.dirname, "..");
const pin = join(root, "stardust.json");
const [command, ...args] = process.argv.slice(2);

if (!process.env.STARDUST_DIR) {
    if (!existsSync(pin)) throw new Error("No Stardust release is pinned. Set STARDUST_DIR to an unpacked release.");
    const { version, archives } = JSON.parse(await readFile(pin, "utf8"));
    const arch = { x64: "x86_64", arm64: "aarch64" }[process.arch];
    const platform = { win32: "pc-windows-msvc", darwin: "apple-darwin", linux: "unknown-linux-gnu" }[process.platform];
    const name = `stardust-${arch}-${platform}.tar.gz`;
    if (!archives[name]) throw new Error(`Stardust ${version} has no ${name}`);

    process.env.STARDUST_DIR = await installPinned({
        repo: "Equicord/Stardust",
        version,
        name,
        hash: archives[name],
        cache: join(root, "target", "stardust"),
        files: ["src/worker.rs", process.platform === "win32" ? "stardust-worker.exe" : "stardust-worker"],
    });
}

try {
    execFileSync("cargo", [command, "--locked", "-p", "equicord-loader", "--no-default-features", "--features", "stardust", ...args], { cwd: root, stdio: "inherit" });
} catch (error) {
    if (error.status == null) console.error(error.message);
    process.exitCode = error.status || 1;
}
