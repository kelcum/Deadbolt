import { addContextMenuItem } from "@api/ContextMenu";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import { FrecencyStore, GuildStore, MessageStore } from "@api/Stores";
import { Devs, EquicordDevs } from "@utils/constants";
import { confirmAction, openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const ALIAS_KEY = "FavoriteEmojiFirst_aliases";
const UPSTREAM_ALIAS_KEY = "emoji-aliases";
const ALIAS_NAME_RE = /^[a-z0-9_]{2,32}$/;

let aliasMap: Record<string, string> = Object.create(null);
let draftAlias = "";
let draftEmoji = "";
let active = false;
let currentRunId = 0;
const cleanups: (() => void)[] = [];

function normalizeAlias(input: string): string {
    return input.trim().replace(/^:+|:+$/g, "").toLowerCase();
}

function validateAlias(input: string): string | null {
    const normalized = normalizeAlias(input);
    if (!normalized) return "Alias is required.";
    if (!ALIAS_NAME_RE.test(normalized)) {
        return "Alias must be 2-32 characters and only use lowercase letters, numbers, or underscores.";
    }
    return null;
}

function persistAliases(): void {
    void DataStore.set(UPSTREAM_ALIAS_KEY, Object.fromEntries(Object.entries(aliasMap).map(([alias, target]) => {
        const custom = target.match(/^<(a?):([a-zA-Z0-9_]+):(\d+)>$/);
        return [alias, custom
            ? { kind: "custom", id: custom[3], name: custom[2], animated: !!custom[1] }
            : { kind: "unicode", name: target, surrogates: target }];
    })));
}

function expandAliases(content: string): string {
    if (!content || Object.keys(aliasMap).length === 0) return content;
    return content.replace(/<a?:[a-zA-Z0-9_]+:\d+>|:([a-z0-9_]{2,32}):/gi, (full, name?: string) => {
        if (!name) return full;
        const key = name.toLowerCase();
        return Object.hasOwn(aliasMap, key) ? aliasMap[key] : full;
    });
}

function editAlias(target: string, existing?: string) {
    let input = existing ?? "";
    const modal = openModal({
        title: existing ? "Edit alias" : "Set alias",
        size: "sm",
        body: {
            type: "stack",
            gap: 8,
            children: [
                { type: "text", text: target },
                { type: "input", id: "alias", action: "alias", value: input, placeholder: 'Alias, e.g. "sob"' },
            ],
        },
        footer: [{ id: "save", label: "Save", action: "save", variant: "primary" }],
        onAction(action, value) {
            if (action === "alias") input = value ?? "";
            if (action !== "save") return;
            const key = normalizeAlias(input);
            const error = validateAlias(input);
            if (error) return showToast?.(error, "warning");
            if (key !== existing && Object.hasOwn(aliasMap, key) && aliasMap[key] !== target) {
                return showToast?.("Duplicate alias", "warning");
            }
            if (existing && existing !== key) delete aliasMap[existing];
            aliasMap[key] = target;
            persistAliases();
            modal.close();
            showToast?.(`Alias set for ${target}.`, "success");
        },
    });
}

const settings = definePluginSettings({
    aliases: {
        type: OptionType.COMPONENT,
        description: "Manage your emoji aliases.",
        render(): Equicord.UiNode {
            const entries = Object.entries(aliasMap).sort(([a], [b]) => a.localeCompare(b));
            const rows: Equicord.UiNode[] = entries.length > 0
                ? entries.map(([alias, target]) => ({
                    type: "row",
                    gap: 8,
                    justify: "between",
                    children: [
                        { type: "text", text: `:${alias}: → ${target}`, size: 13 },
                        {
                            type: "button",
                            id: `edit-alias-${alias}`,
                            label: "Edit",
                            variant: "secondary",
                            size: "small",
                            action: `edit:${alias}`,
                        },
                        {
                            type: "button",
                            id: `remove-alias-${alias}`,
                            label: "Remove",
                            icon: "icons/Trash.svg",
                            variant: "danger_secondary",
                            size: "small",
                            action: `remove:${alias}`,
                        },
                    ],
                }))
                : [{ type: "text", text: "No aliases set yet.", color: "muted", size: 13 }];

            return {
                type: "stack",
                gap: 8,
                children: [
                    ...rows,
                    { type: "divider" },
                    {
                        type: "row",
                        gap: 6,
                        children: [
                            {
                                type: "input",
                                id: "fav-alias-name",
                                value: draftAlias,
                                placeholder: "alias (2-32 chars)",
                                action: "draftAlias",
                            },
                            {
                                type: "input",
                                id: "fav-alias-emoji",
                                value: draftEmoji,
                                placeholder: "<:name:id> or unicode emoji",
                                action: "draftEmoji",
                            },
                            {
                                type: "button",
                                id: "fav-alias-add",
                                label: "Add",
                                icon: "icons/PlusSmall.svg",
                                variant: "primary",
                                size: "small",
                                action: "add",
                            },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "draftAlias") {
                draftAlias = value ?? "";
                return;
            }
            if (action === "draftEmoji") {
                draftEmoji = value ?? "";
                return;
            }
            if (action === "add") {
                const err = validateAlias(draftAlias);
                if (err) {
                    showToast?.(err, "warning");
                    return;
                }
                const target = draftEmoji.trim();
                if (!target) {
                    showToast?.("Enter an emoji or <:name:id> target.", "warning");
                    return;
                }
                const key = normalizeAlias(draftAlias);
                if (Object.hasOwn(aliasMap, key) && aliasMap[key] !== target) {
                    showToast?.(`Duplicate alias :${key}: already exists.`, "warning");
                    return;
                }
                aliasMap[key] = target;
                draftAlias = "";
                draftEmoji = "";
                persistAliases();
                showToast?.(`Alias set: :${key}: -> ${target}`, "success");
                return;
            }
            if (action.startsWith("edit:")) {
                const key = action.slice(5);
                if (Object.hasOwn(aliasMap, key)) editAlias(aliasMap[key], key);
                return;
            }
            if (action.startsWith("remove:")) {
                const key = action.slice(7);
                if (Object.hasOwn(aliasMap, key)) {
                    delete aliasMap[key];
                    persistAliases();
                    showToast?.(`Removed alias :${key}:`, "success");
                }
            }
        },
    },
    clearAll: {
        type: OptionType.COMPONENT,
        description: "Delete all aliases.",
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "clear-aliases",
                label: "Delete all aliases",
                icon: "icons/Trash.svg",
                variant: "danger",
                size: "small",
                disabled: Object.keys(aliasMap).length === 0,
                action: "clear",
            };
        },
        onAction(action: string) {
            if (action === "clear" && Object.keys(aliasMap).length > 0) {
                confirmAction({
                    title: "Delete all aliases",
                    body: `Are you sure you want to delete all ${Object.keys(aliasMap).length} emoji alias(es)? This cannot be undone.`,
                    confirmText: "Delete all aliases",
                    onConfirm() {
                        aliasMap = Object.create(null);
                        persistAliases();
                        showToast?.("Deleted all emoji aliases.", "success");
                    },
                });
            }
        },
    },
});

definePlugin({
    name: "FavoriteEmojiFirst",
    description: "Puts your favorite emoji first in the emoji autocomplete and also has emoji alias.",
    tags: ["Emotes", "Customisation"],
    authors: [Devs.Aria, Devs.Ven, EquicordDevs.justjxke],
    isVencord: true,
    isModified: true,
    settings,

    async start() {
        active = true;
        const runId = ++currentRunId;
        const saved = await DataStore.get<Record<string, any>>(UPSTREAM_ALIAS_KEY)
            ?? await DataStore.get<Record<string, any>>(ALIAS_KEY);
        if (!active || runId !== currentRunId) return;
        for (const [k, v] of Object.entries(saved ?? {})) {
            if (!ALIAS_NAME_RE.test(k)) continue;
            if (typeof v === "string") aliasMap[k] = v;
            else if (v?.kind === "custom" && v.id && v.name) {
                aliasMap[k] = `<${v.animated ? "a" : ""}:${v.name}:${v.id}>`;
            } else if (v?.kind === "unicode" && (v.surrogates || v.name)) {
                aliasMap[k] = String(v.surrogates || v.name);
            }
        }

        const menuItem = {
            id: "vc-emoji-alias-set",
            label: "Set alias",
            render({ emojiId, selectedText, channelId, messageId }: Equicord.ContextMenuContext) {
                const raw = channelId && messageId ? MessageStore.getMessage(channelId, messageId) : undefined;
                const message = raw?.message_snapshots?.[0]?.message ?? raw;
                const content: string = typeof message?.content === "string" ? message.content : "";
                const targets = new Map<string, string>();
                if (emojiId) {
                    let emoji = message?.reactions?.find((r: any) => r.emoji?.id === emojiId)?.emoji;
                    if (!emoji) {
                        for (const guild of GuildStore.getGuilds()) {
                            emoji = guild.emojis?.find((e: any) => e.id === emojiId);
                            if (emoji) break;
                        }
                    }
                    const token = content.match(/<a?:\w+:\d+>/g)?.find((s: string) => s.endsWith(`:${emojiId}>`));
                    if (emoji?.name) targets.set(emojiId, `<${emoji.animated ? "a" : ""}:${emoji.name}:${emojiId}>`);
                    else if (token) targets.set(emojiId, token);
                } else {
                    const source = selectedText || content;
                    const url = selectedText?.trim().match(/^https:\/\/(?:cdn\.discordapp\.com|media\.discordapp\.net)\/emojis\/(\d{17,20})\.(gif|webp|png)(?:\?\S*)?$/i);
                    if (url) {
                        const [, id, ext] = url;
                        const params = URL.parse(url[0])?.searchParams;
                        const animated = ext === "gif" || params?.get("animated") === "true";
                        const name = params?.get("name")?.replace(/[^a-zA-Z0-9_]/g, "") || `emoji_${id.slice(-4)}`;
                        targets.set(id, `<${animated ? "a" : ""}:${name}:${id}>`);
                    } else {
                        const tokens = /<a?:\w+:(\d+)>|\p{Extended_Pictographic}(?:\uFE0F|\p{Emoji_Modifier}|\u200D\p{Extended_Pictographic})*/gu;
                        for (const [token, id] of source.matchAll(tokens)) targets.set(id ?? token, token);
                    }
                }
                if (!targets.size) return null;
                const favorites = new Set(FrecencyStore.getCurrentValue()?.favoriteEmojis.emojis);
                const items = [...targets].sort(([a], [b]) => Number(favorites.has(b)) - Number(favorites.has(a)))
                    .map(([id, target], index) => {
                        const existing = Object.keys(aliasMap).find(key => aliasMap[key] === target ||
                            (/^\d+$/.test(id) && aliasMap[key].endsWith(`:${id}>`)));
                        const name = target.match(/^<a?:(\w+):\d+>$/)?.[1];
                        return {
                            id: `alias-${index}`,
                            label: existing ? `Edit alias :${existing}:` : `Set alias for ${name ? `:${name}:` : target}`,
                            onClick: () => editAlias(target, existing),
                        };
                    });
                return items.length === 1 ? { label: items[0].label, onClick: items[0].onClick } : { children: items };
            },
        };
        cleanups.push(
            addContextMenuItem("expression-picker", menuItem),
            addContextMenuItem("image-context", menuItem),
            addContextMenuItem("message", menuItem),
            addContextMenuItem("message-actions", menuItem),
            addContextMenuItem("textarea-context", menuItem),
        );
    },

    stop() {
        active = false;
        currentRunId++;
        while (cleanups.length) cleanups.pop()?.();
        aliasMap = Object.create(null);
        draftAlias = "";
        draftEmoji = "";
    },

    onBeforeMessageSend(_channelId, message) {
        if (!message.content) return;
        const next = expandAliases(message.content);
        if (next !== message.content) message.content = next;
    },

    onBeforeMessageEdit(_channelId, _messageId, message) {
        if (!message.content) return;
        const next = expandAliases(message.content);
        if (next !== message.content) message.content = next;
    },
});
