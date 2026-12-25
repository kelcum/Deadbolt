import { addContextMenuItem } from "@api/ContextMenu";
import { isPluginEnabled } from "@api/PluginManager";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings, migratePluginSettings, Settings } from "@api/Settings";
import { ChannelStore, FrecencyStore, GuildStore, MessageStore, PermissionStore, UserStore } from "@api/Stores";
import { Devs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    reactionCount: {
        description: "Number of reactions (0-42)",
        type: OptionType.NUMBER,
        default: 5,
        min: 0,
        max: 42,
    },
    frequentEmojis: {
        description: "Use frequently used emojis instead of favorite emojis",
        type: OptionType.BOOLEAN,
        default: true,
    },
    rows: {
        description: "Rows of quick reactions to display",
        type: OptionType.SLIDER,
        default: 2,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
        stickToMarkers: true,
    },
    columns: {
        description: "Columns of quick reactions to display",
        type: OptionType.SLIDER,
        default: 4,
        markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
        stickToMarkers: true,
    },
    compactMode: {
        description: "Scales the buttons to 75% of their original scale, whilst increasing the inner emoji to 125% scale. Emojis will be 93.75% of the original size. Recommended to have a minimum of 5 columns",
        type: OptionType.BOOLEAN,
        default: false,
    },
    scroll: {
        description: "Enable scrolling the list of emojis",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

migratePluginSettings("MoreQuickReactions", "BetterQuickReact");

const defaults = "👍 ❤️ 😂 🎉 😢 🔥 👀 💀 🙏 🤔 😭 😍 👏 ✅ ❌ 💯 🤣 😮 🥳 😎 😅 🤝 🫡 🥹 💜 😬 😌 👍🏻 🚀 😱 😴 🤯 👋 🤗 😇 😆 🤷 🙃 🤩 🫶 😡 👎".split(" ");
const usage = new Map<string, number>();
let removeMenu: (() => void) | undefined;
let picker: Equicord.CustomModalHandle | undefined;
let generation = 0;

async function openPicker(channelId: string, messageId: string) {
    const token = ++generation;
    const { reactionCount, columns, rows, compactMode, scroll, frequentEmojis } = settings.store;
    const count = Math.min(42, Math.floor(reactionCount));
    if (count < 1 || MessageStore.getMessage(channelId, messageId)?.deleted) return;
    const channel = ChannelStore.getChannel(channelId);
    if (!channel || (channel.guild_id && !PermissionStore.can(PermissionsBits.READ_MESSAGE_HISTORY, channel))) return;
    const choices = new Set<string>();
    if (!frequentEmojis) {
        const favorites = await FrecencyStore.load().catch(() => undefined);
        if (generation !== token) return;
        const guilds = GuildStore.getGuilds();
        for (const key of favorites?.favoriteEmojis.emojis ?? []) {
            if (/^\d+$/.test(key)) {
                for (const guild of guilds) {
                    const emoji = guild.emojis?.find((e: any) => e.id === key);
                    if (!emoji?.name || emoji.available === false) continue;
                    choices.add(emoji.name + ":" + key);
                    break;
                }
            } else {
                const value = equicord.native.emojiForShortcode?.(key) ?? (/[^\x00-\x7f]/.test(key) ? key : undefined);
                if (value) choices.add(value);
            }
        }
    }
    for (const [emoji] of [...usage].sort((a, b) => b[1] - a[1])) choices.add(emoji);
    for (const emoji of defaults) choices.add(emoji);
    const width = Math.max(1, Math.min(12, Math.floor(columns)));
    const height = Math.max(1, Math.min(16, Math.floor(rows)));
    const emojis = [...choices].slice(0, scroll ? count : Math.min(count, width * height));
    const children: Equicord.UiNode[] = [];
    const gap = compactMode ? 2 : 6;
    for (let i = 0; i < emojis.length; i += width) {
        children.push({
            type: "row", gap,
            children: emojis.slice(i, i + width).map((value, j) => {
                const [name, id] = value.split(":");
                const action = "pick-" + (i + j);
                return {
                    type: "button", id: action, action, label: id ? "" : name,
                    image: id ? `https://cdn.discordapp.com/emojis/${id}.webp?size=48` : undefined,
                    imageSize: compactMode ? 18 : 20, tooltip: name, size: compactMode ? "small" : "medium",
                };
            }),
        });
    }
    picker?.close();
    const canBurst = isPluginEnabled("SuperReactionTweaks") && Number(UserStore.getCurrentUser()?.premium_type ?? 0) > 0;
    let burst = canBurst && (Settings.plugins.SuperReactionTweaks?.superReactByDefault ?? true);
    const grid: Equicord.UiNode = scroll && children.length > height
        ? { type: "scroll", height: height * (compactMode ? 30 : 42), gap, children }
        : { type: "stack", gap, children };
    const modal = picker = openModal({
        title: "Quick Reactions",
        body: canBurst ? {
            type: "stack", gap, children: [
                { type: "switch", id: "burst", label: "Super Reaction", value: burst, action: "burst" },
                grid,
            ],
        } : grid,
        async onAction(action, value) {
            if (picker !== modal) return;
            if (canBurst && action === "burst") {
                burst = value === "true";
                return;
            }
            if (!action.startsWith("pick-")) return;
            const emoji = emojis[Number(action.slice(5))];
            const message = MessageStore.getMessage(channelId, messageId);
            if (!emoji || message?.deleted) return;
            const existing = message?.reactions?.find((r: any) => (r.emoji.id ? r.emoji.name + ":" + r.emoji.id : r.emoji.name) === emoji);
            if (!existing && channel.guild_id && !PermissionStore.can(PermissionsBits.ADD_REACTIONS, channel)) {
                showToast?.("You can't add reactions here.", "danger");
                return;
            }
            modal.close();
            const path = `/channels/${channelId}/messages/${messageId}/reactions/${encodeURIComponent(emoji)}`;
            try {
                if (burst ? existing?.me_burst : existing?.me) await RestAPI.del(path + (burst ? "/1/@me" : "/@me"));
                else await RestAPI.put(path + (burst ? "/@me?type=1" : "/@me"));
            } catch {
                showToast?.("Could not update the reaction.", "danger");
            }
        },
        onClose() { if (picker === modal) picker = undefined; },
    });
}

definePlugin({
    name: "MoreQuickReactions",
    description: "Improves the quick react buttons in the message context menu.",
    tags: ["Emotes", "Reactions", "Customisation", "Shortcuts"],
    authors: [Devs.Ven, Devs.Sqaaakoi, Devs.iamme],
    isVencord: true,
    isModified: true,
    settings,

    messagePopoverButton: {
        icon: "icons/ReactionPlus.svg",
        render(message) {
            if (message.deleted || settings.store.reactionCount < 1) return null;
            return { label: "Quick Reactions", onClick: () => void openPicker(message.channel_id, message.id) };
        },
    },

    start() {
        removeMenu = addContextMenuItem("message", {
            id: "quick-reactions", label: "Quick Reactions", after: ["Add Reaction"],
            render: ({ messageId, channelId }) => messageId && channelId && settings.store.reactionCount > 0
                && !MessageStore.getMessage(channelId, messageId)?.deleted ? {} : null,
            onClick({ channelId, messageId }) {
                if (channelId && messageId) void openPicker(channelId, messageId);
            },
        });
    },

    stop() {
        generation++;
        removeMenu?.();
        picker?.close();
        picker = undefined;
        usage.clear();
    },

    gateway: {
        READY() {
            generation++;
            picker?.close();
            usage.clear();
        },
        MESSAGE_REACTION_ADD({ user_id, emoji }) {
            if (!user_id || user_id !== UserStore.getCurrentUser()?.id || !emoji?.name) return;
            const key = emoji.id ? emoji.name + ":" + emoji.id : emoji.name;
            if (!usage.has(key) && usage.size >= 200) usage.delete(usage.keys().next().value!);
            usage.set(key, (usage.get(key) ?? 0) + 1);
        },
    },
});
