import { addContextMenuItem } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { GuildStore } from "@api/Stores";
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

definePlugin({
    name: "CopyEmojiMarkdown",
    description: "Allows you to copy emojis as formatted string (<:blobcatcozy:1026533070955872337>)",
    tags: ["Emotes", "Utility"],
    authors: [Devs.HappyEnderman, Devs.Vishnya],
    isVencord: true,
    settings,

    contextMenus: {
        message(children, { selectedText }) {
            const text = selectedText?.trim();
            if (!text || text.length > 128) return;
            const alias = /^:([a-z0-9_+-]+):$/i.exec(text)?.[1].toLowerCase();
            const name = alias ?? equicord.native.shortcodeForEmoji?.(text);
            if (!name) return;
            const emoji = alias ? equicord.native.emojiForShortcode?.(name) : text;
            if (!emoji) return;
            children.push([{
                id: "copy-selected-emoji",
                label: "Copy Emoji Markdown",
                onClick() {
                    if (copyToClipboard?.(settings.store.copyUnicode ? emoji : `:${name}:`)) {
                        showToast?.("Copied emoji markdown.", "success");
                    }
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
                    const markdown = `<${emoji.animated ? "a" : ""}:${emoji.name.replace(/~\d+$/, "")}:${emojiId}>`;
                    return {
                        onClick() {
                            if (copyToClipboard?.(markdown)) showToast?.("Success! Copied emoji markdown.", "success");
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
