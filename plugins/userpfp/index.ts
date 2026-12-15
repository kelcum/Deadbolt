import { dataStore } from "@api/DataStore";
import { native } from "@api/Native";
import { definePluginSettings } from "@api/Settings";
import { stores } from "@api/Stores";
import { ui } from "@api/UI";
import { Devs, EquicordDevs } from "@utils/constants";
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

let customAvatars: Record<string, string> = {};
let removeUserContext: (() => void) | null = null;
let running = false;

function openSetAvatarFlow(targetId: string): void {
    const user = stores.user(targetId);
    const displayName = user?.global_name || user?.username || targetId;
    const clip = (native.readClipboard?.() || "").trim();
    const hasClipUrl = /^(https?:\/\/\S+|data:image\/\S+)$/i.test(clip);

    if (hasClipUrl) {
        ui.modals.confirm({
            title: `Set Avatar — ${displayName}`,
            body: `Set clipboard image as local custom avatar for ${displayName}?\n${clip}\n\nNote: local avatars are only visible to you.`,
            confirmText: "Save Avatar",
            onConfirm() {
                customAvatars[targetId] = clip;
                void dataStore.set(CUSTOM_KEY, customAvatars);
                native.showToast?.(`UserPFP: set custom avatar for ${displayName}.`, "success");
            },
        });
        return;
    }

    if (customAvatars[targetId]) {
        ui.modals.confirm({
            title: `Custom Avatar — ${displayName}`,
            body: `Current custom avatar:\n${customAvatars[targetId]}\n\nCopy a new image URL to your clipboard to replace it, or click Delete to remove.`,
            confirmText: "Delete Custom Avatar",
            onConfirm() {
                delete customAvatars[targetId];
                void dataStore.set(CUSTOM_KEY, customAvatars);
                native.showToast?.(`UserPFP: removed custom avatar for ${displayName}.`, "info");
            },
        });
        return;
    }

    native.showToast?.("Copy an image URL first.", "info");
}

async function initData(): Promise<void> {
    const savedCustom = await dataStore.get<Record<string, string>>(CUSTOM_KEY);
    if (!running) return;
    if (savedCustom && typeof savedCustom === "object") {
        customAvatars = { ...savedCustom, ...customAvatars };
    }
}

definePlugin({
    name: "UserPFP",
    description: "Allows you to set local static or animated avatars for yourself and other users",
    tags: ["Appearance", "Customisation", "Servers"],
    authors: [EquicordDevs.nexpid, Devs.thororen, EquicordDevs.soapphia, EquicordDevs.sketchmyname],
    settings,

    start() {
        running = true;
        removeUserContext = ui.contextMenus.add("user-context", {
            id: "set-avatar",
            label: "Set Avatar",
            icon: "icons/Pencil.svg",
            onClick(event) {
                const targetId = event.userId || stores.me()?.id || "";
                if (!targetId) {
                    native.showToast?.("UserPFP: no user selected.", "warning");
                    return;
                }
                openSetAvatarFlow(targetId);
            },
        });
        void initData();
    },

    stop() {
        running = false;
        removeUserContext?.();
        removeUserContext = null;
    },
});
