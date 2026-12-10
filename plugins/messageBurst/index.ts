import { ChannelType } from "../shared/discord";
import { removeCancelledSend } from "../shared/messages";

const { OptionType, definePlugin, definePluginSettings, messages, stores, log } = equicord;

function shouldEdit(channel: Equicord.RawChannel | undefined, message: Equicord.RawMessage, timePeriod: number, shouldMergeWithAttachment: boolean) {
    let should = true;

    if (channel?.type === ChannelType.GroupDm) {
        if (channel.name === message.content) {
            should = false;
        }
    }

    if (message.author.id !== stores.currentUser()?.id) {
        should = false;
    }

    if (message.attachments?.length > 0 && !shouldMergeWithAttachment) {
        should = false;
    }

    const timestamp = new Date(message.timestamp);
    const now = new Date();

    if ((now.getTime() - timestamp.getTime()) > (timePeriod * 1000)) {
        should = false;
    }

    return {
        should: should,
        content: message.content
    };
}

const settings = definePluginSettings({
    timePeriod: {
        type: OptionType.NUMBER,
        description: "The duration of bursts (in seconds).",
        default: 3
    },
    shouldMergeWithAttachment: {
        type: OptionType.BOOLEAN,
        description: "Should the message be merged if the last message has an attachment?",
        default: false
    },
    useSpace: {
        type: OptionType.BOOLEAN,
        description: "Whether to add a space between messages when merging instead of new lines.",
        default: false
    }
});

definePlugin({
    name: "MessageBurst",
    description: "Merges messages sent within a time period with your previous sent message if no one else sends a message before you.",
    tags: ["Chat"],
    authors: [{ name: "port", id: "1318383159645311009" }],
    settings,
    onBeforeMessageSend(channelId, message) {
        const lastMessage = stores.messages(channelId).at(-1);

        if (!lastMessage) {
            return;
        }

        const channel = stores.channel(channelId);

        const { should, content } = shouldEdit(channel, lastMessage, settings.store.timePeriod, settings.store.shouldMergeWithAttachment);

        if (should) {
            const separator = settings.store.useSpace ? " " : "\n";
            const newContent = content + separator + message.content;

            messages.edit(channelId, lastMessage.id, {
                content: newContent,
            }).catch(error => log.error("Could not merge the message:", error));

            setTimeout(removeCancelledSend, 0, channelId, message.nonce);
            return { cancel: true };
        }
    },
});
