import type { Emoji, Message, MessageReactionAdd, VoiceChannelEffectSend } from "../shared/discord";

const { OptionType, definePlugin, definePluginSettings, actions, stores } = equicord;

const MOYAI = "🗿";
const MOYAI_URL = "https://github.com/Equicord/Equibored/raw/main/sounds/moyai/moyai.mp3";
const MOYAI_URL_HD = "https://github.com/Equicord/Equibored/raw/main/sounds/moyai/moyai.wav";

const settings = definePluginSettings({
    volume: {
        description: "Volume of the 🗿🗿🗿",
        type: OptionType.SLIDER,
        markers: [0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1],
        default: 0.5,
    },
    quality: {
        description: "Quality of the 🗿🗿🗿",
        type: OptionType.SELECT,
        options: [
            { label: "Normal", value: "Normal", default: true },
            { label: "HD", value: "HD" }
        ],
    },
    ignoreBots: {
        description: "Ignore bots",
        type: OptionType.BOOLEAN,
        default: true
    },
    ignoreBlocked: {
        description: "Ignore blocked users",
        type: OptionType.BOOLEAN,
        default: true
    }
});

definePlugin({
    name: "Moyai",
    authors: [
        { name: "Megumin", id: "545581357812678656" },
        { name: "Nuckyz", id: "235834946571337729" },
    ],
    description: "Plays a 🗿 sound effect whenever a moyai emoji is sent, reacted, or used as a voice effect in your current channel.",
    tags: ["Fun"],
    settings,

    gateway: {
        async MESSAGE_CREATE(message: Message) {
            if (settings.store.ignoreBots && message.author.bot) return;
            if (settings.store.ignoreBlocked && stores.isBlocked(message.author.id)) return;
            if (!message.content) return;
            if (message.channel_id !== actions.getChannelId()) return;

            const moyaiCount = getMoyaiCount(message.content);

            for (let i = 0; i < moyaiCount; i++) {
                boom();
                await new Promise(resolve => setTimeout(resolve, 300));
            }
        },

        MESSAGE_REACTION_ADD({ channel_id, user_id, message_author_id, emoji }: MessageReactionAdd) {
            if (settings.store.ignoreBots && stores.user(user_id)?.bot) return;
            if (settings.store.ignoreBlocked && message_author_id && stores.isBlocked(message_author_id)) return;
            if (channel_id !== actions.getChannelId()) return;

            if (!isMoyai(emoji)) return;

            boom();
        },

        VOICE_CHANNEL_EFFECT_SEND({ emoji }: VoiceChannelEffectSend) {
            if (!emoji?.name) return;
            if (!isMoyai(emoji)) return;

            boom();
        }
    }
});

function isMoyai(emoji: Emoji) {
    const name = emoji.name?.toLowerCase() ?? "";
    return name === MOYAI || name.includes("moyai") || name.includes("moai");
}

function countOccurrences(sourceString: string, subString: string) {
    let i = 0;
    let lastIdx = 0;
    while ((lastIdx = sourceString.indexOf(subString, lastIdx) + 1) !== 0)
        i++;

    return i;
}

function countMatches(sourceString: string, pattern: RegExp) {
    if (!pattern.global)
        throw new Error("pattern must be global");

    let i = 0;
    while (pattern.test(sourceString))
        i++;

    return i;
}

const customMoyaiRe = /<a?:\w*moy?ai\w*:\d{17,20}>/gi;

function getMoyaiCount(message: string) {
    const count = countOccurrences(message, MOYAI)
        + countMatches(message, customMoyaiRe);

    return Math.min(count, 10);
}

function boom() {
    actions.playAudio(settings.store.quality === "HD" ? MOYAI_URL_HD : MOYAI_URL, settings.store.volume)
        .catch(error => equicord.log.error("Could not play the sound:", error));
}
