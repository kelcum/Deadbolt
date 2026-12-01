/*
 * Vencord, a Discord client mod
 * Copyright (c) 2026 Vendicated and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import type { IpcMainInvokeEvent } from "electron";
import { readdir, readFile, realpath, stat } from "fs/promises";
import { homedir } from "os";
import { extname, normalize, resolve, sep } from "path";

const root = resolve(homedir(), "Deadbolt/src/deadboltplugins/hiCat");
const mimeTypes: Record<string, string> = {
    ".jpg": "image/jpeg",
    ".jpeg": "image/jpeg",
    ".png": "image/png",
    ".gif": "image/gif",
    ".webp": "image/webp",
    ".avif": "image/avif"
};

type ImageResult = { success: true; name: string; type: string; data: string; } | { success: false; error: string; };

export async function randomImage(_: IpcMainInvokeEvent, category: unknown): Promise<ImageResult> {
    if (category !== "hi" && category !== "bye") return { success: false, error: "Unknown picture folder." };

    try {
        const base = normalize(await realpath(root));
        const directory = normalize(await realpath(resolve(base, category)));
        if (!directory.startsWith(base + sep)) return { success: false, error: "Picture folder must stay inside HiCat." };

        const files = (await readdir(directory, { withFileTypes: true }))
            .filter(entry => entry.isFile() && Object.hasOwn(mimeTypes, extname(entry.name).toLowerCase()));
        if (!files.length) return { success: false, error: `Add some pictures to HiCat's ${category} folder first.` };

        const { name } = files[Math.floor(Math.random() * files.length)];
        const path = normalize(await realpath(resolve(directory, name)));
        if (!path.startsWith(directory + sep)) return { success: false, error: "Picture must stay inside its folder." };
        if ((await stat(path)).size > 10 * 1024 * 1024) return { success: false, error: "HiCat pictures must be 10 MB or smaller." };

        return { success: true, name, type: mimeTypes[extname(name).toLowerCase()], data: (await readFile(path)).toString("base64") };
    } catch {
        return { success: false, error: "Could not read the HiCat pictures. Check that the folders and files are accessible." };
    }
}
