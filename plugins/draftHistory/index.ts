import { addChatBarButton } from "@api/ChatButtons";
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
let removeButton: (() => void) | undefined;
const lastDraft = new Map<string, string>();
const lastSent = new Map<string, string>();

function prune() {
    const { maxVersions, keepDays } = settings.store;
    const cutoff = Date.now() - keepDays * 86_400_000;
    versions = Object.fromEntries(Object.entries(versions)
        .map(([channelId, list]): [string, Version[]] => [channelId, list.filter(v => v.at > cutoff).slice(0, maxVersions)])
        .filter(([, list]) => list.length));
}

function remember(channelId: string, text: string) {
    if (text.trim().length < settings.store.minLength) return;
    versions[channelId] = [{ text, at: Date.now() }, ...(versions[channelId] ?? []).filter(v => v.text !== text)];
    prune();
    DataStore.set(STORE_KEY, versions);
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
                DataStore.set(STORE_KEY, versions);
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
    },

    onBeforeMessageSend(channelId, { content }) {
        lastSent.set(channelId, (lastDraft.get(channelId) || content).trim());
        if (versions[channelId]) versions[channelId] = versions[channelId].filter(({ text }) => text.trim() !== content.trim());
    },

    async start() {
        removeButton = addChatBarButton("draft-history", { chat: "main", icon: "icons/PaperClock.svg", tooltip: "Earlier drafts", onClick: openHistory });
        for (const { channelId, draft } of DraftStore.getDrafts()) lastDraft.set(channelId, draft);
        versions = { ...await DataStore.get<typeof versions>(STORE_KEY), ...versions };
        prune();
    },

    stop() {
        removeButton?.();
        lastDraft.clear();
        lastSent.clear();
    },
});
