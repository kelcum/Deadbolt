import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { PresenceStore, RelationshipStore, UserStore, VoiceStateStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const LISTENING = 2;
const FRIEND = 1;

migratePluginSettings("ListeningTogether", "Listening together");

const settings = definePluginSettings({
    friendsOnly: {
        type: OptionType.BOOLEAN,
        description: "Only show people on your friends list.",
        default: false,
    },
    showToast: {
        type: OptionType.BOOLEAN,
        description: "Show a popup the moment someone starts listening to the same song as you.",
        default: true,
    },
});

const announced = new Set<string>();
let together: string | undefined;
let timer: ReturnType<typeof setInterval> | undefined;

function trackOf(activities: readonly Record<string, any>[] | undefined) {
    const track = activities?.find(a => a.type === LISTENING && a.details && a.state);
    return track && { key: track.sync_id ?? `${track.details}|${track.state}`, title: track.details as string };
}

function nameOf(id: string) {
    const user = UserStore.getUser(id);
    return user?.global_name ?? user?.username ?? "Someone";
}

function tick() {
    together = undefined;
    const me = UserStore.getCurrentUser()?.id;
    const channelId = me && VoiceStateStore.getVoiceStateForUser(me)?.channel_id;
    const mine = trackOf(PresenceStore.getStatus().activities);
    if (!channelId || !mine) return;

    const names: string[] = [];
    for (const { user_id: id } of VoiceStateStore.getVoiceStatesForChannel(channelId)) {
        if (id === me || (settings.store.friendsOnly && RelationshipStore.getRelationship(id)?.type !== FRIEND)) continue;
        if (trackOf(PresenceStore.getPresence(id)?.activities)?.key !== mine.key) continue;
        names.push(nameOf(id));
        const pair = `${id}|${mine.key}`;
        if (!settings.store.showToast || announced.has(pair)) continue;
        announced.add(pair);
        showToast?.(`${nameOf(id)} is listening to the same song as you!`, "success");
    }
    if (!names.length) return;
    const shown = names.length > 3 ? `${names.slice(0, 3).join(", ")} +${names.length - 3}` : names.join(", ");
    together = `Listening together with ${shown} · ${mine.title.slice(0, 40)}`;
}

definePlugin({
    name: "ListeningTogether",
    description: "Shows a small badge when someone in your voice channel is listening to the same song as you. Made by dxcoy.",
    authors: [DeadboltDevs.dxcoy],
    tags: ["Media", "Voice"],
    settings,

    headerBarButton: {
        icon: "icons/Music.svg",
        render: () => together ? { icon: "icons/Music.svg", label: "Listening together", tooltip: together, active: true, onClick: () => showToast?.(together!) } : null,
    },

    start() {
        timer = setInterval(tick, 5000);
        tick();
    },

    stop() {
        clearInterval(timer);
        announced.clear();
        together = undefined;
    },
});
