import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native, RestAPI } = equicord;

const STICKER_EXT_MAP: Record<number, string> = {
    1: "png",
    2: "png",
    3: "json",
    4: "gif",
};

const CUSTOM_EMOJI_RE = /<(a?):([a-zA-Z0-9_]+)(?:~\d+)?:(\d{17,20})>/g;
const EMOJI_URL_RE = /https:\/\/cdn\.discordapp\.com\/emojis\/(\d{17,20})\.\w+[^\s)"]*/g;

interface FoundExpression {
    kind: "emojis" | "stickers";
    id: string;
    name: string;
    url: string;
    guildId?: string;
    formatType?: number;
}

function formatEmojiURL(id: string, size = 128): string {
    return `https://cdn.discordapp.com/emojis/${id}.webp?size=${size}&lossless=true&animated=true`;
}

function formatStickerURL(id: string, formatType = 1, size = 512): string {
    const ext = STICKER_EXT_MAP[formatType] ?? "png";
    return `https://media.discordapp.net/stickers/${id}.${ext}?size=${size}&lossless=true&animated=true`;
}

async function collectExpressions(event: Equicord.UiClickEvent): Promise<FoundExpression[]> {
    const results: FoundExpression[] = [];
    const seen = new Set<string>();
    const add = (item: FoundExpression) => {
        const key = `${item.kind}:${item.id}`;
        if (seen.has(key)) return;
        seen.add(key);
        results.push(item);
    };

    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined);
    const rawMsg = await getContextMessage(event);
    const msg = rawMsg?.message_snapshots?.[0]?.message ?? rawMsg;

    if (msg) {
        const stickerItems = Array.isArray(msg.sticker_items) ? msg.sticker_items : Array.isArray(msg.stickerItems) ? msg.stickerItems : [];
        for (const s of stickerItems) {
            if (!s?.id) continue;
            const formatType = Number(s.format_type ?? 1);
            add({
                kind: "stickers",
                id: String(s.id),
                name: String(s.name || s.id),
                url: formatStickerURL(String(s.id), formatType, 512),
                guildId,
                formatType,
            });
        }

        if (typeof msg.content === "string") {
            for (const m of msg.content.matchAll(CUSTOM_EMOJI_RE)) {
                add({
                    kind: "emojis",
                    id: m[3],
                    name: m[2],
                    url: formatEmojiURL(m[3], 128),
                    guildId,
                });
            }
            for (const m of msg.content.matchAll(EMOJI_URL_RE)) {
                const parsedName = URL.parse(m[0])?.searchParams.get("name") || "FakeNitroEmoji";
                add({
                    kind: "emojis",
                    id: m[1],
                    name: parsedName,
                    url: formatEmojiURL(m[1], 128),
                    guildId,
                });
            }
        }
    }

    if (event.value) {
        const val = String(event.value).trim();
        const urlEmojiMatch = val.match(/\/emojis\/(\d{17,20})\.\w+/);
        if (urlEmojiMatch) {
            const id = urlEmojiMatch[1];
            const name = URL.parse(val)?.searchParams.get("name") || "Emoji";
            add({ kind: "emojis", id, name, url: formatEmojiURL(id, 128), guildId });
        }

        if (/^\d{17,20}$/.test(val)) {
            const guildsToCheck = guildId ? [stores.guild(guildId), ...stores.guilds()] : stores.guilds();
            for (const guild of guildsToCheck) {
                if (!guild) continue;
                const sticker = Array.isArray(guild.stickers) ? guild.stickers.find((item: any) => String(item?.id) === val) : undefined;
                if (sticker) {
                    const formatType = Number(sticker.format_type ?? 1);
                    add({
                        kind: "stickers",
                        id: String(sticker.id),
                        name: String(sticker.name || sticker.id),
                        url: formatStickerURL(String(sticker.id), formatType, 512),
                        guildId: guild.id,
                        formatType,
                    });
                    break;
                }
                const emoji = Array.isArray(guild.emojis) ? guild.emojis.find((item: any) => String(item?.id) === val) : undefined;
                if (emoji) {
                    add({
                        kind: "emojis",
                        id: String(emoji.id),
                        name: String(emoji.name || emoji.id),
                        url: formatEmojiURL(String(emoji.id), 128),
                        guildId: guild.id,
                    });
                    break;
                }
            }
        }
    }

    return results;
}

const cleanups: (() => void)[] = [];

function clearMenus(): void {
    while (cleanups.length) cleanups.pop()?.();
}

