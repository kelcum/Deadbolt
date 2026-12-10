import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, ui, stores, messages, native } = equicord;

const SPOILER_RE = /(?<!\\)\|\|([\s\S]+?)(?<!\\)\|\|/g;

function hasSpoilers(content: unknown): content is string {
    return typeof content === "string" && /(?<!\\)\|\|[\s\S]+?(?<!\\)\|\|/.test(content);
}

function revealContent(content: string): string {
    return content.replace(SPOILER_RE, "$1");
}

function hasSpoilerAttachments(msg: Record<string, any> | undefined): boolean {
    return Array.isArray(msg?.attachments)
        && msg.attachments.some((a: any) => typeof a?.filename === "string" && a.filename.startsWith("SPOILER_"));
}

function unspoilerAttachments(attachments: any[]): any[] {
    return attachments.map(a =>
        typeof a?.filename === "string" && a.filename.startsWith("SPOILER_")
            ? { ...a, filename: a.filename.slice("SPOILER_".length) }
            : a,
    );
}

function revealMessageSpoilers(channelId: string, msg: Record<string, any> | undefined): string | null {
    if (!msg) return null;
    const textSpoilers = hasSpoilers(msg.content);
    const attSpoilers = hasSpoilerAttachments(msg);
    if (!textSpoilers && !attSpoilers) return null;
    const patch: Record<string, any> = {};
    const revealed = textSpoilers ? revealContent(msg.content) : String(msg.content ?? "");
    if (textSpoilers) patch.content = revealed;
    if (attSpoilers) patch.attachments = unspoilerAttachments(msg.attachments);
    messages.updateMessage(channelId, String(msg.id), patch);
    return textSpoilers ? revealed : "(unspoilered attachments)";
}

function revealChannelSpoilers(channelId: string): number {
    let count = 0;
    for (const msg of stores.messages(channelId, 100)) {
        if (revealMessageSpoilers(channelId, msg) !== null) {
            count++;
        }
    }
    return count;
}

const cleanups: (() => void)[] = [];

definePlugin({
    name: "RevealAllSpoilers",
    description: "Reveal all spoilers in a message by Ctrl-clicking a spoiler, or in the chat with Ctrl+Shift-click",
    tags: ["Accessibility", "Chat", "Shortcuts", "Utility"],
    authors: [{ name: "whqwert", id: "586239091520176128" }],

    start() {
        cleanups.push(
            ui.messagePopover.add("reveal-message-spoilers", {
                icon: "icons/Eye.svg",
                label: "Reveal Spoilers",
                tooltip: "Reveal all spoilers in this message",
                async onClick(event) {
                    if (!event.channelId) return;
                    const msg = await getContextMessage(event);
                    const revealed = revealMessageSpoilers(event.channelId, msg);
                    if (revealed === null) {
                        native.showToast?.("RevealAllSpoilers: No spoilers in this message.", "info");
                    } else {
                        native.showToast?.("RevealAllSpoilers: Revealed message spoilers.", "success");
                    }
                },
            }),
            ui.contextMenus.add("message", {
                id: "reveal-message-spoilers",
                label: "Reveal Message Spoilers",
                icon: "icons/Eye.svg",
                async onClick(event) {
                    if (!event.channelId) return;
                    const msg = await getContextMessage(event);
                    const revealed = revealMessageSpoilers(event.channelId, msg);
                    if (revealed === null) {
                        native.showToast?.("RevealAllSpoilers: No spoilers in this message.", "info");
                    } else {
                        native.showToast?.("RevealAllSpoilers: Revealed message spoilers.", "success");
                    }
                },
            }),
            ui.contextMenus.add("message", {
                id: "reveal-chat-spoilers",
                label: "Reveal All Chat Spoilers",
                icon: "icons/ChatEye.svg",
                onClick(event) {
                    if (!event.channelId) return;
                    const count = revealChannelSpoilers(event.channelId);
                    native.showToast?.(
                        count > 0
                            ? `RevealAllSpoilers: Revealed spoilers in ${count} message${count === 1 ? "" : "s"}.`
                            : "RevealAllSpoilers: No spoiler messages found in this chat.",
                        count > 0 ? "success" : "info",
                    );
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "unspoiler",
            description: "Reveal all ||spoiler|| blocks in a cached message or the entire chat locally",
            usage: "/unspoiler [messageId|all]",
            execute(ctx) {
                const arg = (ctx.args[0] || "").trim();
                if (arg.toLowerCase() === "all") {
                    const count = revealChannelSpoilers(ctx.channelId);
                    messages.sendBotMessage(
                        ctx.channelId,
                        count > 0
                            ? `RevealAllSpoilers: Revealed spoilers in ${count} message${count === 1 ? "" : "s"}.`
                            : "RevealAllSpoilers: no messages with spoilers found in this channel.",
                    );
                    return { cancel: true };
                }

                const msg = arg
                    ? stores.message(ctx.channelId, arg)
                    : stores.messages(ctx.channelId, 30).slice().reverse().find(m => hasSpoilers(m?.content) || hasSpoilerAttachments(m));
                const revealed = revealMessageSpoilers(ctx.channelId, msg);
                if (revealed === null) {
                    messages.sendBotMessage(ctx.channelId, "RevealAllSpoilers: no message with spoilers found.");
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, `Revealed spoilers: ${revealed}`);
                return { cancel: true };
            },
        },
    ],
});
