import { addChatBarButton, removeChatBarButton } from "@api/ChatButtons";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import { DraftStore, DraftType, SelectedChannelStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import { fromNow } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

const STORE_KEY = "DraftHistory_versions";

const settings = definePluginSettings({
    maxVersions: {
        type: OptionType.NUMBER,
        description: "How many earlier versions to keep for each chat.",
        default: 10,
        isValid: (value: number) => value >= 1 || "Keep at least one version.",
    },
    minLength: {
        type: OptionType.NUMBER,
        description: "Shortest draft, in characters, that is worth keeping.",
        default: 15,
        isValid: (value: number) => value >= 1 || "Use at least one character.",
    },
    keepDays: {
        type: OptionType.NUMBER,
        description: "Forget versions older than this many days.",
        default: 7,
        isValid: (value: number) => value >= 1 || "Keep versions for at least one day.",
    },
});

interface Version {
    text: string;
    at: number;
}

let versions: Record<string, Version[]> = {};
const lastDraft = new Map<string, string>();
const lastSent = new Map<string, string>();

function prune() {
    const { maxVersions, keepDays } = settings.store;
    const cutoff = Date.now() - keepDays * 86_400_000;
    versions = Object.fromEntries(Object.entries(versions)
        .map(([channelId, list]): [string, Version[]] => [channelId, list.filter(v => v.at > cutoff).slice(0, maxVersions)])
        .filter(([, list]) => list.length));
}

function syncButton(channelId = SelectedChannelStore.getChannelId()) {
    const count = channelId ? versions[channelId]?.length : 0;
    if (!count) removeChatBarButton("draft-history");
    else addChatBarButton("draft-history", { chat: "main", icon: "icons/PaperClock.svg", tooltip: count === 1 ? "1 earlier draft" : `${count} earlier drafts`, onClick: openHistory });
}

function save() {
    prune();
    DataStore.set(STORE_KEY, versions);
    syncButton();
}

function remember(channelId: string, text: string) {
    if (text.trim().length < settings.store.minLength) return;
    versions[channelId] = [{ text, at: Date.now() }, ...(versions[channelId] ?? []).filter(v => v.text !== text)];
    save();
}

function onDraftChange({ channelId, draft }: { channelId: string; draft: string; }) {
    const previous = lastDraft.get(channelId) ?? "";
    lastDraft.set(channelId, draft);
    if (previous.length - draft.length < settings.store.minLength || /^\/[\w-]+/.test(previous)) return;
    if (lastSent.get(channelId) === previous.trim()) {
        lastSent.delete(channelId);
        return;
    }
    remember(channelId, previous);
}

function openHistory() {
    const channelId = SelectedChannelStore.getChannelId();
    const list = channelId ? versions[channelId] : undefined;
    if (!channelId || !list) {
        showToast?.("No earlier drafts in this chat yet.");
        return;
    }
    const modal = openModal({
        title: "Earlier drafts",
        size: "md",
        body: {
            type: "scroll",
            maxHeight: 420,
            gap: 8,
            children: list.map(({ text, at }) => ({
                type: "row",
                gap: 16,
                align: "center",
                justify: "between",
                children: [
                    {
                        type: "stack",
                        gap: 4,
                        flexGrow: 1,
                        children: [
                            { type: "text", text: text.length > 300 ? `${text.slice(0, 300)}…` : text, size: 14 },
                            { type: "text", text: fromNow(at), size: 12, color: "muted" },
                        ],
                    },
                    { type: "button", id: `draft-restore-${at}`, label: "Restore", action: `restore:${at}` },
                ],
            })),
        },
        footer: [
            { label: "Clear history for this chat", action: "clear", variant: "danger" },
            { label: "Close", action: "close", variant: "secondary" },
        ],
        onAction(action) {
            modal.close();
            if (action === "clear") {
                delete versions[channelId];
                save();
            }
            const version = list.find(v => action === `restore:${v.at}`);
            if (!version) return;
            remember(channelId, DraftStore.getDraft(channelId, DraftType.ChannelMessage));
            equicord.composer.setDraft(version.text);
        },
    });
}

definePlugin({
    name: "DraftHistory",
    description: "Keeps earlier versions of each chat's draft, so text lost to a stray clear or a select all and delete can be brought back from the chat bar.",
    tags: ["Utility", "Chat"],
    authors: [DeadboltDevs.K3],
    settings,

    gateway: {
        "equicord:draft-change": onDraftChange,
        "equicord:channel-select": ({ channelId }: { channelId: string; }) => syncButton(channelId),
    },

    onBeforeMessageSend(channelId, { content }) {
        lastSent.set(channelId, (lastDraft.get(channelId) || content).trim());
        if (!versions[channelId]) return;
        versions[channelId] = versions[channelId].filter(({ text }) => text.trim() !== content.trim());
        save();
    },

    async start() {
        for (const { channelId, draft } of DraftStore.getDrafts()) lastDraft.set(channelId, draft);
        versions = { ...await DataStore.get<typeof versions>(STORE_KEY), ...versions };
        prune();
        syncButton();
    },

    stop() {
        removeChatBarButton("draft-history");
        lastDraft.clear();
        lastSent.clear();
    },
});
