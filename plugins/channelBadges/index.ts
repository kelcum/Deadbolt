const { OptionType, definePlugin, definePluginSettings, messages, native, stores, styles, ui } = equicord;

const VIEW_CHANNEL_BIT = 1n << 10n;
const STYLE_ID = "channel-badges";
const CHANNEL_BADGES_CSS = `
.channel-badge {
    margin-left: 0.2rem;
    padding: 2px 8px;
    border-radius: 20px;
    font-size: 12px;
    font-weight: bold;
    display: inline-block;
    color: var(--white);
    order: 2;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    text-align: center;
}
.badge-container { display: flex; gap: 0.1rem; align-items: center; margin-left: 0.2rem; order: 2; }
.channel-badge-text, .channel-badge-rules, .channel-badge-stage, .channel-badge-media, .channel-badge-forum { background-color: #5865f2; }
.channel-badge-voice { background-color: #3ba55d; }
.channel-badge-category { background-color: #4f545c; }
.channel-badge-directory, .channel-badge-announcement, .channel-badge-announcement-channel { background-color: #faa61a; }
.channel-badge-thread, .channel-badge-public-thread, .channel-badge-announcement-thread, .channel-badge-private-thread { background-color: #7289da; }
.channel-badge-nsfw { background-color: #e91e63; }
.channel-badge-locked { background-color: #b9bbbe; }
.channel-badge-unknown { background-color: #747f8d; }
`.trim();

const settings = definePluginSettings({
    oneBadgePerChannel: { type: OptionType.BOOLEAN, default: false, description: "Show only one badge per channel", restartNeeded: true },
    showTextBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Text badge", restartNeeded: true },
    showVoiceBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Voice badge", restartNeeded: true },
    showCategoryBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Category badge", restartNeeded: true },
    showDirectoryBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Directory badge", restartNeeded: true },
    showAnnouncementThreadBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Announcement Thread badge", restartNeeded: true },
    showPublicThreadBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Public Thread badge", restartNeeded: true },
    showPrivateThreadBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Private Thread badge", restartNeeded: true },
    showStageBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Stage badge", restartNeeded: true },
    showAnnouncementBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Announcement badge", restartNeeded: true },
    showForumBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Forum badge", restartNeeded: true },
    showMediaBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Media badge", restartNeeded: true },
    showNSFWBadge: { type: OptionType.BOOLEAN, default: true, description: "Show NSFW badge", restartNeeded: true },
    showLockedBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Locked badge", restartNeeded: true },
    showRulesBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Rules badge", restartNeeded: true },
    showUnknownBadge: { type: OptionType.BOOLEAN, default: true, description: "Show Unknown badge", restartNeeded: true },

    textBadgeLabel: { type: OptionType.STRING, default: "Text", description: "Text badge label", restartNeeded: true },
    voiceBadgeLabel: { type: OptionType.STRING, default: "Voice", description: "Voice badge label", restartNeeded: true },
    categoryBadgeLabel: { type: OptionType.STRING, default: "Category", description: "Category badge label", restartNeeded: true },
    announcementBadgeLabel: { type: OptionType.STRING, default: "News", description: "Announcement badge label", restartNeeded: true },
    announcementThreadBadgeLabel: { type: OptionType.STRING, default: "News Thread", description: "Announcement Thread badge label", restartNeeded: true },
    publicThreadBadgeLabel: { type: OptionType.STRING, default: "Thread", description: "Public Thread badge label", restartNeeded: true },
    privateThreadBadgeLabel: { type: OptionType.STRING, default: "Private Thread", description: "Private Thread badge label", restartNeeded: true },
    stageBadgeLabel: { type: OptionType.STRING, default: "Stage", description: "Stage badge label", restartNeeded: true },
    directoryBadgeLabel: { type: OptionType.STRING, default: "Directory", description: "Directory badge label", restartNeeded: true },
    forumBadgeLabel: { type: OptionType.STRING, default: "Forum", description: "Forum badge label", restartNeeded: true },
    mediaBadgeLabel: { type: OptionType.STRING, default: "Media", description: "Media badge label", restartNeeded: true },
    nsfwBadgeLabel: { type: OptionType.STRING, default: "NSFW", description: "NSFW badge label", restartNeeded: true },
    lockedBadgeLabel: { type: OptionType.STRING, default: "Locked", description: "Locked badge label", restartNeeded: true },
    rulesBadgeLabel: { type: OptionType.STRING, default: "Rules", description: "Rules badge label", restartNeeded: true },
    unknownBadgeLabel: { type: OptionType.STRING, default: "Unknown", description: "Unknown badge label", restartNeeded: true },

    textBadgeColor: { type: OptionType.STRING, default: "", description: "Text badge color", restartNeeded: true },
    voiceBadgeColor: { type: OptionType.STRING, default: "", description: "Voice badge color", restartNeeded: true },
    categoryBadgeColor: { type: OptionType.STRING, default: "", description: "Category badge color", restartNeeded: true },
    announcementBadgeColor: { type: OptionType.STRING, default: "", description: "Announcement badge color", restartNeeded: true },
    announcementThreadBadgeColor: { type: OptionType.STRING, default: "", description: "Announcement Thread badge color", restartNeeded: true },
    publicThreadBadgeColor: { type: OptionType.STRING, default: "", description: "Public Thread badge color", restartNeeded: true },
    privateThreadBadgeColor: { type: OptionType.STRING, default: "", description: "Private Thread badge color", restartNeeded: true },
    stageBadgeColor: { type: OptionType.STRING, default: "", description: "Stage badge color", restartNeeded: true },
    directoryBadgeColor: { type: OptionType.STRING, default: "", description: "Directory badge color", restartNeeded: true },
    forumBadgeColor: { type: OptionType.STRING, default: "", description: "Forum badge color", restartNeeded: true },
    mediaBadgeColor: { type: OptionType.STRING, default: "", description: "Media badge color", restartNeeded: true },
    nsfwBadgeColor: { type: OptionType.STRING, default: "", description: "NSFW badge color", restartNeeded: true },
    lockedBadgeColor: { type: OptionType.STRING, default: "", description: "Locked badge color", restartNeeded: true },
    rulesBadgeColor: { type: OptionType.STRING, default: "", description: "Rules badge color", restartNeeded: true },
    unknownBadgeColor: { type: OptionType.STRING, default: "", description: "Unknown badge color", restartNeeded: true },
});

