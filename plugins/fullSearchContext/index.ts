import { native } from "@api/Native";
import { RestAPI } from "@api/RestAPI";
import { stores } from "@api/Stores";
import { ui } from "@api/UI";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

const cleanups: (() => void)[] = [];

async function resolveMessage(channelId: string, messageId: string): Promise<Record<string, any> | undefined> {
    return stores.message(channelId, messageId) ?? await RestAPI.get<Record<string, any>[]>({
        url: `/channels/${channelId}/messages`,
        query: { around: messageId, limit: 1 },
    }).then(response => response.body?.find(message => message.id === messageId)).catch(() => undefined);
}

definePlugin({
    name: "FullSearchContext",
    description: "Makes the message context menu in message search results have all options you'd expect",
    tags: ["Utility"],
    authors: [Devs.Ven, Devs.Aria],

    start() {
        cleanups.push(
            ui.contextMenus.add("message-actions", {
                icon: "icons/Id.svg",
                id: "vc-full-search-copy-author-id",
                label: "Copy Author ID",
                async onClick(event) {
                    const msg = event.channelId && event.messageId
                        ? await resolveMessage(event.channelId, event.messageId)
                        : undefined;
                    const authorId = msg?.author?.id || event.userId;
                    if (!authorId) {
                        native.showToast?.("FullSearchContext: no author ID available", "warning");
                        return;
                    }
                    native.copyToClipboard?.(String(authorId));
                    native.showToast?.(`Copied Author ID: ${authorId}`, "success");
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
