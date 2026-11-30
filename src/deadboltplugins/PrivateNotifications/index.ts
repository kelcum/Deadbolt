/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    text: {
        type: OptionType.STRING,
        description: "What desktop notifications say instead of the message.",
        default: "Sent you a message"
    }
});

export default definePlugin({
    name: "PrivateNotifications",
    description: "Desktop notifications still show who wrote and where, but never what they wrote, so nobody can read your messages over your shoulder.",
    tags: ["Privacy", "Notifications"],
    authors: [Devs.K3],
    settings,

    patches: [
        {
            find: '"NotificationStore"',
            replacement: {
                match: /(?<=showNotification\(\i,\i,)\i(?=,\{notif_type:"MESSAGE_CREATE")/,
                replace: "$self.settings.store.text"
            }
        }
    ]
});