const cleanups: (() => void)[] = [];

function isEnabled(type: number): boolean {
    const s = settings.store;
    switch (type) {
        case 0: return s.showTextBadge;
        case 2: return s.showVoiceBadge;
        case 4: return s.showCategoryBadge;
        case 5: return s.showAnnouncementBadge;
        case 10: return s.showAnnouncementThreadBadge;
        case 11: return s.showPublicThreadBadge;
        case 12: return s.showPrivateThreadBadge;
        case 13: return s.showStageBadge;
        case 14: return s.showDirectoryBadge;
        case 15: return s.showForumBadge;
        case 16: return s.showMediaBadge;
        case 6100: return s.showNSFWBadge;
        case 6101: return s.showLockedBadge;
        case 6102: return s.showRulesBadge;
        default: return s.showUnknownBadge;
    }
}

function returnChannelBadge(type: number): { label: string; color: string; } {
    const s = settings.store;
    switch (type) {
        case 0: return { label: s.textBadgeLabel, color: s.textBadgeColor };
        case 2: return { label: s.voiceBadgeLabel, color: s.voiceBadgeColor };
        case 4: return { label: s.categoryBadgeLabel, color: s.categoryBadgeColor };
        case 5: return { label: s.announcementBadgeLabel, color: s.announcementBadgeColor };
        case 10: return { label: s.announcementThreadBadgeLabel, color: s.announcementThreadBadgeColor };
        case 11: return { label: s.publicThreadBadgeLabel, color: s.publicThreadBadgeColor };
        case 12: return { label: s.privateThreadBadgeLabel, color: s.privateThreadBadgeColor };
        case 13: return { label: s.stageBadgeLabel, color: s.stageBadgeColor };
        case 14: return { label: s.directoryBadgeLabel, color: s.directoryBadgeColor };
        case 15: return { label: s.forumBadgeLabel, color: s.forumBadgeColor };
        case 16: return { label: s.mediaBadgeLabel, color: s.mediaBadgeColor };
        case 6100: return { label: s.nsfwBadgeLabel, color: s.nsfwBadgeColor };
        case 6101: return { label: s.lockedBadgeLabel, color: s.lockedBadgeColor };
        case 6102: return { label: s.rulesBadgeLabel, color: s.rulesBadgeColor };
        default: return { label: s.unknownBadgeLabel, color: s.unknownBadgeColor };
    }
}