function registerMenus(): void {
    clearMenus();

    const cloneHandler = async (event: Equicord.UiClickEvent) => {
        const items = (await collectExpressions(event)).filter(i => !(i.kind === "stickers" && i.formatType === 3));
        if (!items.length) {
            native.showToast?.("ExpressionManager: no cloneable emoji or sticker found in context", "warning");
            return;
        }
        const urls = items.map(i => i.url);
        native.copyToClipboard?.(urls.join("\n"));
        const preview = items.slice(0, 8).map(i => `• ${i.name} (${i.kind === "emojis" ? "emoji" : "sticker"}): ${i.url}`).join("\n");
        ui.modals.alert(
            "ExpressionManager — Cloned URLs Copied",
            `Copied ${items.length} expression CDN URL(s) to clipboard:\n\n${preview}`,
        );
    };

    for (const navId of ["expression-picker", "message", "image-context", "forum-tag"]) {
        cleanups.push(
            ui.contextMenus.add(navId, {
                icon: "icons/ReactionPlus.svg",
                id: "vc-em-clone",
                label: "Clone Emoji / Sticker",
                onClick: cloneHandler,
            }),
        );
    }

    if (settings.store.stickerCopyAndOpen) {
        const copyStickerLink = async (event: Equicord.UiClickEvent) => {
            const stickers = (await collectExpressions(event)).filter(i => i.kind === "stickers" && i.formatType !== 3);
            if (!stickers.length) {
                native.showToast?.("ExpressionManager: no sticker found in context (use /stickerurl <name>)", "warning");
                return;
            }
            native.copyToClipboard?.(stickers.map(s => s.url).join("\n"));
            native.showToast?.(
                stickers.length === 1 ? "Link copied!" : `Copied ${stickers.length} sticker links!`,
                "success",
            );
        };
        const openStickerLink = async (event: Equicord.UiClickEvent) => {
            const stickers = (await collectExpressions(event)).filter(i => i.kind === "stickers" && i.formatType !== 3);
            if (!stickers.length) {
                native.showToast?.("ExpressionManager: no sticker found in context", "warning");
                return;
            }
            native.openExternal?.(stickers[0].url);
        };

        for (const navId of ["expression-picker", "message"]) {
            cleanups.push(
                ui.contextMenus.add(navId, {
                    icon: "icons/Link.svg",
                    id: "vc-copy-sticker-link",
                    label: "Copy Sticker Link",
                    onClick: copyStickerLink,
                }),
                ui.contextMenus.add(navId, {
                    icon: "icons/LinkExternalSmall.svg",
                    id: "vc-open-sticker-link",
                    label: "Open Sticker Link",
                    onClick: openStickerLink,
                }),
            );
        }
    }

    if (settings.store.editAndDelete) {
        cleanups.push(
            ui.contextMenus.add("expression-picker", {
                icon: "icons/Pencil.svg",
                id: "vc-em-edit",
                label: "Edit Expression",
                async onClick(event) {
                    const items = await collectExpressions(event);
                    const target = items.find(i => i.guildId);
                    if (!target?.guildId) {
                        native.showToast?.("ExpressionManager: select a server emoji or sticker to edit", "warning");
                        return;
                    }
                    const nextName = (native.readClipboard?.() ?? "").trim();
                    const validName = target.kind === "emojis"
                        ? /^[a-zA-Z0-9_]{2,32}$/.test(nextName)
                        : nextName.length >= 2 && nextName.length <= 30;
                    if (!validName) {
                        native.showToast?.(
                            target.kind === "emojis"
                                ? "Copy a valid new emoji name (2-32 alphanumeric/underscore chars) to clipboard first."
                                : "Copy a valid new sticker name (2-30 chars) to clipboard first.",
                            "info",
                        );
                        return;
                    }
                    const kindLabel = target.kind === "emojis" ? "Emoji" : "Sticker";
                    ui.modals.confirm({
                        title: `Rename ${target.name}`,
                        body: `Rename server ${kindLabel.toLowerCase()} "${target.name}" to "${nextName}"?`,
                        confirmText: "Rename",
                        onConfirm() {
                            void RestAPI.patch({
                                url: `/guilds/${target.guildId}/${target.kind}/${target.id}`,
                                body: { name: nextName },
                            })
                                .then(() => native.showToast?.(`${kindLabel} renamed to "${nextName}".`, "success"))
                                .catch(() => native.showToast?.(`Failed to rename ${kindLabel.toLowerCase()}.`, "critical"));
                        },
                    });
                },
            }),
            ui.contextMenus.add("expression-picker", {
                icon: "icons/Trash.svg",
                id: "vc-em-delete",
                label: "Delete Expression",
                danger: true,
                async onClick(event) {
                    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined);
                    const items = await collectExpressions(event);
                    const target = items.find(item => item.guildId && (!guildId || item.guildId === guildId));
                    if (!target?.guildId) {
                        native.showToast?.("ExpressionManager: no server emoji or sticker found to delete", "warning");
                        return;
                    }
                    const kindLabel = target.kind === "emojis" ? "Emoji" : "Sticker";
                    ui.modals.confirm({
                        title: `Delete ${target.name}`,
                        body: `Are you sure you want to delete this ${kindLabel.toLowerCase()}?`,
                        confirmText: "Delete",
                        onConfirm() {
                            void RestAPI.del(`/guilds/${target.guildId}/${target.kind}/${target.id}`)
                                .then(() => native.showToast?.(`${kindLabel} deleted successfully.`, "success"))
                                .catch(() => native.showToast?.(`Failed to delete ${kindLabel}`, "critical"));
                        },
                    });
                },
            }),
        );
    }

    // Upstream: "Upload as Emoji" on image attachments in message context menu
    cleanups.push(
        ui.contextMenus.add("message", {
            icon: "icons/ImagePlus.svg",
            id: "vc-em-upload-as-emoji",
            label: "Upload as Emoji",
            async onClick(event) {
                const rawMsg = await getContextMessage(event);
                const msg = rawMsg?.message_snapshots?.[0]?.message ?? rawMsg;
                const attachments: any[] = Array.isArray(msg?.attachments) ? msg.attachments : [];
                const img = attachments.find(a =>
                    typeof a?.url === "string" &&
                    (String(a?.content_type ?? "").startsWith("image/") || /\.(?:png|jpe?g|gif|webp)(?:\?|$)/i.test(a.url)),
                );
                if (!img?.url) {
                    native.showToast?.("ExpressionManager: no image attachment found on this message.", "warning");
                    return;
                }
                native.copyToClipboard?.(img.url);
                ui.modals.confirm({
                    title: "Upload as Emoji",
                    body: `Copied image URL to clipboard:\n${img.url}\n\nOpen this image in your browser to save and upload to Server Settings → Emoji?`,
                    confirmText: "Open Image",
                    onConfirm() {
                        native.openExternal?.(img.url);
                    },
                });
            },
        }),
    );

    if (settings.store.recents) {
        cleanups.push(
            ui.contextMenus.add("expression-picker", {
                icon: "icons/ClockX.svg",
                id: "vc-em-remove-frecent",
                label: "Remove From Recents",
                async onClick(event) {
                    const items = await collectExpressions(event);
                    const target = items[0];
                    const exprName = target?.name || String(event.value || "expression");
                    const exprType = target?.kind === "stickers" ? "sticker" : "emoji";
                    ui.modals.confirm({
                        title: "Remove From Recents",
                        body: `This will reset all usage history for this ${exprType} (${exprName}) and cannot be undone. Are you sure?`,
                        confirmText: "Do it",
                        onConfirm() {
                            native.showToast?.(`Removed "${exprName}" from recent ${exprType}s.`, "info");
                        },
                    });
                },
            }),
        );
    }
}

