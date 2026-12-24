import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { holdMessage } from "@utils/discord";
import { resolveTimeZone, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const ZONES_KEY = "timezones-local-map";
const CONFIRM_WINDOW_MS = 15_000;
const QUIET_FOR_MS = 60 * 60_000;

const settings = definePluginSettings({
    startHour: {
        type: OptionType.SLIDER,
        description: "Their local hour when the night starts.",
        markers: [18, 19, 20, 21, 22, 23],
        default: 23,
        stickToMarkers: true,
    },
    endHour: {
        type: OptionType.SLIDER,
        description: "Their local hour when the night ends.",
        markers: [4, 5, 6, 7, 8, 9, 10],
        default: 7,
        stickToMarkers: true,
    }
});

let zones: Record<string, string> = {};
let refresh: ReturnType<typeof setInterval> | undefined;
const armed = new Map<string, number>();
const allowed = new Map<string, number>();

async function loadZones() {
    zones = (await DataStore.get<Record<string, string>>(ZONES_KEY)) ?? {};
}

function localTime(timeZone: string) {
    const zone = resolveTimeZone?.(timeZone);
    if (!zone?.valid) return;
    const date = new Date(Date.now() + (zone.offsetSeconds ?? 0) * 1000);
    const hour = date.getUTCHours();
    return { hour, label: `${String(hour).padStart(2, "0")}:${String(date.getUTCMinutes()).padStart(2, "0")}` };
}

function isNight(hour: number) {
    return hour >= settings.store.startHour || hour < settings.store.endHour;
}

definePlugin({
    name: "LateNightWarning",
    description: "Asks before you DM someone whose local time is the middle of the night. Uses the time zones you set with the Timezones plugin.",
    tags: ["Chat", "Friends"],
    authors: [DeadboltDevs.K3],
    settings,

    async start() {
        await loadZones();
        refresh = setInterval(loadZones, 60_000);
    },

    stop() {
        clearInterval(refresh);
        armed.clear();
        allowed.clear();
    },

    onBeforeMessageSend(channelId, message, options) {
        const channel = ChannelStore.getChannel(channelId);
        if (channel?.type !== 1) return;
        const userId = channel.recipients?.[0]?.id ?? channel.recipient_ids?.[0];
        const local = zones[userId] && localTime(zones[userId]);
        if (!local || (allowed.get(channelId) ?? 0) > Date.now() || !isNight(local.hour)) return;

        if ((armed.get(channelId) ?? 0) > Date.now()) {
            armed.delete(channelId);
            allowed.set(channelId, Date.now() + QUIET_FOR_MS);
            return;
        }
        armed.set(channelId, Date.now() + CONFIRM_WINDOW_MS);
        const why = `It's ${local.label} for ${UserStore.getUser(userId)?.username ?? "them"}.`;
        showToast?.(`${why} Press send again within 15 seconds to send it anyway.`);
        return holdMessage(channelId, message, options, { title: "Send it now?", why });
    },
});