function isChannelLocked(ch: Record<string, any>): boolean {
    const t = Number(ch.type);
    if (t === 1 || t === 3) return true;
    if (ch.thread_metadata?.locked || ch.thread_metadata?.archived) return true;
    const guildId = typeof ch.guild_id === "string" ? ch.guild_id : undefined;
    if (guildId && Array.isArray(ch.permission_overwrites)) {
        const everyone = ch.permission_overwrites.find((o: any) => String(o?.id) === guildId);
        if (everyone?.deny != null) {
            try {
                if ((BigInt(everyone.deny) & VIEW_CHANNEL_BIT) !== 0n) return true;
            } catch {
                // ignore non-numeric deny bitfield
            }
        }
    }
    return false;
}

function isChannelNsfw(ch: Record<string, any>): boolean {
    if (ch.nsfw) return true;
    if (typeof ch.parent_id === "string" && ch.parent_id) {
        return Boolean(stores.channel(ch.parent_id)?.nsfw);
    }
    return false;
}

function badgesForChannel(ch: Record<string, any>): { label: string; color: string; title: string; }[] {
    const t = Number(ch.type);
    if (!isEnabled(t)) return [];

    const guild = typeof ch.guild_id === "string" ? stores.guild(ch.guild_id) : undefined;
    const conditions = [
        { id: 6101, condition: isChannelLocked(ch), title: "This channel is locked." },
        { id: 6100, condition: isChannelNsfw(ch), title: "This channel is marked as NSFW." },
        { id: 6102, condition: Boolean(guild?.rules_channel_id && guild.rules_channel_id === ch.id), title: "This channel is the server rules channel." },
    ];

    if (settings.store.oneBadgePerChannel) {
        const first = conditions.find(({ id, condition }) => condition && isEnabled(id));
        if (first) {
            const b = returnChannelBadge(first.id);
            return [{ ...b, title: first.title }];
        }
        const b = returnChannelBadge(t);
        return [{ ...b, title: b.label }];
    }

    const out = conditions
        .filter(({ id, condition }) => condition && isEnabled(id))
        .map(({ id, title }) => ({ ...returnChannelBadge(id), title }));
    const typeBadge = returnChannelBadge(t);
    out.push({ ...typeBadge, title: typeBadge.label });
    return out;
}

function inspectChannelBadges(event: Equicord.UiClickEvent): void {
    const cid = event.channelId;
    const ch = cid ? stores.channel(cid) : undefined;
    if (!ch) {
        native.showToast?.("Channel not cached.", "info");
        return;
    }
    const list = badgesForChannel(ch);
    const summary = list.length
        ? list.map(b => `[${b.label}]${b.color ? ` (${b.color})` : ""}`).join(" ")
        : "No badges enabled for this channel type.";
    native.showToast?.(`#${ch.name || cid}: ${summary}`, "info");
}

definePlugin({
    name: "ChannelBadges",
    description: "Adds badges to channels based on their type",
    tags: ["Appearance", "Customisation", "Servers"],
    authors: [
        { name: "creations", id: "209830981060788225" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,

    start() {
        styles.register(STYLE_ID, CHANNEL_BADGES_CSS);
        cleanups.push(
            ui.contextMenus.add("channel-context", {
                id: "channel-badges-inspect",
                label: "Channel Badges",
                icon: "icons/Badge.svg",
                onClick: inspectChannelBadges,
            }),
            ui.contextMenus.add("thread-context", {
                id: "channel-badges-inspect",
                label: "Channel Badges",
                icon: "icons/Badge.svg",
                onClick: inspectChannelBadges,
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
        styles.unregister(STYLE_ID);
    },

    commands: [
        {
            name: "channeltype",
            description: "Show computed ChannelBadges for a channel",
            usage: "/channeltype [channelId]",
            execute(ctx) {
                const cid = ctx.args[0] || ctx.channelId;
                const ch = stores.channel(cid);
                if (!ch) {
                    messages.sendBotMessage(ctx.channelId, `Channel ${cid} not cached.`);
                    return { cancel: true };
                }
                const list = badgesForChannel(ch);
                messages.sendBotMessage(
                    ctx.channelId,
                    list.length
                        ? `#${ch.name || cid} badges: [${list.map(b => b.label).join("] [")}]`
                        : `#${ch.name || cid} has no enabled badges.`,
                );
                return { cancel: true };
            },
        },
    ],
});
