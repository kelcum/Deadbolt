import { definePluginSettings } from "@api/Settings";
import { ChannelStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const AUTOCOMPLETE = /^\/|(?:^|\s)(?:[@#]\p{L}[\p{L}\p{N}_.-]*|:\w{2,})$/u;

let editing: string | undefined;

const settings = definePluginSettings({
    dms: {
        type: OptionType.BOOLEAN,
        description: "Use Enter for a new line in direct messages.",
        default: true,
    },
    groupDms: {
        type: OptionType.BOOLEAN,
        description: "Use Enter for a new line in group chats.",
        default: true,
    },
    servers: {
        type: OptionType.BOOLEAN,
        description: "Use Enter for a new line in server channels.",
        default: true,
    },
    threads: {
        type: OptionType.BOOLEAN,
        description: "Use Enter for a new line in threads and forum posts.",
        default: true,
    },
    edits: {
        type: OptionType.BOOLEAN,
        description: "Also use Enter for a new line while editing a message, so Ctrl+Enter saves.",
        default: false,
    },
});

function enabledIn(channelId: string) {
    const type = ChannelStore.getChannel(channelId)?.type;
    if (type === undefined) return false;
    const { dms, groupDms, servers, threads } = settings.store;
    if (type === 1) return dms;
    if (type === 3) return groupDms;
    if (type >= 10 && type <= 12) return threads;
    return servers;
}

definePlugin({
    name: "EnterToNewline",
    description: "Makes Enter start a new line and Ctrl+Enter send, with a switch for each kind of channel.",
    tags: ["Chat", "Utility"],
    authors: [DeadboltDevs.K3],
    settings,

    gateway: {
        "equicord:message-edit"({ channelId }: { channelId: string; }) {
            editing = channelId;
        },
        "equicord:channel-select"() {
            editing = undefined;
        },
    },

    gatewayBefore: {
        "equicord:keydown"(data: Equicord.KeyEvent) {
            if (data.key === "escape" || data.chatInputFocused) editing = undefined;
            if (data.key !== "enter" || data.shift || data.alt || data.meta || !data.textInputFocused) return;
            const edit = settings.store.edits && data.chatInputFocused === false ? editing : undefined;
            const channelId = data.chatInputFocused ? data.chatChannelId : edit;
            if (!channelId || !enabledIn(channelId)) return;
            if (data.ctrl) {
                editing = undefined;
                return { ...data, ctrl: false };
            }
            if (!edit && AUTOCOMPLETE.test(equicord.composer.getDraft(channelId))) return;
            return { ...data, shift: true };
        },
    },

    stop() {
        editing = undefined;
    },
});
