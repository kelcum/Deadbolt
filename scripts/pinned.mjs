import { execFileSync } from "child_process";
import { createHash } from "crypto";
import { existsSync } from "fs";
import { mkdir, mkdtemp, rename, rm, writeFile } from "fs/promises";
import { join } from "path";

export async function installPinned({ repo, version, name, hash, cache, files }) {
    if (!/^v[\w.-]+$/.test(version) || !/^[a-f0-9]{64}$/.test(hash)) throw new Error(`Invalid pin for ${name}`);
    const install = join(cache, hash);
    if (existsSync(install)) return install;

    console.log(`Downloading ${name} ${version}`);
    const response = await fetch(`https://github.com/${repo}/releases/download/${version}/${name}`, { signal: AbortSignal.timeout(120000) });
    if (!response.ok) throw new Error(`Cannot download ${name} (HTTP ${response.status})`);
    const data = new Uint8Array(await response.arrayBuffer());
    if (createHash("sha256").update(data).digest("hex") !== hash) throw new Error(`Checksum mismatch for ${name}`);

    await mkdir(cache, { recursive: true });
    const dir = await mkdtemp(join(cache, "download-"));
    try {
        const bundle = join(dir, "bundle");
        await writeFile(join(dir, name), data);
        await mkdir(bundle);
        execFileSync("tar", ["-xzf", name, "-C", "bundle"], { cwd: dir, stdio: "inherit" });
        for (const file of files) {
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
    return install;
}
