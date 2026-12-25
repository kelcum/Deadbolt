import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { refreshMessageDecorations } from "@api/MessageDecorations";
import { Devs, EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const DEFAULT_DB_URL = "https://userpfp.github.io/UserPFP/source/data.json";
const CUSTOM_KEY = "vencord-custom-avatars";

const settings = definePluginSettings({
    overrideServerAvatars: {
        onChange: () => refreshMessageDecorations(),
        type: OptionType.BOOLEAN,
        description: "Override server avatars with custom avatars or the default user avatar if no custom avatar is set.",
        default: true,
    },
    preferNitro: {
        onChange: () => refreshMessageDecorations(),
        description: "Which avatar to use if both default animated (Nitro) pfp and UserPFP avatars are present",
        type: OptionType.SELECT,
        options: [
            { label: "UserPFP", value: false },
            { label: "Nitro", value: true, default: true },
        ],
    },
    databaseSource: {
        description: "URL to load database from",
        type: OptionType.STRING,
        default: DEFAULT_DB_URL,
        hidden: true,
    },
});

let customAvatars: Record<string, string> = {};
let remote: Record<string, string> = {};
let generation = 0;

function avatar(id: string, hash?: string, serverAvatar?: string) {
    if (!/^\d+$/.test(id)) return null;
    if (serverAvatar && !settings.store.overrideServerAvatars) return null;
    if (!serverAvatar && settings.store.preferNitro && hash?.startsWith("a_")) return null;
    const src = customAvatars[id] ?? remote[id];
    if (typeof src !== "string" || !src.startsWith("https://")) return null;
    return { type: "avatar", userId: id, src } as const;
}

definePlugin({
    name: "UserPFP",
    description: "Allows you to set local static or animated avatars for yourself and other users",
    tags: ["Appearance", "Customisation", "Servers"],
    authors: [EquicordDevs.nexpid, Devs.thororen, EquicordDevs.soapphia, EquicordDevs.sketchmyname],
    settings,

    contextMenus: {
        "user-context"(children, { userId }) {
            if (!userId) return;
            children.push([{
                id: "set-avatar", label: "Set Avatar",
                onClick() {
                    const user = UserStore.getUser(userId);
                    let draft = customAvatars[userId] ?? "";
                    const modal = openModal({
                        title: "Set Avatar - " + (user?.global_name || user?.username || userId),
                        size: "sm",
                        body: { type: "input", id: "url", action: "url", value: draft, placeholder: "HTTPS image URL" },
                        footer: [
                            ...(draft ? [{ label: "Remove", action: "remove" }] : []),
                            { label: "Save", action: "save" },
                        ],
                        onAction(action, value) {
                            if (action === "url") draft = value?.trim() ?? "";
                            if (action === "remove") delete customAvatars[userId];
                            else if (action === "save") {
                                try {
                                    const url = new URL(draft);
                                    if (url.protocol !== "https:" || url.username || url.password) throw new Error();
                                    customAvatars[userId] = url.href;
                                } catch {
                                    showToast?.("Enter an HTTPS image URL.", "danger");
                                    return;
                                }
                            } else return;
                            void DataStore.set(CUSTOM_KEY, customAvatars);
                            refreshMessageDecorations(userId);
                            modal.close();
                        },
                    });
                },
            }]);
        },
    },

    async start() {
        const run = ++generation;
        const saved = await DataStore.get<Record<string, string>>(CUSTOM_KEY);
        if (run !== generation) return;
        customAvatars = { ...saved, ...customAvatars };
        refreshMessageDecorations();
        try {
            const response = await fetch(settings.store.databaseSource || DEFAULT_DB_URL);
            if (!response.ok) return;
            const data = await response.json();
            if (run !== generation || !data?.avatars) return;
            for (const [id, url] of Object.entries(data.avatars)) {
                if (/^\d+$/.test(id) && typeof url === "string" && url.startsWith("https://raw.githubusercontent.com/UserPFP/img/")) {
                    remote[id] = url;
                }
            }
            refreshMessageDecorations();
        } catch {
            console.error("Could not load the UserPFP database");
        }
    },

    stop() {
        generation++;
        remote = {};
        customAvatars = {};
    },

    renderMessageDecoration({ message }) {
        const author = message.author;
        const node = author?.id && avatar(author.id, author.avatar, message.member?.avatar);
        return node ? { ...node, size: 20 } : null;
    },

    renderProfileSection: {
        includeModal: true,
        render({ userId }) {
            const node = avatar(userId, UserStore.getUser(userId)?.avatar);
            return node ? { ...node, size: 80 } : null;
        },
    },
});
