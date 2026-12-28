import { refreshMessageDecorations } from "@api/MessageDecorations";
import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const AUTO_MODERATION_ACTION = 24;

const settings = definePluginSettings({
    pronounsFormat: {
        onChange: () => refreshMessageDecorations(),
        type: OptionType.SELECT,
        description: "The format for pronouns to appear in chat",
        options: [
            { label: "Lowercase", value: "LOWERCASE", default: true },
            { label: "Capitalized", value: "CAPITALIZED" },
        ],
    },
    showSelf: {
        onChange: () => refreshMessageDecorations(),
        type: OptionType.BOOLEAN,
        description: "Enable or disable showing pronouns for yourself",
        default: true,
    },
});

let selfId: string | null = null;
let profiles: Record<string, string> = {};
let expires = 0;
const updates = new Map<string, string>();

function reset() {
    profiles = {};
    expires = 0;
    selfId = null;
    updates.clear();
}

migratePluginSettings("UserMessagesPronouns", "PronounDB");

definePlugin({
    name: "UserMessagesPronouns",
    description: "Adds pronouns to chat user messages",
    authors: [Devs.Tyman, Devs.TheKodeToad, Devs.Ven, Devs.Elvyra],
    isVencord: true,
    tags: ["Chat", "Appearance"],
    settings,

    stop: reset,
    renderMessageDecoration({ message, channel }) {
        const author = message.author;
        if (!author?.id || author.bot || author.system || message.type === AUTO_MODERATION_ACTION) return null;
        if (!settings.store.showSelf && author.id === (selfId ?? UserStore.getCurrentUser()?.id)) return null;
        if (Date.now() >= expires) {
            profiles = equicord.stores.profilePronouns();
            expires = Date.now() + 60000;
        }
        const guild = message.guild_id ?? channel?.guild_id;
        const key = guild && `${guild}:${author.id}`;
        const local = key && (updates.get(key) ?? message.member?.pronouns ?? profiles[key]);
        const raw = local?.trim() || (updates.get(author.id) ?? author.pronouns ?? profiles[author.id]);
        const cleaned = raw?.trim().replace(/\n+/g, "");
        if (!cleaned) return null;
        const text = settings.store.pronounsFormat === "LOWERCASE" ? cleaned.toLowerCase() : cleaned;
        return { type: "text", text: "• " + text, tooltip: "Pronouns", color: "muted", size: 12 };
    },

    gateway: {
        READY({ user, user_profile }: Record<string, any>) {
            reset();
            selfId = user?.id ?? null;
            const own = user_profile?.pronouns ?? user?.pronouns;
            if (selfId && typeof own === "string") updates.set(selfId, own);
        },
        USER_UPDATE({ id, pronouns }: Record<string, any>) {
            if (!id || typeof pronouns !== "string") return;
            updates.set(id, pronouns);
            refreshMessageDecorations(id);
        },
        GUILD_MEMBER_UPDATE({ guild_id, user, pronouns }: Record<string, any>) {
            if (!guild_id || !user?.id || typeof pronouns !== "string") return;
            updates.set(`${guild_id}:${user.id}`, pronouns);
            refreshMessageDecorations(user.id);
        },
    },
});
