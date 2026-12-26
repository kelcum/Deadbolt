import { findGroupChildrenByChildId, NavContextMenuPatchCallback } from "@api/ContextMenu";
import { addHeaderBarButton, updateHeaderBarButton } from "@api/HeaderBar";
import { updateMessage } from "@api/MessageUpdater";
import { isPluginEnabled } from "@api/PluginManager";
import { definePluginSettings, Settings } from "@api/Settings";
import { ChannelStore, UserStore } from "@api/Stores";
import { registerStyle, unregisterStyle } from "@api/Styles";
import { EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { hiddenBy, shareHidden } from "../shared/hiddenMessages";
import { getContextMessage } from "../viewRaw/messageContext";

const hiddenMessages = new Map<string, { channelId: string; original: Record<string, unknown>; }>();
const hiddenChannels = new Set<string>();
const dmToggle = "hidden-dms";
let removeToggle: (() => void) | undefined;
let showHidden = false;
let active = false;

function refreshDms() {
    if (!hiddenChannels.size) {
        showHidden = false;
        removeToggle?.();
        removeToggle = undefined;
        unregisterStyle(dmToggle);
        return;
    }
    if (showHidden) unregisterStyle(dmToggle);
    else registerStyle(dmToggle, [...hiddenChannels].map(id =>
        `#dm-wrap[data-native-key="${id}"], #dm-row-frame[data-native-key="${id}"] { display: none !important; }`,
    ).join("\n"));
    const button = {
        icon: showHidden ? "icons/EyeSlash.svg" : "icons/Eye.svg",
        tooltip: showHidden ? "Hide Hidden DMs" : "Show Hidden DMs",
        active: showHidden,
    };
    if (removeToggle) updateHeaderBarButton(dmToggle, button);
    else removeToggle = addHeaderBarButton(dmToggle, {
        ...button,
        onClick() {
            showHidden = !showHidden;
            refreshDms();
        },
    });
}

async function hideMessage(event: { channelId?: string; messageId?: string; }): Promise<void> {
    const { channelId, messageId } = event;
    if (!channelId || !messageId || hiddenMessages.has(messageId)) return;
    const original = (await getContextMessage(event)) ?? { id: messageId, channel_id: channelId };
    if (!active || hiddenMessages.has(messageId)) return;
    hiddenMessages.set(messageId, { channelId, original });
    shareHidden("HideMessages", hiddenMessages.keys());
    updateMessage(channelId, messageId, {
        __equicordHidden: true,
        content: "",
        attachments: [],
        embeds: [],
        components: [],
        sticker_items: [],
        message_snapshots: [],
    });
}

function handleHideClick(event: Equicord.UiClickEvent) {
    void hideMessage(event);
}

function findDm(channelId: string | undefined, userId: string | undefined): Record<string, any> | undefined {
    const isUserDm = (candidate: Record<string, any> | undefined, uid: string): boolean =>
        Boolean(
            candidate?.type === 1
            && (candidate.recipient_ids?.includes(uid)
                || candidate.recipients?.some((user: { id: string; }) => String(user.id) === uid)),
        );
    const channel = channelId ? ChannelStore.getChannel(channelId) : undefined;
    return userId
        ? (isUserDm(channel, userId)
            ? channel
            : ChannelStore.getChannels().find(candidate => isUserDm(candidate, userId)))
        : (channel?.type === 1 ? channel : undefined);
}

const messageCtxPatch: NavContextMenuPatchCallback = (children, { messageId }) => {
    if (!messageId) return;
    const group = findGroupChildrenByChildId("copy-text", children);
    if (!group) return;
    group.splice(group.findIndex(row => row.id === "copy-text") + 1, 0, {
        id: "vc-hidemessages",
        label: "Hide",
        icon: "icons/Eye.svg",
        onClick: handleHideClick,
    } as Equicord.ContextMenuRow);
};

const userCtxPatch: NavContextMenuPatchCallback = (children, { channelId, userId }) => {
    const dm = findDm(channelId, userId);
    if (!dm || !/^\d+$/.test(dm.id)) return;
    const group = findGroupChildrenByChildId("close-dm", children);
    if (!group) return;
    const dmId = String(dm.id);
    if (isPluginEnabled("PinDMs")) {
        const account = UserStore.getCurrentUser()?.id || "default";
        const categories = Settings.plugins.PinDMs.userBasedCategoryList?.[account];
        if (Array.isArray(categories) && categories.some(category => category?.channels?.includes(dmId))) return;
    }
    group.splice(group.findIndex(row => row.id === "close-dm"), 0, {
        id: "vc-hidemessages-dm",
        label: hiddenChannels.has(dmId) ? "Unhide DM" : "Hide DM",
        icon: "icons/Eye.svg",
        onClick() {
            if (!hiddenChannels.delete(dmId)) hiddenChannels.add(dmId);
            refreshDms();
        },
    } as Equicord.ContextMenuRow);
};

const settings = definePluginSettings({
    hidePopoverButton: {
        type: OptionType.BOOLEAN,
        description: "Hide the hide button in the message popover.",
        default: false,
    },
});

async function clearHiddenMessages() {
    const restore = [...hiddenMessages];
    hiddenMessages.clear();
    hiddenChannels.clear();
    refreshDms();
    shareHidden("HideMessages", []);
    const filtered = await hiddenBy("UserFilter");
    for (const [messageId, { channelId, original }] of restore) {
        updateMessage(channelId, messageId, { ...original, __equicordHidden: filtered.has(messageId) });
    }
}

definePlugin({
    name: "HideMessages",
    description: "Temporarily hide messages and DMs until you restart.",
    tags: ["Chat", "Utility"],
    authors: [EquicordDevs.yash],
    settings,

    contextMenus: {
        "message": messageCtxPatch,
        "user-context": userCtxPatch,
    },

    messagePopoverButton: {
        icon: "icons/Eye.svg",
        render() {
            if (settings.store.hidePopoverButton) return null;
            return {
                label: "Hide",
                icon: "icons/Eye.svg",
                onClick: handleHideClick,
            };
        },
    },

    start() {
        active = true;
        shareHidden("HideMessages", []);
    },

    stop() {
        active = false;
        clearHiddenMessages();
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data) return;
            if (typeof data.id === "string" && hiddenMessages.has(data.id)) return false;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            const hidden = typeof data?.id === "string" ? hiddenMessages.get(data.id) : undefined;
            if (!hidden) return;
            Object.assign(hidden.original, data);
            return false;
        },
    },
});
