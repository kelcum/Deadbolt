import { playAudio } from "@api/AudioPlayer";
import { definePluginSettings } from "@api/Settings";
import { GuildStore, RelationshipStore, SelectedChannelStore, UserStore, WindowStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const MOYAI = "🗿";
const MOYAI_URL = "https://github.com/Equicord/Equibored/raw/main/sounds/moyai/moyai.mp3";
const MOYAI_URL_HD = "https://github.com/Equicord/Equibored/raw/main/sounds/moyai/moyai.wav";
const MOYAI_NAME_RE = /moy?ai/i;
const CUSTOM_MOYAI_RE = /<a?:\w*moy?ai\w*:\d{17,20}>/gi;

const blockedUsers = new Set<string>();
const customMoyaiIds = new Set<string>();
const pendingTimers = new Set<number>();

function isBlockedUser(userId: string | undefined): boolean {
    if (!userId) return false;
    if (blockedUsers.has(userId)) return true;
    const rel = RelationshipStore.getRelationship(userId);
    return rel?.type === 2;
}

function isMoyaiEmoji(emoji: { name?: string; id?: string } | null | undefined): boolean {
    if (!emoji) return false;
    if (emoji.name === MOYAI) return true;
    if (typeof emoji.name === "string" && MOYAI_NAME_RE.test(emoji.name)) return true;
    if (typeof emoji.id === "string" && customMoyaiIds.has(emoji.id)) return true;
    return false;
}

function boom(): void {
    if (!settings.store.triggerWhenUnfocused && !WindowStore.isFocused()) return;
    const url = settings.store.quality === "HD" ? MOYAI_URL_HD : MOYAI_URL;
    const parsed = Number(settings.store.volume);
    const vol = Number.isFinite(parsed) ? Math.max(0, Math.min(1, parsed)) : 0.5;
    playAudio(url, { volume: vol * 100 });
}

function countOccurrences(haystack: string, needle: string): number {
    let count = 0;
    let idx = 0;
    while ((idx = haystack.indexOf(needle, idx)) !== -1) {
        count++;
        idx += needle.length;
    }
    return count;
}

function getMoyaiCount(content: string): number {
    let hits = countOccurrences(content, MOYAI);
    const customMatches = content.match(CUSTOM_MOYAI_RE);
    if (customMatches) hits += customMatches.length;
    return Math.min(hits, 10);
}

function clearTimers(): void {
    for (const id of pendingTimers) clearTimeout(id);
    pendingTimers.clear();
}

const settings = definePluginSettings({
    volume: {
        description: "Volume of the 🗿🗿🗿",
        type: OptionType.SLIDER,
        markers: [0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1],
        stickToMarkers: false,
        default: 0.5,
    },
    quality: {
        description: "Quality of the 🗿🗿🗿",
        type: OptionType.SELECT,
        options: [
            { label: "Normal", value: "Normal", default: true },
            { label: "HD", value: "HD" },
        ],
    },
    triggerWhenUnfocused: {
        description: "Trigger the 🗿 even when the window is unfocused",
        type: OptionType.BOOLEAN,
        default: true,
    },
    ignoreBots: {
        description: "Ignore bots",
        type: OptionType.BOOLEAN,
        default: true,
    },
    ignoreBlocked: {
        description: "Ignore blocked users",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

definePlugin({
    name: "Moyai",
    description: "Plays a 🗿 sound effect whenever a moyai emoji is sent, reacted, or used as a voice effect in your current channel.",
    authors: [Devs.Megu, Devs.Nuckyz],
    tags: ["Fun"],
    settings,

    start() {
        blockedUsers.clear();
        customMoyaiIds.clear();
        for (const rel of RelationshipStore.getBlocked()) {
            const id = rel?.id ?? rel?.user?.id;
            if (typeof id === "string") blockedUsers.add(id);
        }
        for (const g of GuildStore.getGuilds()) {
            if (!Array.isArray(g?.emojis)) continue;
            for (const e of g.emojis) {
                if (typeof e?.id === "string" && typeof e?.name === "string" && MOYAI_NAME_RE.test(e.name)) {
                    customMoyaiIds.add(e.id);
                }
            }
        }
    },

    stop() {
        clearTimers();
        blockedUsers.clear();
        customMoyaiIds.clear();
    },

    gateway: {
        READY(data: { relationships?: { id?: string; type?: number; user?: { id?: string } }[]; guilds?: { emojis?: { id?: string; name?: string }[] }[] }) {
            blockedUsers.clear();
            customMoyaiIds.clear();
            if (Array.isArray(data?.relationships)) {
                for (const r of data.relationships) {
                    const id = r?.id ?? r?.user?.id;
                    if (r?.type === 2 && typeof id === "string") blockedUsers.add(id);
                }
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (!Array.isArray(g?.emojis)) continue;
                    for (const e of g.emojis) {
                        if (typeof e?.id === "string" && typeof e?.name === "string" && MOYAI_NAME_RE.test(e.name)) {
                            customMoyaiIds.add(e.id);
                        }
                    }
                }
            }
        },
        RELATIONSHIP_ADD(r: { id?: string; type?: number; user?: { id?: string } }) {
            const id = r?.id ?? r?.user?.id;
            if (typeof id === "string") {
                if (r.type === 2) blockedUsers.add(id);
                else blockedUsers.delete(id);
            }
        },
        RELATIONSHIP_UPDATE(r: { id?: string; type?: number; user?: { id?: string } }) {
            const id = r?.id ?? r?.user?.id;
            if (typeof id === "string") {
                if (r.type === 2) blockedUsers.add(id);
                else blockedUsers.delete(id);
            }
        },
        RELATIONSHIP_REMOVE(r: { id?: string; user?: { id?: string } }) {
            const id = r?.id ?? r?.user?.id;
            if (typeof id === "string") blockedUsers.delete(id);
        },
        GUILD_CREATE(g: { emojis?: { id?: string; name?: string }[] }) {
            if (!Array.isArray(g?.emojis)) return;
            for (const e of g.emojis) {
                if (typeof e?.id === "string" && typeof e?.name === "string" && MOYAI_NAME_RE.test(e.name)) {
                    customMoyaiIds.add(e.id);
                }
            }
        },
        GUILD_EMOJIS_UPDATE(data: { emojis?: { id?: string; name?: string }[] }) {
            if (!Array.isArray(data?.emojis)) return;
            for (const e of data.emojis) {
                if (typeof e?.id === "string" && typeof e?.name === "string" && MOYAI_NAME_RE.test(e.name)) {
                    customMoyaiIds.add(e.id);
                }
            }
        },
        MESSAGE_CREATE(msg: { channel_id?: string; author?: { id?: string; bot?: boolean }; content?: string }) {
            if (settings.store.ignoreBots && msg?.author?.bot) return;
            if (settings.store.ignoreBlocked && isBlockedUser(msg?.author?.id)) return;
            const content = typeof msg?.content === "string" ? msg.content : "";
            if (!content) return;
            if (msg.channel_id !== SelectedChannelStore.getChannelId()) return;
            const hits = getMoyaiCount(content);
            for (let i = 0; i < hits; i++) {
                if (i === 0) {
                    boom();
                } else {
                    const timerId = setTimeout(() => {
                        pendingTimers.delete(timerId);
                        boom();
                    }, i * 300);
                    pendingTimers.add(timerId);
                }
            }
        },
        MESSAGE_REACTION_ADD(data: { channel_id?: string; user_id?: string; message_author_id?: string; emoji?: { name?: string; id?: string } }) {
            if (settings.store.ignoreBots && data?.user_id && UserStore.getUser(data.user_id)?.bot) return;
            if (settings.store.ignoreBlocked && isBlockedUser(data?.message_author_id)) return;
            if (data?.channel_id !== SelectedChannelStore.getChannelId()) return;
            if (isMoyaiEmoji(data?.emoji)) boom();
        },
        VOICE_CHANNEL_EFFECT_SEND(data: { emoji?: { name?: string; id?: string } }) {
            if (isMoyaiEmoji(data?.emoji)) boom();
        },
    },
});
