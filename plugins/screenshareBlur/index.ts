import { definePluginSettings } from "@api/Settings";
import { registerStyle, unregisterStyle } from "@api/Styles";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const ID = "ScreenshareBlur";
const CHAT = "#chat-messages,#chat-messages-document,#chat-messages-section,#composer-field,#channel-header-title,#channel-header-avatar,#dm-header-avatar,#dm-header-styled-name,#dm-profile-aside,#side-panel-dm-profile";

const settings = definePluginSettings({
    allDMs: { type: OptionType.BOOLEAN, description: "Hide every DM and group DM, not only the ones you picked.", default: false, onChange: () => refresh() },
    onlyWhileSharing: { type: OptionType.BOOLEAN, description: "Only hide them while you share your screen. Turn this off to keep them hidden all the time.", default: true, onChange: () => refresh() },
    channels: { type: OptionType.CUSTOM, description: "Channels and DMs to hide.", default: [] as string[], hidden: true },
});

let sharing = false;
let open: string | null = null;

const privateChannels = () => equicord.stores.channels().filter(channel => channel.type === 1 || channel.type === 3);

function refresh() {
    const { allDMs, onlyWhileSharing, channels } = settings.store;
    const active = !onlyWhileSharing || sharing;
    const ids = !active ? [] : allDMs ? [...new Set([...channels, ...privateChannels().map(channel => channel.id)])] : channels;
    const selectors = ids.flatMap(id => [`#dm-wrap[data-native-key="${id}"]`, `#dm-row-frame[data-native-key="${id}"]`]);
    if (open && ids.includes(open)) selectors.push(CHAT);
    if (selectors.length) registerStyle(ID, `${selectors.join(",")}{opacity:0 !important}`);
    else unregisterStyle(ID);
}

function setSharing(value: boolean) {
    sharing = value;
    refresh();
}

function toggle(id: string) {
    const { channels } = settings.store;
    settings.store.channels = channels.includes(id) ? channels.filter(c => c !== id) : [...channels, id];
    refresh();
}

function add(children: Equicord.ContextMenuChildren, id: string) {
    children.push({
        id: "vc-screenshare-blur",
        label: settings.store.channels.includes(id) ? "Stop Blurring While Sharing" : "Blur While Sharing",
        onClick: () => toggle(id),
    });
}

const channelContext: Equicord.NavContextMenuPatchCallback = (children, { channelId }) => {
    if (channelId) add(children, channelId);
};

const userContext: Equicord.NavContextMenuPatchCallback = (children, { userId }) => {
    const dm = privateChannels().find(c => c.type === 1 && (c.recipients?.[0]?.id ?? c.recipient_ids?.[0]) === userId);
    if (dm) add(children, dm.id);
};

const mine = (key?: string) => key?.endsWith(`:${equicord.stores.me()?.id}`);

definePlugin({
    name: ID,
    description: "Hides the DMs you pick, and the open chat of any channel you pick, while you share your screen.",
    tags: ["Privacy", "Voice"],
    authors: [DeadboltDevs.K3],
    settings,

    contextMenus: {
        "channel-context": channelContext,
        "thread-context": channelContext,
        "gdm-context": channelContext,
        "user-context": userContext,
    },

    gateway: {
        VOICE_STATE_UPDATE(state: Record<string, any>) {
            if (state.user_id === equicord.stores.me()?.id) setSharing(Boolean(state.channel_id && state.self_stream));
        },
        STREAM_CREATE(data: Record<string, any>) {
            if (mine(data.stream_key)) setSharing(true);
        },
        STREAM_DELETE(data: Record<string, any>) {
            if (mine(data.stream_key)) setSharing(false);
        },
        CHANNEL_CREATE: refresh,
        "equicord:channel-select"(data: Record<string, any>) {
            open = data.channelId;
            refresh();
        },
        "equicord:friends-open"() {
            open = null;
            refresh();
        },
    },

    start() {
        const me = equicord.stores.me()?.id;
        sharing = Boolean(me && equicord.stores.voiceState(me)?.self_stream);
        open = equicord.stores.activeChannelId();
        refresh();
    },

    stop() {
        unregisterStyle(ID);
    },
});
