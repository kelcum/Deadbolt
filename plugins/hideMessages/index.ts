import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, messages, native, stores } = equicord;

const DM_TOGGLE_ID = "vc-hidemessages-dm-toggle";

const hiddenMessages = new Map<string, { channelId: string; original: Record<string, unknown>; }>();
const hiddenChannels = new Set<string>();
const cleanups: (() => void)[] = [];
let removePopover: (() => void) | null = null;
let removeDmToggle: (() => void) | null = null;
let showHiddenDms = false;
let active = false;

function dmToggleMeta() {
    const hasHiddenDms = hiddenChannels.size > 0;
    const label = !hasHiddenDms
        ? "No Hidden DMs"
        : showHiddenDms
            ? `Hide Hidden DMs (${hiddenChannels.size})`
            : `Show Hidden DMs (${hiddenChannels.size})`;
    return {
        icon: showHiddenDms ? "icons/Eye.svg" : "icons/EyeSlash.svg",
        tooltip: label,
        active: hasHiddenDms && !showHiddenDms,
        color: hasHiddenDms ? (showHiddenDms ? "default" : "brand") : "muted",
    };
}

function syncDmToggle() {
    if (!active) return;
    if (!removeDmToggle) {
        removeDmToggle = ui.headerBar.add(DM_TOGGLE_ID, {
            location: "channeltoolbar",
            ...dmToggleMeta(),
            onClick() {
                if (!hiddenChannels.size) {
                    native.showToast?.("No hidden DMs.", "info");
                    return;
                }
                showHiddenDms = !showHiddenDms;
                syncDmToggle();
                native.showToast?.(
                    showHiddenDms
                        ? `Showing ${hiddenChannels.size} hidden DM(s).`
                        : `Hiding ${hiddenChannels.size} hidden DM(s).`,
                    "info",
                );
            },
        });
    } else {
        ui.headerBar.update(DM_TOGGLE_ID, dmToggleMeta());
    }
}

async function hideMessage(event: { channelId?: string; messageId?: string; }): Promise<string> {
    const { channelId, messageId } = event;
    if (!channelId || !messageId) return "Select a message first.";
    if (hiddenMessages.has(messageId)) return "This message is already hidden.";
    const original = (await getContextMessage(event)) ?? { id: messageId, channel_id: channelId };
    if (!active) return "HideMessages is disabled.";
    if (hiddenMessages.has(messageId)) return "This message is already hidden.";
    hiddenMessages.set(messageId, { channelId, original });
    messages.updateMessage(channelId, messageId, {
        __equicordHidden: true,
        content: "[Hidden Message]",
        attachments: [],
        embeds: [],
        components: [],
        sticker_items: [],
        message_snapshots: [],
    });
    return "Temporarily hid message until restart.";
}

function handleHideClick(event: Equicord.UiClickEvent) {
    void hideMessage(event).then(result => {
        if (active) native.showToast?.(result, "info");
    });
}

function toggleDmChannel(channelId: string): boolean {
    if (hiddenChannels.has(channelId)) {
        hiddenChannels.delete(channelId);
        if (!hiddenChannels.size) showHiddenDms = false;
        syncDmToggle();
        return false;
    }
    hiddenChannels.add(channelId);
    syncDmToggle();
    return true;
}

function syncPopoverButton() {
    removePopover?.();
    removePopover = null;
    if (!active || settings.store.hidePopoverButton) return;
    removePopover = ui.messagePopover.add("hide-message", {
        icon: "icons/EyeSlash.svg",
        tooltip: "Hide",
        label: "Hide",
        onClick: handleHideClick,
    });
}

const settings = definePluginSettings({
    hidePopoverButton: {
        type: OptionType.BOOLEAN,
        description: "Hide the hide button in the message popover.",
        default: false,
        onChange: syncPopoverButton,
    },
});

function clearHiddenMessages() {
    for (const [messageId, { channelId, original }] of hiddenMessages) {
        messages.updateMessage(channelId, messageId, { ...original, __equicordHidden: false });
    }
    hiddenMessages.clear();
    hiddenChannels.clear();
    showHiddenDms = false;
    syncDmToggle();
}

definePlugin({
    name: "HideMessages",
    description: "Temporarily hide messages and DMs until you restart.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "yash", id: "889150838658977874" }],
    settings,

    start() {
        active = true;
        cleanups.push(
            ui.contextMenus.add("message", {
                icon: "icons/EyeSlash.svg",
                id: "vc-hidemessages",
                label: "Hide",
                onClick: handleHideClick,
            }),
            ui.contextMenus.add("user-context", {
                icon: "icons/EyeSlash.svg",
                id: "vc-hidemessages-dm",
                label: "Hide DM",
                onClick(event) {
                    const isUserDm = (candidate: Record<string, any> | undefined, uid: string): boolean =>
                        Boolean(
                            candidate?.type === 1
                            && (candidate.recipient_ids?.includes(uid)
                                || candidate.recipients?.some((user: { id: string; }) => String(user.id) === uid)),
                        );
                    const channel = event.channelId ? stores.channel(event.channelId) : undefined;
                    const dm = event.userId
                        ? (isUserDm(channel, event.userId)
                            ? channel
                            : stores.channels().find(candidate => isUserDm(candidate, event.userId!)))
                        : (channel?.type === 1 ? channel : undefined);
                    if (!dm) {
                        native.showToast?.("No direct message channel in context.", "warning");
                        return;
                    }
                    const isHidden = toggleDmChannel(String(dm.id));
                    native.showToast?.(isHidden ? "Temporarily hid DM until restart." : "Unhid DM.", "info");
                },
            }),
        );
        syncPopoverButton();
        syncDmToggle();
    },

    stop() {
        active = false;
        removePopover?.();
        removePopover = null;
        removeDmToggle?.();
        removeDmToggle = null;
        while (cleanups.length) cleanups.pop()?.();
        clearHiddenMessages();
    },

    gatewayBefore: {
        MESSAGE_CREATE(data: Record<string, any>) {
            if (!data) return;
            if (typeof data.id === "string" && hiddenMessages.has(data.id)) return false;
            if (!showHiddenDms && typeof data.channel_id === "string" && hiddenChannels.has(data.channel_id)) return false;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            const hidden = typeof data?.id === "string" ? hiddenMessages.get(data.id) : undefined;
            if (!hidden) return;
            Object.assign(hidden.original, data);
            return false;
        },
        TYPING_START(data: Record<string, any>) {
            if (!showHiddenDms && typeof data?.channel_id === "string" && hiddenChannels.has(data.channel_id)) return false;
        },
    },
});
