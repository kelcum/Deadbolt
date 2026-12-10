const { OptionType, definePlugin, definePluginSettings, stores, messages, ui } = equicord;

const PERMISSION_NAMES: readonly [bigint, string][] = [
    [1n << 0n, "CREATE_INSTANT_INVITE"],
    [1n << 1n, "KICK_MEMBERS"],
    [1n << 2n, "BAN_MEMBERS"],
    [1n << 3n, "ADMINISTRATOR"],
    [1n << 4n, "MANAGE_CHANNELS"],
    [1n << 5n, "MANAGE_GUILD"],
    [1n << 6n, "ADD_REACTIONS"],
    [1n << 7n, "VIEW_AUDIT_LOG"],
    [1n << 8n, "PRIORITY_SPEAKER"],
    [1n << 9n, "STREAM"],
    [1n << 10n, "VIEW_CHANNEL"],
    [1n << 11n, "SEND_MESSAGES"],
    [1n << 12n, "SEND_TTS_MESSAGES"],
    [1n << 13n, "MANAGE_MESSAGES"],
    [1n << 14n, "EMBED_LINKS"],
    [1n << 15n, "ATTACH_FILES"],
    [1n << 16n, "READ_MESSAGE_HISTORY"],
    [1n << 17n, "MENTION_EVERYONE"],
    [1n << 18n, "USE_EXTERNAL_EMOJIS"],
    [1n << 19n, "VIEW_GUILD_INSIGHTS"],
    [1n << 20n, "CONNECT"],
    [1n << 21n, "SPEAK"],
    [1n << 22n, "MUTE_MEMBERS"],
    [1n << 23n, "DEAFEN_MEMBERS"],
    [1n << 24n, "MOVE_MEMBERS"],
    [1n << 25n, "USE_VAD"],
    [1n << 26n, "CHANGE_NICKNAME"],
    [1n << 27n, "MANAGE_NICKNAMES"],
    [1n << 28n, "MANAGE_ROLES"],
    [1n << 29n, "MANAGE_WEBHOOKS"],
    [1n << 30n, "MANAGE_GUILD_EXPRESSIONS"],
    [1n << 31n, "USE_APPLICATION_COMMANDS"],
    [1n << 32n, "REQUEST_TO_SPEAK"],
    [1n << 33n, "MANAGE_EVENTS"],
    [1n << 34n, "MANAGE_THREADS"],
    [1n << 35n, "CREATE_PUBLIC_THREADS"],
    [1n << 36n, "CREATE_PRIVATE_THREADS"],
    [1n << 37n, "USE_EXTERNAL_STICKERS"],
    [1n << 38n, "SEND_MESSAGES_IN_THREADS"],
    [1n << 39n, "USE_EMBEDDED_ACTIVITIES"],
    [1n << 40n, "MODERATE_MEMBERS"],
    [1n << 41n, "VIEW_CREATOR_MONETIZATION_ANALYTICS"],
    [1n << 42n, "USE_SOUNDBOARD"],
    [1n << 43n, "CREATE_GUILD_EXPRESSIONS"],
    [1n << 44n, "CREATE_EVENTS"],
    [1n << 45n, "USE_EXTERNAL_SOUNDS"],
    [1n << 46n, "SEND_VOICE_MESSAGES"],
];

function formatPermBits(raw: unknown): string {
    try {
        const bits = BigInt(String(raw ?? "0"));
        if (bits === 0n) return "none";
        const names = PERMISSION_NAMES.filter(([flag]) => (bits & flag) !== 0n).map(([, name]) => name);
        return names.length ? `${names.join(", ")} (${bits.toString()})` : bits.toString();
    } catch {
        return String(raw ?? "0");
    }
}

function formatOverwrites(channelId: string): string | null {
    const ch = stores.channel(channelId);
    const overwrites: any[] = Array.isArray(ch?.permission_overwrites) ? ch.permission_overwrites : [];
    if (!overwrites.length) return null;

    const guild = ch?.guild_id ? stores.guild(String(ch.guild_id)) : undefined;
    const rolesById = new Map<string, string>();
    for (const role of Array.isArray(guild?.roles) ? guild.roles : []) {
        if (role?.id) rolesById.set(String(role.id), String(role.name ?? role.id));
    }

    const lines = overwrites.slice(0, 20).map(ow => {
        const id = String(ow.id ?? "");
        const target = ow.type === 0
            ? `Role ${rolesById.get(id) ?? id}`
            : `User ${stores.user(id)?.username ?? id}`;
        return `• ${target}\n  Allow: ${formatPermBits(ow.allow)}\n  Deny: ${formatPermBits(ow.deny)}`;
    });
    if (overwrites.length > 20) {
        lines.push(`… and ${overwrites.length - 20} more overwrite(s)`);
    }
    return lines.join("\n");
}

const settings = definePluginSettings({
    simplifiedCard: {
        type: OptionType.SELECT,
        description: "What to do with Discord's simplified permissions card",
        options: [
            { label: "Hide it", value: "hide", default: true },
            { label: "Make it collapsible", value: "collapse" },
            { label: "Leave it visible", value: "show" },
        ],
    },
    collapsedByDefault: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Start the simplified permissions collapsed.",
    },
});

let removeMenu: (() => void) | null = null;

definePlugin({
    name: "AdvancedPermissions",
    description: "Show advanced permissions card by default.",
    tags: ["Utility"],
    authors: [{ name: "bastih18", id: "273797150880563201" }],
    settings,

    start() {
        removeMenu = ui.contextMenus.add("channel-context", {
            id: "vc-advanced-permissions-inspect",
            icon: "icons/ShieldLock.svg",
            label: "Inspect Advanced Permissions",
            onClick(event) {
                const cid = event.channelId;
                if (!cid) return;
                const formatted = formatOverwrites(cid);
                const chName = stores.channel(cid)?.name ?? cid;
                ui.modals.alert(
                    `Advanced Permissions — #${chName}`,
                    formatted ?? "No permission overwrites cached for this channel.",
                );
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "advperms",
            description: "Inspect raw channel permission overwrites for a channel",
            usage: "/advperms [channelId]",
            execute(ctx) {
                const cid = ctx.args[0] || ctx.channelId;
                const formatted = formatOverwrites(cid);
                if (!formatted) {
                    messages.sendBotMessage(ctx.channelId, `No permission overwrites cached for <#${cid}>.`);
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, `Overwrites for <#${cid}>:\n${formatted}`);
                return { cancel: true };
            },
        },
    ],
});
