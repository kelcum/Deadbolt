const { OptionType, definePlugin, definePluginSettings, ui, gateway, stores, messages, native } = equicord;

const NO_SERVERS = "__NONE__";

const settings = definePluginSettings({
    keybind: {
        type: OptionType.COMPONENT,
        description: "RandomVoice keybind",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    {
                        type: "switch",
                        id: "rv-keybind-enabled",
                        label: "Enable RandomVoice keybind",
                        description: "Use /randomvc or the user area button to join a matching voice channel.",
                        value: Boolean(settings.store.keybindEnabled),
                        action: "toggle-keybind",
                    },
                ],
            };
        },
        onAction(action: string) {
            if (action === "toggle-keybind") {
                settings.store.keybindEnabled = !settings.store.keybindEnabled;
            }
        },
    },
    keybindEnabled: { description: "Show the random voice keybind controls", type: OptionType.BOOLEAN, default: false, hidden: true },
    UserAmountOperation: {
        description: "Select an operation for the amounts of users",
        type: OptionType.SELECT,
        options: [
            { label: "More than", value: "<", default: true },
            { label: "Less than", value: ">" },
            { label: "Equal to", value: "==" },
        ],
    },
    UserAmount: { description: "Select amount of users", type: OptionType.SLIDER, markers: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], default: 3 },
    spacesLeftOperation: {
        description: "Select an operation for the maximum amounts of users",
        type: OptionType.SELECT,
        options: [
            { label: "More than", value: "<", default: true },
            { label: "Less than", value: ">" },
            { label: "Equal to", value: "==" },
        ],
    },
    spacesLeft: { description: "Select amount of max users", type: OptionType.SLIDER, markers: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], default: 3 },
    vcLimitOperation: {
        description: "Select an operation for the voice-channel.",
        type: OptionType.SELECT,
        options: [
            { label: "More than", value: "<", default: true },
            { label: "Less than", value: ">" },
            { label: "Equal to", value: "==" },
        ],
    },
    vcLimit: { description: "Select a voice-channel limit", type: OptionType.SLIDER, markers: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], default: 5 },
    Servers: { description: "Servers that are included", type: OptionType.STRING, default: "" },
    autoNavigate: { type: OptionType.BOOLEAN, description: "Automatically navigates to the voice-channel.", default: false },
    autoCamera: { type: OptionType.BOOLEAN, description: "Automatically turns on camera", default: false },
    autoStream: { type: OptionType.BOOLEAN, description: "Automatically turns on stream", default: false },
    selfMute: { type: OptionType.BOOLEAN, description: "Automatically mutes your mic when joining voice-channel.", default: false },
    selfDeafen: { type: OptionType.BOOLEAN, description: "Automatically deafems your mic when joining voice-channel.", default: false },
    leaveEmpty: { type: OptionType.BOOLEAN, description: "Finds a random-call, when the voice chat is empty.", default: false },
    prioritizeFriends: { type: OptionType.BOOLEAN, description: "Prefer channels with your friends in them when possible.", default: false },
    avoidStages: { type: OptionType.BOOLEAN, description: "Avoids joining stage voice-channels.", default: false },
    avoidAfk: { type: OptionType.BOOLEAN, description: "Avoids joining AFK voice-channels.", default: false },
    video: { type: OptionType.BOOLEAN, description: "Searches for users with their video on", default: false },
    stream: { type: OptionType.BOOLEAN, description: "Searches for users who are streaming", default: false },
    mute: { type: OptionType.BOOLEAN, description: "Searches for users who are muted", default: false },
    deafen: { type: OptionType.BOOLEAN, description: "Searches for users who are deafened", default: false },
    includeStates: { type: OptionType.BOOLEAN, description: "Option to include states", default: false },
    avoidStates: { type: OptionType.BOOLEAN, description: "Option to avoid states", default: false },
});

let removeBtn: (() => void) | null = null;
let lastKnownSelfChannelId: string | null = null;
const userChannelMap = new Map<string, string>();

function parseAllowedServers(raw: string): Set<string> | null {
    const trimmed = String(raw || "").trim();
    if (!trimmed) return null;
    if (trimmed === NO_SERVERS) return new Set();
    const ids = trimmed
        .split(/[/,]/)
        .map(s => s.trim())
        .filter(id => id && id !== NO_SERVERS);
    return new Set(ids);
}

function matchesOperation(op: string, left: number, right: number): boolean {
    if (op === "==") return left === right;
    if (op === ">") return left < right;
    return left > right;
}

function hasStateFilters(): boolean {
    return Boolean(settings.store.mute || settings.store.deafen || settings.store.video || settings.store.stream);
}

function matchesStateFilters(vs: Record<string, any>): boolean {
    if (settings.store.mute && !vs.self_mute) return false;
    if (settings.store.deafen && !vs.self_deaf) return false;
    if (settings.store.video && !vs.self_video) return false;
    if (settings.store.stream && !vs.self_stream) return false;
    return true;
}

function matchesChannelFilters(ch: Record<string, any>, users: Record<string, any>[]): boolean {
    const usersInChannel = users.length;
    const channelLimit = Number(ch.user_limit || 0) || 99;
    const spacesLeft = channelLimit - usersInChannel;

    if (!matchesOperation(String(settings.store.spacesLeftOperation), spacesLeft, Number(settings.store.spacesLeft))) return false;
    if (!matchesOperation(String(settings.store.UserAmountOperation), usersInChannel, Number(settings.store.UserAmount))) return false;
    if (!matchesOperation(String(settings.store.vcLimitOperation), channelLimit, Number(settings.store.vcLimit))) return false;

    if (!hasStateFilters()) return true;
    const hasMatch = users.some(matchesStateFilters);
    if (settings.store.includeStates && !hasMatch) return false;
    if (settings.store.avoidStates && hasMatch) return false;
    return true;
}

