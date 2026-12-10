const { definePlugin, ui, stores, RestAPI, native } = equicord;

const cleanups: (() => void)[] = [];

async function openFullProfileModal(event: Equicord.UiClickEvent): Promise<void> {
    const userId = event.userId || stores.me()?.id || "";
    if (!userId) {
        native.showToast?.("No user selected to expand profile for.", "warning");
        return;
    }

    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
    let profile: Record<string, any> | undefined;
    try {
        const res = await RestAPI.get<Record<string, any>>({
            url: `/users/${userId}/profile`,
            query: {
                with_mutual_guilds: true,
                with_mutual_friends_count: true,
                ...(guildId ? { guild_id: String(guildId) } : {}),
            },
        });
        if (res.ok && res.body) profile = res.body;
    } catch {
        // Fall back to locally cached user store data
    }

    const user = profile?.user ?? stores.user(userId);
    const displayName = user?.global_name || user?.username || userId;
    const bio = profile?.user_profile?.bio || user?.bio || "";
    const pronouns = profile?.user_profile?.pronouns || "";
    const guildProfile = profile?.guild_member_profile;
    const guildMember = profile?.guild_member;
    const connected: any[] = Array.isArray(profile?.connected_accounts) ? profile.connected_accounts : [];
    const mutualGuilds: any[] = Array.isArray(profile?.mutual_guilds) ? profile.mutual_guilds : [];
    const badges: any[] = Array.isArray(profile?.badges) ? profile.badges : [];

    const lines = [
        `Display Name: ${displayName}`,
        user?.username ? `Username: @${user.username}` : null,
        `User ID: ${userId}`,
        guildMember?.nick ? `Server Nickname: ${guildMember.nick}` : null,
        pronouns ? `Pronouns: ${pronouns}` : null,
        profile?.premium_since ? `Nitro Since: ${String(profile.premium_since).slice(0, 10)}` : null,
        guildMember?.premium_since ? `Boosting Since: ${String(guildMember.premium_since).slice(0, 10)}` : null,
        badges.length ? `Badges: ${badges.map(b => b.description || b.id).filter(Boolean).join(", ")}` : null,
        bio ? `Bio:\n${bio}` : null,
        guildProfile?.bio ? `Server Bio:\n${guildProfile.bio}` : null,
        typeof profile?.mutual_friends_count === "number" ? `Mutual Friends: ${profile.mutual_friends_count}` : null,
        mutualGuilds.length ? `Mutual Servers: ${mutualGuilds.length}` : null,
        connected.length ? `Connections: ${connected.map(c => `${c.type}: ${c.name}`).join(", ")}` : null,
    ].filter((line): line is string => Boolean(line));

    ui.modals.alert(`Full Profile — ${displayName}`, lines.join("\n"));
}

definePlugin({
    name: "AlwaysExpandProfiles",
    description: "Always expands profile popouts to the full modal",
    tags: ["Appearance", "Utility"],
    authors: [{ name: "thororen", id: "848339671629299742" }],

    start() {
        cleanups.push(
            ui.contextMenus.add("user-context", {
                id: "vc-always-expand-profile",
                icon: "icons/Maximize.svg",
                label: "View Full Profile",
                onClick(event) {
                    void openFullProfileModal(event);
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