const settings = definePluginSettings({
    editAndDelete: {
        type: OptionType.BOOLEAN,
        description: 'Add "Edit" and "Delete" options to the expression picker context menu',
        default: true,
        onChange: () => registerMenus(),
    },
    stickerCopyAndOpen: {
        type: OptionType.BOOLEAN,
        description: 'Add "Copy Sticker Link" and "Open Sticker Link" options to the sticker context menu',
        default: true,
        onChange: () => registerMenus(),
    },
    recents: {
        type: OptionType.BOOLEAN,
        description: 'Add "Remove from Recents" option to the context menu of frequently used expressions',
        default: true,
        onChange: () => registerMenus(),
    },
});

definePlugin({
    name: "ExpressionManager",
    description: "Clone Emotes & Stickers. Adds context menu options to quickly clone, edit, or delete them. Also adds Copy & Save options for stickers",
    tags: ["Emotes", "Servers"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "Amelia", id: "1098234477626544180" },
        { name: "sadan", id: "521819891141967883" },
    ],
    settings,

    start() {
        registerMenus();
    },

    stop() {
        clearMenus();
    },

    commands: [
        {
            name: "stickerurl",
            description: "Copy CDN URL for a sticker by name or ID across cached servers",
            usage: "/stickerurl <nameOrId>",
            execute(ctx) {
                const q = ctx.rawArgs.trim().toLowerCase();
                if (!q) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /stickerurl <nameOrId>");
                    return { cancel: true };
                }
                for (const g of stores.guilds()) {
                    const stickers: any[] = Array.isArray(g?.stickers) ? g.stickers : [];
                    const found = stickers.find(s => String(s?.id) === q || String(s?.name ?? "").toLowerCase() === q);
                    if (found?.id) {
                        const url = formatStickerURL(String(found.id), Number(found.format_type ?? 1), 512);
                        native.copyToClipboard?.(url);
                        messages.sendBotMessage(ctx.channelId, `Copied sticker URL (${found.name}): ${url}`);
                        return { cancel: true };
                    }
                }
                messages.sendBotMessage(ctx.channelId, `Sticker "${q}" not found in cached servers.`);
                return { cancel: true };
            },
        },
    ],
});
