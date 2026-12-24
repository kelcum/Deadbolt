import { addKeyListener, KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, DraftStore, DraftType, SelectedChannelStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openChannel, openFriends } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const MAX_VISITS = 100;
const FRIENDS = "friends";

const settings = definePluginSettings({
    mouseButtons: {
        type: OptionType.BOOLEAN,
        description: "Use the back and forward side buttons on your mouse.",
        default: true,
    },
    altArrows: {
        type: OptionType.BOOLEAN,
        description: "Use Alt+Left and Alt+Right. Skipped while the message box has text in it or you're typing somewhere else.",
        default: true,
    },
});

let visits: string[] = [];
let position = -1;

function visit(channelId: string | null) {
    if (!channelId || visits[position] === channelId) return;
    visits = [...visits.slice(0, position + 1), channelId].slice(-MAX_VISITS);
    position = visits.length - 1;
}

function go(step: 1 | -1) {
    for (let next = position + step; next >= 0 && next < visits.length; next += step) {
        if (visits[next] === FRIENDS) {
            position = next;
            openFriends?.();
            return;
        }
        const channel = ChannelStore.getChannel(visits[next]);
        if (!channel) continue;
        position = next;
        openChannel?.(channel.id, channel.guild_id);
        return;
    }
}

function onKeyDown(e: KeyboardEvent) {
    if (!settings.store.altArrows || !e.altKey || e.ctrlKey || e.shiftKey || e.metaKey) return;
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    const channelId = SelectedChannelStore.getChannelId();
    if (e.textInputFocused && (e.chatInputFocused === false || channelId && DraftStore.getDraft(channelId, DraftType.ChannelMessage))) return;
    e.preventDefault();
    go(e.key === "ArrowLeft" ? -1 : 1);
}

definePlugin({
    name: "BackForward",
    description: "Go back and forward through the channels you visited and the Friends page with your mouse side buttons or Alt+Left and Alt+Right.",
    tags: ["Utility"],
    authors: [DeadboltDevs.K3],
    settings,

    gateway: {
        "equicord:channel-select"({ channelId }: { channelId: string; }) {
            visit(channelId);
        },
        "equicord:friends-open"() {
            visit(FRIENDS);
        },
    },

    gatewayBefore: {
        "equicord:mouseup"({ button }: Equicord.MouseEvent) {
            if (!settings.store.mouseButtons || (button !== 3 && button !== 4)) return;
            go(button === 3 ? -1 : 1);
            return false;
        },
    },

    start() {
        visit(SelectedChannelStore.getChannelId());
        addKeyListener("keydown", onKeyDown);
    },

    stop() {
        removeKeyListener("keydown", onKeyDown);
        visits = [];
        position = -1;
    },
});
