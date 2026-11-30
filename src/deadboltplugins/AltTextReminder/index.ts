/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";
import { Alerts } from "@webpack/common";

const CONFIRM_WINDOW_MS = 15_000;

let armed: { key: string; until: number; } | null = null;

export default definePlugin({
    name: "AltTextReminder",
    description: "Reminds you to describe images and videos for people using screen readers before you send them. Press send again to send without it.",
    tags: ["Accessibility", "Media"],
    authors: [Devs.K3],

    onBeforeMessageSend(channelId, { content }, { uploads }) {
        const missing = (uploads ?? []).filter(u => (u.isImage || u.isVideo) && !u.description?.trim());
        if (!missing.length) return;

        const key = `${channelId}:${content}:${missing.map(u => u.filename).join("/")}`;
        if (armed?.key === key && armed.until > Date.now()) {
            armed = null;
            return;
        }
        armed = { key, until: Date.now() + CONFIRM_WINDOW_MS };

        Alerts.show({
            title: "Add alt text?",
            body: `${missing.length === 1 ? `${missing[0].filename} has` : `${missing.length} files have`} no description. Click the pencil on an upload to add one, or press send again within 15 seconds to send as it is.`,
            confirmText: "Got it"
        });
        return { cancel: true };
    },

    stop() {
        armed = null;
    }
});
