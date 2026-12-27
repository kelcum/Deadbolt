import { addContextMenuItem } from "@api/ContextMenu";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, MessageStore, PermissionStore, SelectedChannelStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { Devs, PermissionsBits } from "@utils/constants";
import { confirmAction, openModal } from "@utils/modal";
import { openExternal, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { getContextMessage } from "../viewRaw/messageContext";

const STICKER_EXT_MAP: Record<number, string> = {
    1: "png",
    2: "png",
    3: "json",
    4: "gif",
};

const CUSTOM_EMOJI_RE = /<(a?):(\w+):(\d{17,20})>|https:\/\/cdn\.discordapp\.com\/emojis\/(\d{17,20})\.[\w?&=%-]*/g;

interface FoundExpression {
    kind: "emojis" | "stickers";
    id: string;
    name: string;
    url: string;
    guildId?: string;
    formatType: number;
}

const expressions = new WeakMap<Equicord.ContextMenuContext, FoundExpression | null>();

function formatEmojiUrl(id: string): string {
    return `https://cdn.discordapp.com/emojis/${id}.webp?size=128&lossless=true&animated=true`;
}

function formatStickerUrl(id: string, formatType: number): string {
    return `https://media.discordapp.net/stickers/${id}.${STICKER_EXT_MAP[formatType] ?? "png"}?size=512&lossless=true&animated=true`;
}

function extractMessageEmojis(msg: Record<string, any> | undefined): { id: string; name: string; }[] {
    if (!msg) return [];
    const found = new Map<string, string>();
    const content = typeof msg.content === "string" ? msg.content : "";
    for (const match of content.matchAll(CUSTOM_EMOJI_RE)) {
        const id = match[3] || match[4];
        if (!id || found.has(id)) continue;
        const name = match[2] || URL.parse(match[0])?.searchParams.get("name") || `emoji_${id.slice(-4)}`;
        found.set(id, name);
    }
    if (Array.isArray(msg.reactions)) {
        for (const r of msg.reactions) {
            const id = r?.emoji?.id ? String(r.emoji.id) : "";
            if (id && !found.has(id)) found.set(id, String(r.emoji.name || `emoji_${id.slice(-4)}`));
        }
    }
    return [...found.entries()].map(([id, name]) => ({ id, name }));
}

function extractMessageStickers(msg: Record<string, any> | undefined): { id: string; name: string; formatType: number; }[] {
    if (!msg || !Array.isArray(msg.sticker_items)) return [];
    const out: { id: string; name: string; formatType: number; }[] = [];
    for (const s of msg.sticker_items) {
        const id = s?.id ? String(s.id) : "";
        const formatType = Number(s?.format_type ?? 1);
        if (!id || formatType === 3) continue;
        out.push({ id, name: String(s.name || id), formatType });
    }
    return out;
}

function openExpressionModal(url: string, name: string, target?: FoundExpression) {
    const sticker = target?.kind === "stickers";
    const guilds = target ? [] : GuildStore.getGuilds().filter(guild =>
        PermissionStore.can(PermissionsBits.CREATE_GUILD_EXPRESSIONS, guild),
    );
    const current = ChannelStore.getChannel(SelectedChannelStore.getChannelId() ?? "")?.guild_id;
    let guildId = target?.guildId ?? guilds.find(guild => guild.id === current)?.id ?? guilds[0]?.id;
    let saving = false;
    const children: Equicord.UiNode[] = [{ type: "image", src: url, size: 96 }];
    if (!target) {
        children.push({
            type: "select",
            id: "guild",
            action: "guild",
            value: guildId ?? "",
            options: guilds.map(guild => ({ label: guild.name, value: guild.id })),
        });
    }
    children.push({ type: "input", id: "name", action: "name", value: name, placeholder: "Name" });
    const modal = openModal({
        title: sticker ? "Edit Sticker" : target ? "Edit Emoji" : "Upload as Emoji",
        body: { type: "stack", gap: 8, children },
        footer: [{ label: target ? "Save" : "Upload", action: "save", variant: "primary" }],
        async onAction(action, value) {
            if (saving) return;
            if (action === "name") name = (value ?? "").trim();
            if (action === "guild") guildId = value;
            if (action !== "save") return;
            const guild = guildId && GuildStore.getGuild(guildId);
            if (!guild || !PermissionStore.can(target ? PermissionsBits.MANAGE_GUILD_EXPRESSIONS : PermissionsBits.CREATE_GUILD_EXPRESSIONS, guild)) {
                showToast?.("Select a server where you can manage this expression.", "danger");
                return;
            }
            if (sticker ? name.length < 2 || name.length > 30 : !/^[a-zA-Z0-9_]{2,32}$/.test(name)) {
                showToast?.(sticker ? "Invalid sticker name." : "Invalid emoji name.", "danger");
                return;
            }
            saving = true;
            try {
                if (target?.guildId) {
                    await RestAPI.patch({ url: `/guilds/${target.guildId}/${target.kind}/${target.id}`, body: { name } });
                } else {
                    const response = await fetch(url);
                    const type = response.headers.get("content-type")?.split(";")[0];
                    if (!response.ok || !type || !/^image\/(png|jpeg|gif|webp)$/.test(type)) throw new Error("Invalid image.");
                    const bytes = await response.bytes();
                    let binary = "";
                    for (let i = 0; i < bytes.length; i += 8192) binary += String.fromCharCode(...bytes.subarray(i, i + 8192));
                    await RestAPI.post({ url: `/guilds/${guildId}/emojis`, body: { name, image: `data:${type};base64,${btoa(binary)}` } });
                }
                showToast?.(target ? "Expression updated." : "Emoji uploaded!", "success");
                modal.close();
            } catch (error) {
                showToast?.(String(error), "critical");
            } finally {
                saving = false;
            }
        },
    });
}

function expressionAction(run: (target: FoundExpression) => void, mode: "edit" | "delete" | "clone" | "sticker") {
    return (context: Equicord.ContextMenuContext) => {
        const { emojiId, stickerId } = context;
        const id = stickerId ?? emojiId;
        if (!id || (mode === "sticker" && !stickerId)) return null;
        if (!expressions.has(context)) {
            const kind = stickerId ? "stickers" : "emojis";
            let resolved: FoundExpression | null = null;
            for (const guild of GuildStore.getGuilds()) {
                if (!Array.isArray(guild[kind])) continue;
                const item = guild[kind].find((entry: any) => String(entry?.id) === id);
                if (!item) continue;
                const formatType = Number(item.format_type ?? 1);
                resolved = {
                    kind,
                    id,
                    name: item.name || id,
                    url: stickerId ? formatStickerUrl(id, formatType) : formatEmojiUrl(id),
                    guildId: guild.id,
                    formatType,
                };
                break;
            }
            if (!resolved) {
                resolved = {
                    kind,
                    id,
                    name: stickerId ? `sticker_${id.slice(-4)}` : `emoji_${id.slice(-4)}`,
                    url: stickerId ? formatStickerUrl(id, 1) : formatEmojiUrl(id),
                    formatType: 1,
                };
            }
            expressions.set(context, resolved);
        }
        const target = expressions.get(context);
        if (!target || (mode === "sticker" && target.formatType === 3)) return null;
        if (mode === "clone" && stickerId) return null;
        if (mode === "edit" || mode === "delete") {
            if (!target.guildId || !PermissionStore.can(PermissionsBits.MANAGE_GUILD_EXPRESSIONS, GuildStore.getGuild(target.guildId))) return null;
            return { label: (mode === "edit" ? "Edit " : "Delete ") + (stickerId ? "Sticker" : "Emoji"), onClick: () => run(target) };
        }
        return { onClick: () => run(target) };
    };
}

const cleanups: (() => void)[] = [];

function clearMenus(): void {
    while (cleanups.length) cleanups.pop()?.();
}

function registerMenus(): void {
    clearMenus();

    for (const nav of ["expression-picker", "image-context"]) {
        cleanups.push(addContextMenuItem(nav, {
            icon: "icons/ReactionPlus.svg",
            id: "vc-em-clone",
            label: "Clone Emoji",
            render: expressionAction(target => openExpressionModal(target.url, target.name), "clone"),
        }));
    }

    if (settings.store.stickerCopyAndOpen) {
        cleanups.push(
            addContextMenuItem("expression-picker", {
                icon: "icons/Link.svg",
                id: "vc-copy-sticker-link",
                label: "Copy Sticker Link",
                render: expressionAction(target => {
                    if (copyToClipboard?.(target.url)) showToast?.("Link copied!", "success");
                }, "sticker"),
            }),
            addContextMenuItem("expression-picker", {
                icon: "icons/LinkExternalSmall.svg",
                id: "vc-open-sticker-link",
                label: "Open Sticker Link",
                render: expressionAction(target => {
                    openExternal?.(target.url);
                }, "sticker"),
            }),
        );
    }

    if (settings.store.editAndDelete) {
        cleanups.push(
            addContextMenuItem("expression-picker", {
                icon: "icons/Pencil.svg",
                id: "vc-em-edit",
                label: "Edit Expression",
                render: expressionAction(target => openExpressionModal(target.url, target.name, target), "edit"),
            }),
            addContextMenuItem("expression-picker", {
                icon: "icons/Trash.svg",
                id: "vc-em-delete",
                label: "Delete Expression",
                danger: true,
                render: expressionAction(target => {
                    if (!target.guildId || !PermissionStore.can(PermissionsBits.MANAGE_GUILD_EXPRESSIONS, GuildStore.getGuild(target.guildId))) return;
                    const kindLabel = target.kind === "emojis" ? "Emoji" : "Sticker";
                    confirmAction({
                        title: `Delete ${target.name}`,
                        body: `Are you sure you want to delete this ${kindLabel.toLowerCase()}?`,
                        confirmText: "Delete",
                        onConfirm() {
                            void RestAPI.del(`/guilds/${target.guildId}/${target.kind}/${target.id}`)
                                .then(() => showToast?.(`${kindLabel} deleted successfully.`, "success"))
                                .catch(() => showToast?.(`Failed to delete ${kindLabel}`, "critical"));
                        },
                    });
                }, "delete"),
            }),
        );
    }

    cleanups.push(
        addContextMenuItem("message", {
            icon: "icons/ReactionPlus.svg",
            id: "vc-em-msg-clone-emoji",
            label: "Clone Emoji",
            render(context) {
                if (!context.channelId || !context.messageId) return null;
                const raw = MessageStore.getMessage(context.channelId, context.messageId);
                const msg = raw?.message_snapshots?.[0]?.message ?? raw;
                const emojis = extractMessageEmojis(msg);
                if (!emojis.length) return null;
                if (emojis.length === 1) {
                    const [e] = emojis;
                    return {
                        label: `Clone :${e.name}:`,
                        onClick: () => openExpressionModal(formatEmojiUrl(e.id), e.name),
                    };
                }
                return {
                    label: "Clone Emoji",
                    children: emojis.map(e => ({
                        id: `vc-em-msg-clone-${e.id}`,
                        label: `:${e.name}:`,
                        onClick: () => openExpressionModal(formatEmojiUrl(e.id), e.name),
                    })),
                };
            },
        }),
    );

    if (settings.store.stickerCopyAndOpen) {
        cleanups.push(
            addContextMenuItem("message", {
                icon: "icons/Link.svg",
                id: "vc-em-msg-copy-sticker",
                label: "Copy Sticker Link",
                render(context) {
                    if (!context.channelId || !context.messageId) return null;
                    const raw = MessageStore.getMessage(context.channelId, context.messageId);
                    const msg = raw?.message_snapshots?.[0]?.message ?? raw;
                    const stickers = extractMessageStickers(msg);
                    if (!stickers.length) return null;
                    const first = stickers[0];
                    return {
                        onClick() {
                            if (copyToClipboard?.(formatStickerUrl(first.id, first.formatType))) {
                                showToast?.("Link copied!", "success");
                            }
                        },
                    };
                },
            }),
            addContextMenuItem("message", {
                icon: "icons/LinkExternalSmall.svg",
                id: "vc-em-msg-open-sticker",
                label: "Open Sticker Link",
                render(context) {
                    if (!context.channelId || !context.messageId) return null;
                    const raw = MessageStore.getMessage(context.channelId, context.messageId);
                    const msg = raw?.message_snapshots?.[0]?.message ?? raw;
                    const stickers = extractMessageStickers(msg);
                    if (!stickers.length) return null;
                    const first = stickers[0];
                    return {
                        onClick() {
                            openExternal?.(formatStickerUrl(first.id, first.formatType));
                        },
                    };
                },
            }),
        );
    }

    for (const nav of ["message", "image-context"]) {
        cleanups.push(addContextMenuItem(nav, {
            icon: "icons/ImagePlus.svg",
            id: "vc-em-upload-as-emoji",
            label: "Upload as Emoji",
            render(context) {
                const { attachmentId, messageId } = context;
                if (nav === "image-context" && !attachmentId) return null;
                const channelId = context.channelId ?? SelectedChannelStore.getChannelId();
                if (!channelId || (!attachmentId && !messageId)) return null;
                const findImage = (raw?: Record<string, any>) => {
                    const message = raw?.message_snapshots?.[0]?.message ?? raw;
                    return message?.attachments?.find((item: any) =>
                        (!attachmentId || item?.id === attachmentId)
                        && typeof item?.url === "string"
                        && (String(item.content_type ?? "").startsWith("image/") || /\.(?:png|jpe?g|gif|webp)(?:\?|$)/i.test(item.url)),
                    );
                };
                const cached = messageId ? MessageStore.getMessage(channelId, messageId) : undefined;
                let image = findImage(cached);
                if (!messageId) {
                    for (const message of MessageStore.getMessages(channelId)) {
                        image = findImage(message);
                        if (image) break;
                    }
                }
                if (!image && (cached || !messageId || !attachmentId)) return null;
                return {
                    async onClick() {
                        const img = image ?? findImage(await getContextMessage({ channelId, messageId }));
                        if (!img) {
                            showToast?.("Image attachment unavailable.", "warning");
                            return;
                        }
                        const name = String(img.filename ?? "").replace(/\.[^.]+$/, "").replace(/[^a-zA-Z0-9_]/g, "_").slice(0, 32) || "emoji";
                        openExpressionModal(img.url, name);
                    },
                };
            },
        }));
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
        disabled: true,
    },
});

definePlugin({
    name: "ExpressionManager",
    description: "Clone Emotes & Stickers. Adds context menu options to quickly clone, edit, or delete them. Also adds Copy & Save options for stickers",
    tags: ["Emotes", "Servers"],
    searchTerms: ["StickerCloner", "ExpressionCloner", "EmoteCloner", "EmojiCloner"],
    authors: [Devs.Ven, Devs.Nuckyz, Devs.scattagain, Devs.sadan],
    isVencord: true,
    settings,

    start() {
        registerMenus();
    },

    stop() {
        clearMenus();
    },
});
