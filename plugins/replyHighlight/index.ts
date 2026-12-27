import { MessageStore } from "@api/Stores";
import { registerStyle, unregisterStyle } from "@api/Styles";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

const ID = "ReplyHighlight";
const LOOK = "box-shadow:inset 3px 0 0 var(--brand-500);background:color-mix(in srgb,var(--brand-500) 10%,transparent)";

let hovered: string | undefined;

function clear() {
    hovered = undefined;
    unregisterStyle(ID);
}

function repliedTo(message: Record<string, any> | undefined): string | undefined {
    const ref = message?.message_reference;
    return ref?.type === 1 ? undefined : ref?.message_id;
}

definePlugin({
    name: ID,
    description: "Hover a message to highlight the message it replies to and every reply to it.",
    tags: ["Chat"],
    authors: [DeadboltDevs.K3],

    gateway: {
        "equicord:message-hover"({ channelId, messageId, hovered: entered }: { channelId: string; messageId: string; hovered: boolean; }) {
            if (!entered) {
                if (hovered === messageId) clear();
                return;
            }
            if (hovered === messageId) return;
            clear();
            hovered = messageId;
            const ref = repliedTo(MessageStore.getMessage(channelId, messageId));
            const targets = [...MessageStore.getMessages(channelId)].filter(m => repliedTo(m) === messageId).map(m => m.id);
            if (ref) targets.push(ref);
            if (targets.length) registerStyle(ID, `${targets.map(id => `#message-content-${id}`).join(",")}{${LOOK}}`);
        },
        "equicord:channel-select": clear,
    },

    stop: clear,
});