function joinRandomVoice(replyChannelId?: string) {
    const allowedServers = parseAllowedServers(settings.store.Servers);
    const meId = String(stores.me()?.id ?? "");
    const currentChannelId = meId ? String(stores.voiceState(meId)?.channel_id ?? "") : "";
    const friendIds = settings.store.prioritizeFriends
        ? new Set(stores.friends().map(f => String(f?.id ?? f?.user?.id ?? "")).filter(Boolean))
        : null;

    const joinable = stores.channels().filter(ch => {
        const t = Number(ch?.type);
        if (t !== 2 && !(t === 13 && !settings.store.avoidStages)) return false;
        if (allowedServers !== null && !allowedServers.has(String(ch.guild_id ?? ""))) return false;
        if (settings.store.avoidAfk && ch.guild_id) {
            const guild = stores.guild(String(ch.guild_id));
            if (guild?.afk_channel_id && String(guild.afk_channel_id) === String(ch.id)) return false;
        }
        if (currentChannelId && String(ch.id) === currentChannelId) return false;
        const limit = Number(ch.user_limit ?? 0);
        const occ = stores.voiceChannelUsers(String(ch.id)).length;
        if (limit > 0 && occ >= limit) return false;
        return true;
    });

    const anyOccupied = joinable.some(ch => stores.voiceChannelUsers(String(ch.id)).length > 0);
    const filtered = joinable.filter(ch => matchesChannelFilters(ch, stores.voiceChannelUsers(String(ch.id))));
    const candidates = filtered.length > 0 ? filtered : (anyOccupied ? [] : joinable);

    if (!candidates.length) {
        if (replyChannelId) messages.sendBotMessage(replyChannelId, "RandomVoice: failed to find a voice channel.");
        else native.showToast?.("Failed to find a voice channel.", "warning");
        return;
    }

    let pool = candidates;
    if (friendIds && friendIds.size > 0) {
        const withFriends = candidates.filter(ch =>
            stores.voiceChannelUsers(String(ch.id)).some(u => friendIds.has(String(u?.user_id ?? u?.id ?? ""))),
        );
        if (withFriends.length > 0) pool = withFriends;
    }

    const picked = pool[Math.floor(Math.random() * pool.length)];
    gateway.send(4, {
        guild_id: picked.guild_id ?? null,
        channel_id: picked.id,
        self_mute: Boolean(settings.store.selfMute),
        self_deaf: Boolean(settings.store.selfDeafen),
        self_video: Boolean(settings.store.autoCamera),
    });
    native.showToast?.(`RandomVoice: joining #${picked.name || picked.id}`, "success");
}

definePlugin({
    name: "RandomVoice",
    description: "Adds a button near mute to join a random voice channel.",
    tags: ["Fun", "Voice"],
    authors: [
        { name: "xijexo", id: "1284113557201620995" },
        { name: "omaw", id: "1155026301791514655" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,

    start() {
        removeBtn = ui.userArea.add("random-voice", {
            icon: "icons/Dice.svg",
            tooltip: "Random Voice",
            label: "Random Voice",
            color: "default",
            onClick() {
                joinRandomVoice();
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
        lastKnownSelfChannelId = null;
        userChannelMap.clear();
    },

    gateway: {
        READY(data: Record<string, any>) {
            userChannelMap.clear();
            const meId = String(data?.user?.id ?? stores.me()?.id ?? "");
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (!Array.isArray(g?.voice_states)) continue;
                    for (const vs of g.voice_states) {
                        const uid = String(vs?.user_id ?? "");
                        const cid = vs?.channel_id ? String(vs.channel_id) : "";
                        if (uid && cid) {
                            userChannelMap.set(uid, cid);
                            if (uid === meId) lastKnownSelfChannelId = cid;
                        }
                    }
                }
            }
        },
        VOICE_STATE_UPDATE(vs: Record<string, any>) {
            const meId = String(stores.me()?.id ?? "");
            const userId = String(vs?.user_id ?? "");
            const newChannelId = vs?.channel_id ? String(vs.channel_id) : null;
            const prevChannelId = userId ? (userChannelMap.get(userId) ?? null) : null;
            if (userId) {
                if (newChannelId) userChannelMap.set(userId, newChannelId);
                else userChannelMap.delete(userId);
            }
            if (!meId) return;

            if (userId === meId) {
                lastKnownSelfChannelId = newChannelId;
                return;
            }
            if (!settings.store.leaveEmpty) return;
            const myChannelId = String(stores.voiceState(meId)?.channel_id ?? lastKnownSelfChannelId ?? "");
            if (!myChannelId) return;
            // Only react when a user actually left our current voice channel
            if (prevChannelId !== myChannelId || newChannelId === myChannelId) return;

            const others = stores.voiceChannelUsers(myChannelId).filter(u => String(u?.user_id ?? u?.id ?? "") !== meId);
            if (others.length === 0) {
                joinRandomVoice();
            }
        },
    },

    commands: [
        {
            name: "randomvc",
            description: "Join a random available voice channel from your cached servers",
            usage: "/randomvc",
            execute(ctx) {
                joinRandomVoice(ctx.channelId);
                return { cancel: true };
            },
        },
    ],
});
