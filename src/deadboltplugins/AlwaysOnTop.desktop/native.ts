/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { BrowserWindow, IpcMainInvokeEvent } from "electron";

export function setOnTop(event: IpcMainInvokeEvent, on: unknown) {
    const win = BrowserWindow.fromWebContents(event.sender);
    if (!win || typeof on !== "boolean") return false;
    win.setAlwaysOnTop(on, "floating");
    return win.isAlwaysOnTop();
}
