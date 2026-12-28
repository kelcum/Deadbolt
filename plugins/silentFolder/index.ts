import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { GuildStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

import { foldersOf } from "../shared/guildFolders";
import { setGuildSilenced } from "../shared/guildMute";

const BATCH = 100;
const READ_EVERY = 10 * 60_000;

let queue = Promise.resolve();
let readTimer: ReturnType<typeof setInterval> | undefined;
let startTimer: ReturnType<typeof setTimeout> | undefined;
let newTimer: ReturnType<typeof setTimeout> | undefined;

const settings = definePluginSettings({
    folders: {
        type: OptionType.COMPONENT,
        description: "Check a folder to mute it and keep its notification badges cleared.",
        default: "[]" as string,
        render: renderFolders,
        onAction(action: string) {
            const [kind, id] = action.split(":");
            if (kind === "read") readNow();
            else select(kind === "all" ? foldersOf().map(f => f.id) : kind === "none" ? [] : toggled(id));
        },
    },
    managed: {
        type: OptionType.STRING,
        description: "Servers this plugin muted",
        hidden: true,
        default: "[]" as string,
    },
});

const parse = (value: string): string[] => JSON.parse(value || "[]");
const selectedIds = () => parse(settings.store.folders);
const toggled = (id: string) => selectedIds().includes(id) ? selectedIds().filter(x => x !== id) : [...selectedIds(), id];
const silentGuilds = () => foldersOf().filter(f => selectedIds().includes(f.id)).flatMap(f => f.guildIds);

function select(ids: string[]) {
    settings.store.folders = JSON.stringify(ids);
    equicord.refreshSettingsTab();
    sync();
}

async function applyMutes() {
    if (!foldersOf().length) return;
    const wanted = silentGuilds();
    let managed = parse(settings.store.managed);
    for (const guildId of new Set([...managed, ...wanted])) {
        const silent = wanted.includes(guildId);
        if (silent === managed.includes(guildId)) continue;
        if (silent || GuildStore.getGuild(guildId)) {
            try {
                await setGuildSilenced(guildId, silent);
            } catch (error) {
                log.error("[SilentFolder] Discord refused a change.", error);
                continue;
            }
        }
        managed = silent ? [...managed, guildId] : managed.filter(id => id !== guildId);
        settings.store.managed = JSON.stringify(managed);
        await new Promise(resolve => setTimeout(resolve, 500));
    }
}

async function ackUnread() {
    const guilds = new Set(silentGuilds());
    const unread = equicord.stores.unreadChannels().filter(({ guild_id }) => guild_id && guilds.has(guild_id));
    for (let i = 0; i < unread.length; i += BATCH) {
        await RestAPI.post({
            url: "/read-states/ack-bulk",
            body: { read_states: unread.slice(i, i + BATCH).map(({ channel_id, message_id }) => ({ channel_id, message_id, read_state_type: 0 })) },
        });
        await new Promise(resolve => setTimeout(resolve, 1000));
    }
}

function run(task: () => Promise<void>) {
    queue = queue.then(task).catch(error => log.error("[SilentFolder] Discord refused a change.", error));
}

const markRead = () => run(ackUnread);

function readNow() {
    if (!silentGuilds().length) return void showToast?.("Pick a folder first.");
    run(async () => {
        try {
            await ackUnread();
            showToast?.("Marked your muted folders as read.", "success");
        } catch (error) {
            showToast?.("Discord refused to mark them as read.", "critical");
            throw error;
        }
    });
}

function sync() {
    run(applyMutes);
    markRead();
}

function renderFolders(): Equicord.UiNode {
    const folders = foldersOf();
    const selected = selectedIds();
    return {
        type: "stack",
        gap: 8,
        children: [
            {
                type: "row",
                gap: 8,
                children: [
                    { type: "button", id: "silent-all", label: "Select all", action: "all" },
                    { type: "button", id: "silent-none", label: "Clear all", action: "none" },
                    { type: "button", id: "silent-read", label: "Mark read", action: "read" },
                ],
            },
            ...folders.map(({ id, name, guildIds }) => ({
                type: "checkbox" as const,
                label: `${name || "Unnamed folder"} (${guildIds.length} server${guildIds.length === 1 ? "" : "s"})`,
                value: selected.includes(id),
                action: `toggle:${id}`,
            })),
            ...(folders.length ? [] : [{ type: "text" as const, text: "No server folders found.", color: "muted" }]),
        ],
    };
}

definePlugin({
    name: "SilentFolder",
    description: "Mute multiple Discord folders and automatically clear their unread notification badges.",
    authors: [DeadboltDevs.Zot],
    tags: ["Notifications", "Servers"],
    settings,

    contextMenus: {
        "guild-context"(children, { guildId }) {
            const folder = guildId && foldersOf().find(f => f.guildIds.includes(guildId));
            if (!folder) return;
            children.push({
                id: "silent-folder-toggle",
                label: selectedIds().includes(folder.id) ? "Unmute Folder" : "Mute Folder",
                onClick: () => select(toggled(folder.id)),
            });
        },
    },

    gateway: {
        USER_SETTINGS_PROTO_UPDATE: () => run(applyMutes),
        GUILD_CREATE: () => run(applyMutes),
        MESSAGE_CREATE({ guild_id }: Record<string, any>) {
            if (guild_id && !newTimer && silentGuilds().includes(guild_id)) newTimer = setTimeout(() => {
                newTimer = undefined;
                markRead();
            }, 10_000);
        },
    },

    start() {
        startTimer = setTimeout(sync, 10_000);
        readTimer = setInterval(markRead, READ_EVERY);
    },

    stop() {
        clearTimeout(startTimer);
        clearInterval(readTimer);
        clearTimeout(newTimer);
        newTimer = undefined;
    },
});
