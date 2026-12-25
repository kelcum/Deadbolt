import { updateMessage } from "@api/MessageUpdater";

export function createMessageDisplay() {
    const displayed = new Map<string, { channelId: string; original: string; text: string; }>();

    function restore(messageId: string) {
        const item = displayed.get(messageId);
        if (!item) return;
        updateMessage(item.channelId, messageId, { __equicordDisplayContent: { original: item.original, text: item.original } });
        displayed.delete(messageId);
    }

    return {
        set(channelId: string, messageId: string, original: string, text: string) {
            const previous = displayed.get(messageId);
            if (previous && previous.original !== original) displayed.delete(messageId);
            if (text === original) return restore(messageId);
            if (previous && previous.original === original && previous.text === text) return;
            if (!displayed.has(messageId) && displayed.size >= 32) restore(displayed.keys().next().value!);
            if (updateMessage(channelId, messageId, { __equicordDisplayContent: { original, text } })) {
                displayed.set(messageId, { channelId, original, text });
            }
        },
        restoreAll() {
            for (const id of displayed.keys()) restore(id);
        },
        gateway: {
            READY() { displayed.clear(); },
            MESSAGE_DELETE({ id }: { id: string; }) { displayed.delete(id); },
            MESSAGE_DELETE_BULK({ ids }: { ids?: string[]; }) {
                for (const id of ids ?? []) displayed.delete(id);
            },
        },
    };
}
