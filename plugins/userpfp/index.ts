import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { Devs, EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { setUserAvatars, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const DEFAULT_DB_URL = "https://userpfp.github.io/UserPFP/source/data.json";
const CUSTOM_KEY = "vencord-custom-avatars";

const settings = definePluginSettings({
    overrideServerAvatars: {
        type: OptionType.BOOLEAN,
        description: "Override server avatars with custom avatars or the default user avatar if no custom avatar is set.",
        default: true,
    },
    preferNitro: {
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

let custom: Record<string, string> = {};
let remote: Record<string, string> = {};
let panel: Equicord.CustomModalHandle | undefined;
let generation = 0;
let ready: Promise<void> | undefined;

function publish() {
    setUserAvatars?.({ ...remote, ...custom });
}

async function load(token: number) {
    try {
        const saved = await DataStore.get<Record<string, string>>(CUSTOM_KEY);
        if (generation !== token) return;
        if (saved) custom = { ...saved };
        publish();
    } catch (error) {
        console.error("Could not load local avatars", error);
    }
    if (generation !== token) return;
    try {
        const response = await fetch(settings.store.databaseSource);
        if (!response.ok) return;
        const data = await response.json() as { avatars?: Record<string, unknown> };
        if (generation !== token || !data?.avatars) return;
        for (const [id, url] of Object.entries(data.avatars)) {
            if (typeof url !== "string" || !/^\d+$/.test(id)) continue;
            if (url.startsWith("https://raw.githubusercontent.com/UserPFP/img/") || url.startsWith("https://shiggy.thororen.com/")) {
                remote[id] = url;
            }
        }
        publish();
    } catch (error) {
        console.error("Could not load the UserPFP database", error);
    }
}

function edit(userId: string) {
    panel?.close();
    const user = UserStore.getUser(userId);
    let url = custom[userId] ?? "";
    let saving = false;
    const modal = openModal({
        title: "Set Avatar · " + (user?.global_name || user?.username || userId),
        body: { type: "stack", gap: 10, children: [
            { type: "text", text: "Only you see this avatar. Use an HTTPS image URL from a host you trust." },
            { type: "input", id: "url", action: "url", value: url, placeholder: "https://…" },
            { type: "row", gap: 8, children: [
                { type: "button", id: "save", action: "save", label: "Save Avatar" },
                { type: "button", id: "remove", action: "remove", label: "Remove Override", variant: "danger", disabled: !custom[userId] },
            ] },
        ] },
        async onAction(action, value) {
            if (panel !== modal || saving) return;
            if (action === "url") {
                url = value?.trim() ?? "";
                return;
            }
            if (action !== "save" && action !== "remove") return;
            const next = { ...custom };
            if (action === "remove") delete next[userId];
            else {
                if (!/^https:\/\/[^\s/@]+\/\S+$/.test(url)) return showToast?.("Enter an HTTPS image URL.", "warning");
                next[userId] = url;
            }
            saving = true;
            const token = generation;
            try {
                await DataStore.set(CUSTOM_KEY, next);
                if (generation !== token) return;
                custom = next;
                publish();
                if (panel === modal) modal.close();
            } catch {
                if (panel === modal) showToast?.("Could not save the avatar.", "critical");
            } finally {
                saving = false;
            }
        },
        onClose() {
            if (panel === modal) panel = undefined;
        },
    });
    if (modal.native) panel = modal;
}

definePlugin({
    name: "UserPFP",
    description: "Show local and UserPFP avatars on profiles and in plugin views.",
    tags: ["Appearance", "Customisation", "Servers"],
    authors: [EquicordDevs.nexpid, Devs.thororen, EquicordDevs.soapphia, EquicordDevs.sketchmyname],
    settings,
    contextMenus: {
        "user-context"(children, { userId }) {
            if (!userId) return;
            children.push([{ id: "set-avatar", label: "Set Avatar", onClick: () => edit(userId) }]);
        },
    },
    renderProfileSection: {
        includeModal: true,
        async render({ userId }) {
            const token = generation;
            await ready;
            if (!ready || token !== generation) return null;
            const src = custom[userId] || remote[userId];
            if (!src?.startsWith("https://")) return null;
            const user = UserStore.getUser(userId);
            if (settings.store.preferNitro && user?.avatar?.startsWith("a_")) return null;
            return { type: "avatar", userId, name: user?.username, src, size: 72 };
        },
    },
    start() {
        ready = load(++generation);
    },
    stop() {
        generation++;
        ready = undefined;
        panel?.close();
        panel = undefined;
        custom = {};
        remote = {};
        setUserAvatars?.(null);
    },
});
