import { addContextMenuItem } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { GuildStore, MessageStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    copyUnicode: {
        type: OptionType.BOOLEAN,
        description: "Copy the raw unicode character instead of :name: for default emojis (👽)",
        default: true,
    },
});

const cleanups: (() => void)[] = [];

function customMarkdown(name: string, id: string, animated: boolean) {
    return `<${animated ? "a" : ""}:${name.replace(/~\d+$/, "")}:${id}>`;
}

function copyMarkdown(markdown: string) {
    if (copyToClipboard?.(markdown)) showToast?.("Copied emoji markdown.", "success");
}

definePlugin({
    name: "CopyEmojiMarkdown",
    description: "Allows you to copy emojis as formatted string (<:blobcatcozy:1026533070955872337>)",
    tags: ["Emotes", "Utility"],
    authors: [Devs.HappyEnderman, Devs.Vishnya],
    isVencord: true,
    settings,

    contextMenus: {
        message(children, { selectedText, channelId, messageId }) {
            const text = selectedText?.trim();
            if (!text || text.length > 128) return;
            const alias = /^:([a-z0-9_+-]+(?:~\d+)?):$/i.exec(text)?.[1];
            const name = alias?.toLowerCase() ?? equicord.native.shortcodeForEmoji?.(text) ?? "";
            const emoji = alias ? equicord.native.emojiForShortcode?.(name) ?? "" : text;
            const raw = /^<(a?):(\w+(?:~\d+)?):(\d{1,20})>$/.exec(text);
            let custom = raw && customMarkdown(raw[2], raw[3], !!raw[1]);
            if (alias && !emoji && channelId && messageId) {
                const content = MessageStore.getMessage(channelId, messageId)?.content ?? "";
                for (const match of content.matchAll(/<(a?):(\w+(?:~\d+)?):(\d{1,20})>/g)) {
                    if (match[2] !== alias) continue;
                    const candidate = customMarkdown(match[2], match[3], !!match[1]);
                    if (custom && custom !== candidate) return;
                    custom = candidate;
                }
            }
            if (!custom && (!name || !emoji)) return;
            children.push([{
                id: "copy-selected-emoji",
                label: "Copy Emoji Markdown",
                onClick() {
                    copyMarkdown(custom || (settings.store.copyUnicode ? emoji : `:${name}:`));
                },
            }]);
        },
    },

    start() {
        cleanups.push(addContextMenuItem("expression-picker", {
            icon: "icons/Copy.svg",
            id: "vc-copy-emoji-markdown",
            label: "Copy Emoji Markdown",
            render({ emojiId }) {
                if (!emojiId) return null;
                for (const guild of GuildStore.getGuilds()) {
                    if (!Array.isArray(guild.emojis)) continue;
                    const emoji = guild.emojis.find((item: any) => String(item?.id) === emojiId);
                    if (!emoji?.name) continue;
                    const markdown = customMarkdown(emoji.name, emojiId, emoji.animated);
                    return {
                        onClick() {
                            copyMarkdown(markdown);
                        },
                    };
                }
                return null;
            },
        }));
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
