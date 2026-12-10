import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, native } = equicord;

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "NoUnblockToJump",
    description: "Allows you to jump to messages of blocked or ignored users and likely spammers without unblocking them",
    tags: ["Utility"],
    authors: [{ name: "rini", id: "0" }],

    start() {
        removeMenu = ui.contextMenus.add("message", {
            icon: "icons/ArrowAngleRightDown.svg",
            id: "vc-jump-without-unblocking",
            label: "Jump Without Unblocking",
            async onClick(event) {
                const channelId = event.channelId;
                const messageId = event.messageId;
                if (!channelId || !messageId) {
                    native.showToast?.("NoUnblockToJump: no target message selected.", "warning");
                    return;
                }
                if (!native.openExternal) {
                    native.showToast?.("NoUnblockToJump: external navigation is unavailable on this build.", "warning");
                    return;
                }
                const srcMsg = await getContextMessage(event);
                const ref = srcMsg?.message_reference;
                const targetCid = String(ref?.channel_id || channelId);
                const targetMid = String(ref?.message_id || messageId);
                const fallbackGuildId = targetCid === channelId ? event.guildId : undefined;
                const guildId = String(ref?.guild_id || stores.channel(targetCid)?.guild_id || fallbackGuildId || "@me");
                native.openExternal(`discord://-/channels/${guildId}/${targetCid}/${targetMid}`);
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },
});
