/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { RelationshipStore, showToast, UserStore } from "@webpack/common";

const LOG_KEY = "Deadbolt_FriendChanges_Log";
const SNAPSHOT_KEY = "Deadbolt_FriendChanges_Snapshot";
const DAY = 24 * 60 * 60 * 1000;

const settings = definePluginSettings({
    notify: {
        type: OptionType.BOOLEAN,
        description: "Show a popup when a friend changes their name or picture.",
        default: false
    },
    checkMinutes: {
        type: OptionType.SLIDER,
        description: "How often to look for changes.",
        markers: [1, 5, 15, 30],
        default: 5
    },
    keepDays: {
        type: OptionType.SLIDER,
        description: "How many days of history to keep.",
        markers: [30, 90, 180, 365],
        default: 365
    }
});

type Field = "username" | "globalName" | "avatar";

interface Snapshot {
    username: string;
    globalName: string;
    avatar: string;
}

interface Change {
    t: number;
    id: string;
    field: Field;
    from: string;
    to: string;
}

const FIELD_LABELS: Record<Field, string> = {
    username: "username",
    globalName: "display name",
    avatar: "avatar"
};

let snapshots: Record<string, Snapshot> = {};
let changes: Change[] = [];
let timer: ReturnType<typeof setInterval> | undefined;
let startTimeout: ReturnType<typeof setTimeout> | undefined;

function nameOf(id: string) {
    const user = UserStore.getUser(id);
    return user?.globalName ?? user?.username ?? id;
}

async function persist() {
    const cutoff = Date.now() - settings.store.keepDays * DAY;
    changes = changes.filter(c => c.t >= cutoff);
    await DataStore.set(LOG_KEY, changes);
    await DataStore.set(SNAPSHOT_KEY, snapshots);
}

async function check() {
    const now = Date.now();
    const found: Change[] = [];

    for (const id of RelationshipStore.getFriendIDs()) {
        const user = UserStore.getUser(id);
        if (!user) continue;

        const current: Snapshot = {
            username: user.username,
            globalName: user.globalName ?? "",
            avatar: user.avatar ?? ""
        };
        const previous = snapshots[id];

        if (previous) {
            for (const field of ["username", "globalName", "avatar"] as const) {
                if (previous[field] !== current[field]) {
                    found.push({ t: now, id, field, from: previous[field], to: current[field] });
                }
            }
        }
        snapshots[id] = current;
    }

    if (found.length) {
        changes.unshift(...found);
        if (settings.store.notify) {
            for (const change of found.slice(0, 3)) {
                showToast({ text: `${describe(change)}`, variant: "default" });
            }
        }
    }
    await persist();
}

function describe(change: Change) {
    const who = nameOf(change.id);
    if (change.field === "avatar") return `${who} changed their avatar`;
    return `${who} changed their ${FIELD_LABELS[change.field]}: ${change.from || "(none)"} → ${change.to || "(none)"}`;
}

function startTimer() {
    clearInterval(timer);
    timer = setInterval(check, settings.store.checkMinutes * 60 * 1000);
}

export default definePlugin({
    name: "Friend changes log",
    description: "Keeps a private history of when your friends change their username, display name or avatar. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Friends", "Utility"],
    dependencies: ["CommandsAPI"],
    settings,
    commands: [
        {
            name: "friendchanges",
            description: "Show recent changes your friends made to their profile.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [{
                name: "user",
                description: "Only show changes for this friend.",
                type: ApplicationCommandOptionType.USER
            }],
            execute(opts, ctx) {
                const userId = findOption<string>(opts, "user", "");
                const list = changes.filter(c => !userId || c.id === userId).slice(0, 15);
                if (!list.length) {
                    return sendBotMessage(ctx.channel.id, { content: "No changes recorded yet. I can only notice changes that happen while Discord is open." });
                }
                const lines = list.map(c => `${new Date(c.t).toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" })} - ${describe(c)}`);
                sendBotMessage(ctx.channel.id, { content: `**Friend changes**\n${lines.join("\n")}` });
            }
        },
        {
            name: "friendchangesclear",
            description: "Delete the saved friend change history.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            async execute(_, ctx) {
                changes = [];
                await DataStore.del(LOG_KEY);
                sendBotMessage(ctx.channel.id, { content: "Friend change history cleared." });
            }
        }
    ],

    async start() {
        changes = (await DataStore.get<Change[]>(LOG_KEY)) ?? [];
        snapshots = (await DataStore.get<Record<string, Snapshot>>(SNAPSHOT_KEY)) ?? {};
        startTimeout = setTimeout(check, 15000);
        startTimer();
    },

    stop() {
        clearTimeout(startTimeout);
        clearInterval(timer);
    }
});
