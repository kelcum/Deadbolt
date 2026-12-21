import { addContextMenuItem } from "@api/ContextMenu";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { GuildStore, PermissionStore } from "@api/Stores";
import { copyToClipboard, readClipboard } from "@utils/clipboard";
import { Devs, PermissionsBits } from "@utils/constants";
import { confirmAction, showAlert } from "@utils/modal";
import { openExternal, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { getContextMessage } from "../viewRaw/messageContext";

const STICKER_EXT_MAP: Record<number, string> = {
    1: "png",
    2: "png",
    3: "json",
    4: "gif",
};

interface FoundExpression {
    kind: "emojis" | "stickers";
    id: string;
    name: string;
    url: string;
    guildId: string;
    formatType: number;
}

const expressions = new WeakMap<Equicord.ContextMenuContext, FoundExpression | null>();

function expressionAction(run: (target: FoundExpression) => void, mode: "all" | "clone" | "sticker" = "all") {
    return (context: Equicord.ContextMenuContext) => {
        const { emojiId, stickerId } = context;
        const id = stickerId ?? emojiId;
        if (!id || (mode === "sticker" && !stickerId)) return null;
        if (!expressions.has(context)) {
            expressions.set(context, null);
            const kind = stickerId ? "stickers" : "emojis";
            for (const guild of GuildStore.getGuilds()) {
                if (!Array.isArray(guild[kind])) continue;
                const item = guild[kind].find((entry: any) => String(entry?.id) === id);
                if (!item) continue;
                const formatType = Number(item.format_type ?? 1);
                const url = stickerId
                    ? `https://media.discordapp.net/stickers/${id}.${STICKER_EXT_MAP[formatType] ?? "png"}?size=512&lossless=true&animated=true`
                    : `https://cdn.discordapp.com/emojis/${id}.webp?size=128&lossless=true&animated=true`;
                expressions.set(context, { kind, id, name: item.name || id, url, guildId: guild.id, formatType });
                break;
            }
        }
        const target = expressions.get(context);
        if (!target || (mode !== "all" && target.formatType === 3)) return null;
        return { onClick: () => run(target) };
    };
}

const cleanups: (() => void)[] = [];

function clearMenus(): void {
    while (cleanups.length) cleanups.pop()?.();
}

function registerMenus(): void {
    clearMenus();

    cleanups.push(
        addContextMenuItem("expression-picker", {
            icon: "icons/ReactionPlus.svg",
            id: "vc-em-clone",
            label: "Clone Emoji / Sticker",
            render: expressionAction(target => {
                if (copyToClipboard?.(target.url)) showAlert("ExpressionManager", `Copied the link for ${target.name}.\n${target.url}`);
            }, "clone"),
        }),
    );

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
                render: expressionAction(target => {
                    if (!PermissionStore.can(PermissionsBits.MANAGE_GUILD_EXPRESSIONS, GuildStore.getGuild(target.guildId))) return;
                    const nextName = (readClipboard?.() ?? "").trim();
                    const validName = target.kind === "emojis"
                        ? /^[a-zA-Z0-9_]{2,32}$/.test(nextName)
                        : nextName.length >= 2 && nextName.length <= 30;
                    if (!validName) {
                        showToast?.(
                            target.kind === "emojis"
                                ? "Copy a valid new emoji name (2-32 alphanumeric/underscore chars) to clipboard first."
                                : "Copy a valid new sticker name (2-30 chars) to clipboard first.",
                            "info",
                        );
                        return;
                    }
                    const kindLabel = target.kind === "emojis" ? "Emoji" : "Sticker";
                    confirmAction({
                        title: `Rename ${target.name}`,
                        body: `Rename server ${kindLabel.toLowerCase()} "${target.name}" to "${nextName}"?`,
                        confirmText: "Rename",
                        onConfirm() {
                            void RestAPI.patch({
                                url: `/guilds/${target.guildId}/${target.kind}/${target.id}`,
                                body: { name: nextName },
                            })
                                .then(() => showToast?.(`${kindLabel} renamed to "${nextName}".`, "success"))
                                .catch(() => showToast?.(`Failed to rename ${kindLabel.toLowerCase()}.`, "critical"));
                        },
                    });
                }),
            }),
            addContextMenuItem("expression-picker", {
                icon: "icons/Trash.svg",
                id: "vc-em-delete",
                label: "Delete Expression",
                danger: true,
                render: expressionAction(target => {
                    if (!PermissionStore.can(PermissionsBits.MANAGE_GUILD_EXPRESSIONS, GuildStore.getGuild(target.guildId))) return;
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
                }),
            }),
        );
    }

    // Upstream: "Upload as Emoji" on image attachments in message context menu
    cleanups.push(
        addContextMenuItem("message", {
            icon: "icons/ImagePlus.svg",
            id: "vc-em-upload-as-emoji",
            label: "Upload as Emoji",
            render(context) {
                if (!context.attachmentId || !context.messageId || !context.channelId) return null;
                return {
                    async onClick() {
                        const rawMsg = await getContextMessage(context);
                        const msg = rawMsg?.message_snapshots?.[0]?.message ?? rawMsg;
                        const attachments: any[] = Array.isArray(msg?.attachments) ? msg.attachments : [];
                        const img = attachments.find(a =>
                            String(a?.id) === context.attachmentId && typeof a?.url === "string" &&
                            (String(a?.content_type ?? "").startsWith("image/") || /\.(?:png|jpe?g|gif|webp)(?:\?|$)/i.test(a.url)),
                        );
                        if (!img?.url) {
                            showToast?.("ExpressionManager: no image attachment found on this message.", "warning");
                            return;
                        }
                        copyToClipboard?.(img.url);
                        confirmAction({
                            title: "Upload as Emoji",
                            body: `Copied image URL to clipboard:\n${img.url}\n\nOpen this image in your browser to save and upload to Server Settings → Emoji?`,
                            confirmText: "Open Image",
                            onConfirm() {
                                openExternal?.(img.url);
                            },
                        });
                    },
                };
            },
        }),
    );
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
