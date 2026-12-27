import { ChannelStore, SelectedChannelStore, UserStore, VoiceStateStore } from "@api/Stores";
import { registerStyle, unregisterStyle } from "@api/Styles";
import { EquicordDevs } from "@utils/constants";
import { defaultAvatarIndex } from "@utils/mentionAccessory";
import definePlugin from "@utils/types";

const STYLE_ID = "full-vc-pfp";
const STAGE = 13;

const speaking = new Set<string>();
let shown = new Set<string>();
let applied: string | undefined;

function avatarUrl(state: Record<string, any>) {
    const id = String(state.user_id);
    const user = UserStore.getUser(id);
    const own = state.guild_id && state.member?.avatar;
    const hash = own || user?.avatar;
    if (!hash) return `https://cdn.discordapp.com/embed/avatars/${defaultAvatarIndex(id)}.png`;
    const type = speaking.has(id) && hash.startsWith("a_") ? "gif" : "png";
    const path = own ? `guilds/${state.guild_id}/users/${id}/avatars` : `avatars/${id}`;
    return `https://cdn.discordapp.com/${path}/${hash}.${type}?size=1024`;
}

function rule(state: Record<string, any>) {
    const id = state.user_id;
    return `#call-tile-avatar[data-native-key="${id}"], #call-tile-avatar-${id} {
    width: 100%;
    height: 100%;
    border-radius: 0px;
    content: url("${avatarUrl(state)}");
    object-fit: contain;
}`;
}

function inCall(channelId: string): Record<string, any>[] {
    const channel = ChannelStore.getChannel(channelId);
    if (channel && !channel.guild_id) {
        const people = channel.recipient_ids ?? channel.recipients?.map((user: { id: string; }) => user.id) ?? [];
        return [UserStore.getCurrentUser()?.id, ...people].filter(Boolean).map(user_id => ({ user_id }));
    }
    return VoiceStateStore.getVoiceStatesForChannel(channelId).filter(state => !state.suppress || channel?.type !== STAGE);
}

function update() {
    const me = UserStore.getCurrentUser()?.id;
    const states = new Map<string, Record<string, any>>();
    for (const channelId of [SelectedChannelStore.getChannelId(), me && VoiceStateStore.getVoiceStateForUser(String(me))?.channel_id]) {
        if (channelId) for (const state of inCall(channelId)) states.set(String(state.user_id), state);
    }
    shown = new Set(states.keys());
    const css = [...states.values()].map(rule).join("\n");
    if (css === applied) return;
    applied = css;
    registerStyle(STYLE_ID, css);
}

definePlugin({
    name: "FullVCPFP",
    description: "Makes avatars take up the entire vc tile",
    tags: ["Appearance", "Voice"],
    authors: [EquicordDevs.mochienya],

    gateway: {
        READY: update,
        GUILD_CREATE: update,
        USER_UPDATE: update,
        VOICE_STATE_UPDATE: update,
        "equicord:channel-select": update,
        GUILD_MEMBER_UPDATE({ user }: { user: { id: string; }; }) {
            if (shown.has(user.id)) update();
        },
        "equicord:speaking"({ userId, speakingFlags }: { userId: string; speakingFlags: number; }) {
            if (speakingFlags) speaking.add(userId);
            else speaking.delete(userId);
            if (shown.has(userId)) update();
        }
    },

    start: update,

    stop() {
        unregisterStyle(STYLE_ID);
        speaking.clear();
        shown.clear();
        applied = undefined;
    }
});
