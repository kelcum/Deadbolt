import { addChatBarButton, removeChatBarButton } from "@api/ChatButtons";
import { definePluginSettings } from "@api/Settings";
import { SelectedChannelStore } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const BUTTON_ID = "message-fetch-timer";

let currentFetch: { channelId: string; startTime: number; } | null = null;
let currentChannelId: string | null = null;
const channelTimings = new Map<string, { time: number; timestamp: number }>();
let refresh: number | undefined;

const settings = definePluginSettings({
    showIcon: {
        type: OptionType.BOOLEAN,
        description: "Show fetch time icon in message bar",
        default: true,
        onChange: syncButton,
    },
    showMs: {
        type: OptionType.BOOLEAN,
        description: "Show milliseconds in timing",
        default: true,
        onChange: syncButton,
    },
    iconColor: {
        type: OptionType.STRING,
        description: "Icon color (CSS color value)",
        default: "#00d166",
        onChange: syncButton,
    },
});

function syncButton() {
    if (refresh !== undefined) clearTimeout(refresh);
    const timing = currentChannelId ? channelTimings.get(currentChannelId) : undefined;
    const { showIcon, showMs, iconColor } = settings.store;
    if (!showIcon || !timing || (!showMs && Math.round(timing.time / 1000) === 0)) {
        removeChatBarButton(BUTTON_ID);
        return;
    }
    const { time, timestamp } = timing;
    const elapsed = Math.max(0, Date.now() - timestamp);
    const unit = elapsed >= 86400000 ? "day" : elapsed >= 3600000 ? "hour" : "minute";
    const period = unit === "day" ? 86400000 : unit === "hour" ? 3600000 : 60000;
    const amount = Math.floor(elapsed / period);
    const ago = amount ? `${amount} ${unit}${amount === 1 ? "" : "s"} ago` : "just now";
    refresh = setTimeout(syncButton, period - elapsed % period);
    const displayTime = showMs ? `${Math.round(time)}ms` : `${Math.round(time / 1000)}s`;
    addChatBarButton(BUTTON_ID, {
        chat: "main",
        tooltip: `Messages loaded in ${time}ms (${ago})`,
        node: {
            type: "row",
            gap: 4,
            align: "center",
            children: [
                { type: "icon", icon: "icons/Clock.svg", size: 16 },
                { type: "text", text: displayTime, size: 12, weight: 500, color: iconColor },
            ],
        },
    });
}

function handleMessageLoad(channelId: string) {
    if (!currentFetch || channelId !== currentFetch.channelId) return;
    const timestamp = Date.now();
    channelTimings.set(channelId, { time: Math.max(0, timestamp - currentFetch.startTime), timestamp });
    currentFetch = null;
    syncButton();
}

definePlugin({
    name: "MessageFetchTimer",
    description: "Shows how long it took to fetch messages for the current channel",
    authors: [EquicordDevs.GroupXyz],
    tags: ["Chat", "Utility"],
    settings,

    start() {
        currentChannelId = SelectedChannelStore.getChannelId() ?? null;
    },

    stop() {
        if (refresh !== undefined) clearTimeout(refresh);
        refresh = undefined;
        removeChatBarButton(BUTTON_ID);
        currentFetch = null;
        channelTimings.clear();
        currentChannelId = null;
    },

    gateway: {
        READY() {
            currentFetch = null;
            currentChannelId = null;
            channelTimings.clear();
            syncButton();
        },
        "equicord:channel-select"({ channelId }: { channelId: string; }) {
            if (channelId && channelId !== currentChannelId) {
                currentChannelId = channelId;
                currentFetch = channelTimings.has(channelId) ? null : { channelId, startTime: Date.now() };
                syncButton();
            }
        },
        "equicord:messages-loaded"({ channelId }: { channelId: string; }) {
            handleMessageLoad(channelId);
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            if (typeof data?.channel_id === "string") handleMessageLoad(data.channel_id);
        },
    },
});
