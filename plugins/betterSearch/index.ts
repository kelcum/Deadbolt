const { definePlugin, stores, messages, RestAPI } = equicord;

interface CustomFilterSpec {
    key: string;
    queryKey: string;
    validate: RegExp;
    normalize?(raw: string): string;
    parse(raw: string): string | number | boolean;
}

const BOOL_RE = /^(true|false)$/i;
const WORD_RE = /^[^\s]+$/;
const SLOP_RE = /^(?:[0-9]|[1-9][0-9]|100)$/;
const ID_RE = /^\d{17,20}$/;

const parseTrimmed = (raw: string) => raw.trim();
const parseBoolean = (raw: string) => raw.trim().toLowerCase() === "true";
const parseNumber = (raw: string) => Number(raw.trim());
const stripMention = (raw: string) => {
    const trimmed = raw.trim();
    const m = trimmed.match(/^<(?:@!?|@&|#)(\d{17,20})>$/);
    return m ? m[1] : trimmed;
};

const CUSTOM_FILTERS: readonly CustomFilterSpec[] = [
    { key: "includeNsfw", queryKey: "include_nsfw", validate: BOOL_RE, parse: parseBoolean },
    { key: "repliedToMessageId", queryKey: "replied_to_message_id", validate: ID_RE, normalize: stripMention, parse: parseTrimmed },
    { key: "repliedToUserId", queryKey: "replied_to_user_id", validate: ID_RE, normalize: stripMention, parse: parseTrimmed },
    { key: "mentionsRoleId", queryKey: "mentions_role_id", validate: ID_RE, normalize: stripMention, parse: parseTrimmed },
    { key: "mentionEveryone", queryKey: "mention_everyone", validate: BOOL_RE, parse: parseBoolean },
    { key: "embedType", queryKey: "embed_type", validate: WORD_RE, parse: parseTrimmed },
    { key: "embedProvider", queryKey: "embed_provider", validate: WORD_RE, parse: parseTrimmed },
    { key: "commandId", queryKey: "command_id", validate: ID_RE, normalize: stripMention, parse: parseTrimmed },
    { key: "commandName", queryKey: "command_name", validate: WORD_RE, parse: parseTrimmed },
    { key: "slop", queryKey: "slop", validate: SLOP_RE, parse: parseNumber },
    { key: "from", queryKey: "author_id", validate: ID_RE, normalize: stripMention, parse: parseTrimmed },
    { key: "in", queryKey: "channel_id", validate: ID_RE, normalize: stripMention, parse: parseTrimmed },
    { key: "has", queryKey: "has", validate: WORD_RE, parse: parseTrimmed },
    { key: "pinned", queryKey: "pinned", validate: BOOL_RE, parse: parseBoolean },
];

const FILTER_MAP = new Map<string, CustomFilterSpec>();
for (const f of CUSTOM_FILTERS) {
    FILTER_MAP.set(f.key.toLowerCase(), f);
    FILTER_MAP.set(f.queryKey.toLowerCase(), f);
}

function parseSearchInput(raw: string): {
    params: Record<string, string | number | boolean>;
    content: string;
    errors: string[];
    allChannels: boolean;
} {
    const params: Record<string, string | number | boolean> = {};
    const remaining: string[] = [];
    const errors: string[] = [];
    let allChannels = false;

    for (const token of raw.trim().split(/\s+/)) {
        if (!token) continue;
        const colon = token.indexOf(":");
        if (colon > 0 && colon < token.length - 1) {
            const key = token.slice(0, colon).toLowerCase();
            const rawVal = token.slice(colon + 1);
            if ((key === "in" || key === "channel_id") && (rawVal.toLowerCase() === "all" || rawVal === "*")) {
                allChannels = true;
                continue;
            }
            const spec = FILTER_MAP.get(key);
            if (spec) {
                const val = spec.normalize ? spec.normalize(rawVal) : rawVal;
                if (spec.validate.test(val)) {
                    params[spec.queryKey] = spec.parse(val);
                } else {
                    errors.push(`Invalid value for ${spec.key}: "${rawVal}"`);
                }
                continue;
            }
        }
        remaining.push(token);
    }

    return { params, content: remaining.join(" "), errors, allChannels };
}

definePlugin({
    name: "BetterSearch",
    description: "Allows you to use channel message search options that aren't normally available",
    authors: [{ name: "theo", id: "1081551899397992509" }],

    commands: [
        {
            name: "search",
            description: "Search messages with extended Discord search filters (includeNsfw, slop, embedType, embedProvider, repliedToMessageId, repliedToUserId, mentionsRoleId, mentionEveryone, commandId, commandName)",
            usage: "/search [filter:value ...] [query]",
            execute(ctx) {
                const raw = ctx.rawArgs.trim();
                if (!raw) {
                    messages.sendBotMessage(
                        ctx.channelId,
                        "Usage: /search [filters...] [query]\nFilters: includeNsfw, repliedToMessageId, repliedToUserId, mentionsRoleId, mentionEveryone, embedType, embedProvider, commandId, commandName, slop",
                    );
                    return { cancel: true };
                }

                const { params, content, errors, allChannels } = parseSearchInput(raw);
                if (errors.length) {
                    messages.sendBotMessage(ctx.channelId, `BetterSearch: ${errors.join("; ")}`);
                    return { cancel: true };
                }

                const guildId = stores.channel(ctx.channelId)?.guild_id;
                const url = guildId
                    ? `/guilds/${guildId}/messages/search`
                    : `/channels/${ctx.channelId}/messages/search`;

                const query: Record<string, string | number | boolean> = { ...params };
                if (guildId && !allChannels && query.channel_id === undefined) {
                    query.channel_id = ctx.channelId;
                }
                if (content) {
                    query.content = content;
                }

                void RestAPI.get({ url, query })
                    .then(res => {
                        const groups: any[] = Array.isArray(res.body?.messages) ? res.body.messages : [];
                        const total = typeof res.body?.total_results === "number" ? res.body.total_results : groups.length;
                        const lines = groups.slice(0, 5).map(g => {
                            const hit = Array.isArray(g) ? (g.find((m: any) => m?.hit) ?? g[0]) : g;
                            const author = hit?.author?.global_name || hit?.author?.username || "?";
                            const preview = String(hit?.content || (hit?.embeds?.length ? "[embed]" : hit?.attachments?.length ? "[attachment]" : "")).slice(0, 90);
                            return `• ${author}: ${preview}`;
                        });
                        messages.sendBotMessage(
                            ctx.channelId,
                            lines.length
                                ? `Search results for "${raw}" (${total} total):\n${lines.join("\n")}`
                                : `No results for "${raw}".`,
                        );
                    })
                    .catch(() => {
                        messages.sendBotMessage(ctx.channelId, `BetterSearch: search failed for "${raw}".`);
                    });
                return { cancel: true };
            },
        },
    ],
});
