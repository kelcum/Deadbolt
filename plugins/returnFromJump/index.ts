import { addChatBarButton } from "@api/ChatButtons";
import { ChannelStore, SelectedChannelStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openChannel } from "@utils/native";
import definePlugin from "@utils/types";

const MAX_STEPS = 20;

const stacks = new Map<string, (string | null)[]>();
const returning = new Map<string, string>();
let current: string | null = null;
let lastTarget: string | null = null;
let clicked: Record<string, any> | undefined;
let removeButton: (() => void) | undefined;

function render() {
    removeButton?.();
    removeButton = undefined;
    const steps = current ? stacks.get(current)?.length : 0;
    if (!steps) return;
    removeButton = addChatBarButton("return-from-jump", {
        chat: "main",
        icon: "icons/Retry.svg",
        tooltip: steps > 1 ? `Return to where you were (${steps} steps)` : "Return to where you were",
        onClick: goBack,
    });
}

function goBack() {
    if (!current) return;
    const stack = stacks.get(current);
    if (!stack?.length) return;
    const channel = ChannelStore.getChannel(current);
    const target = stack[stack.length - 1] ?? channel?.last_message_id;
    if (target) returning.set(current, target);
    if (!openChannel?.(current, channel?.guild_id ?? null, target)) return;
    stack.pop();
    lastTarget = null;
    render();
}

definePlugin({
    name: "ReturnFromJump",
    description: "Shows a button in the chat bar after you jump to a reply, search result or pin, so one click takes you back to where you were reading.",
    tags: ["Chat", "Utility"],
    authors: [DeadboltDevs.K3],

    onMessageClick(message) {
        clicked = message;
    },

    gateway: {
        "equicord:channel-select"({ channelId }: { channelId: string; }) {
            if (channelId === current) return;
            current = channelId;
            lastTarget = null;
            render();
        },
        "equicord:message-jump"({ channelId, messageId }: { channelId: string; messageId: string; }) {
            if (channelId !== current) return;
            const from = clicked?.message_reference?.message_id === messageId ? clicked!.id : lastTarget;
            clicked = undefined;
            lastTarget = messageId;
            if (returning.get(channelId) === messageId) {
                returning.delete(channelId);
                return;
            }
            const stack = stacks.get(channelId) ?? [];
            if (stack.length && stack[stack.length - 1] === messageId) stack.pop();
            else if (from !== messageId) stack.push(from);
            stacks.set(channelId, stack.slice(-MAX_STEPS));
            render();
        },
    },

    start() {
        current = SelectedChannelStore.getChannelId();
        render();
    },

    stop() {
        stacks.clear();
        returning.clear();
        current = null;
        lastTarget = null;
        clicked = undefined;
        render();
    },
});
