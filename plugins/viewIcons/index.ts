const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI, native } = equicord;

const settings = definePluginSettings({
    format: {
        type: OptionType.SELECT,
        description: "Choose the image format to use for non-animated images. Animated images will always use .webp",
        options: [
            { label: "webp", value: "webp", default: true },
            { label: "png", value: "png" },
            { label: "jpg", value: "jpg" },
        ],
    },
    imgSize: {
        type: OptionType.SELECT,
        description: "The image size to use",
        options: [
            { label: "128", value: "128" },
            { label: "256", value: "256" },
            { label: "512", value: "512" },
            { label: "1024", value: "1024", default: true },
            { label: "2048", value: "2048" },
            { label: "4096", value: "4096" },
        ],
    },
});

const cleanups: (() => void)[] = [];
const CDN = "https://cdn.discordapp.com";

function assetUrl(path: string, hash: string, animated = hash.startsWith("a_")): string {
    const format = animated ? "webp" : settings.store.format;
    return `${CDN}/${path}/${hash}.${format}?size=${settings.store.imgSize}${animated ? "&animated=true" : ""}`;
}

function userAvatar(userId: string, user: Record<string, any>): string {
    if (user.avatar) return assetUrl(`avatars/${userId}`, user.avatar);
    const index = user.discriminator && user.discriminator !== "0"
        ? Number(user.discriminator) % 5
        : /^\d+$/.test(userId)
            ? Number((BigInt(userId) >> 22n) % 6n)
            : 0;
    return `${CDN}/embed/avatars/${index}.png`;
}

function showAsset(title: string, url?: string) {
    if (!url) {
        native.showToast?.(`${title} is unavailable.`, "info");
        return;
    }
    const copied = native.copyToClipboard?.(url);
    ui.modals.confirm({
        title,
        body: copied ? `${url}\n\nCopied to clipboard.` : url,
        confirmText: "Open Image",
        onConfirm: () => native.openExternal?.(url),
    });
}

function getGuildId(event: Equicord.UiClickEvent): string | undefined {
    return event.guildId || (event.channelId && stores.channel(event.channelId)?.guild_id);
}

async function fetchUserAsset(event: Equicord.UiClickEvent, kind: "avatar" | "banner" | "decoration" | "member") {
    const id = event.userId;
    if (!id) {
        native.showToast?.("No user selected.", "info");
        return;
    }
    const guildId = kind === "member" || kind === "banner" ? getGuildId(event) : undefined;
    if (kind === "member" && !guildId) {
        native.showToast?.("No server selected.", "info");
        return;
    }
    let user = stores.user(id);
    let member = guildId && stores.guild(guildId)?.members?.find((item: any) => item?.user?.id === id || item?.user_id === id);
    let profileBanner: string | undefined;
    let memberBanner: string | undefined;
    try {
        if (
            !user
            || (kind === "banner" && (!user.banner || Boolean(guildId)))
            || (kind === "decoration" && !user.avatar_decoration_data && !user.avatar_decoration)
            || (kind === "member" && !member?.avatar)
        ) {
            const { body } = await RestAPI.get({
                url: `/users/${id}/profile`,
                query: guildId ? { guild_id: guildId } : undefined,
            });
            user = body?.user ?? user;
            member = body?.guild_member ?? member;
            profileBanner = body?.user_profile?.banner ?? body?.user?.banner;
            memberBanner = body?.guild_member_profile?.banner ?? body?.guild_member?.banner;
        }
    } catch {
        // Cache entries can still supply the user's standard avatar.
    }

    switch (kind) {
        case "avatar":
            showAsset("Avatar", user && userAvatar(id, user));
            break;
        case "banner": {
            if (guildId && memberBanner) {
                showAsset("Server Banner", assetUrl(`guilds/${guildId}/users/${id}/banners`, memberBanner));
                break;
            }
            const bannerHash = profileBanner ?? user?.banner;
            showAsset("Banner", bannerHash ? assetUrl(`banners/${id}`, bannerHash) : undefined);
            break;
        }
        case "member":
            showAsset("Server Avatar", member?.avatar ? assetUrl(`guilds/${guildId}/users/${id}/avatars`, member.avatar) : undefined);
            break;
        case "decoration": {
            const asset = user?.avatar_decoration_data?.asset ?? user?.avatar_decoration;
            showAsset("Avatar Decoration", typeof asset === "string" ? `${CDN}/avatar-decoration-presets/${asset}.png?size=${settings.store.imgSize}&passthrough=true` : undefined);
            break;
        }
    }
}

async function showGroupIcon(event: Equicord.UiClickEvent) {
    if (!event.channelId) return;
    let channel = stores.channel(event.channelId);
    if (channel && Number(channel.type) !== 3) {
        native.showToast?.("This channel is not a Group DM.", "info");
        return;
    }
    if (!channel?.icon) {
        try {
            channel = (await RestAPI.get(`/channels/${event.channelId}`)).body;
        } catch {
            native.showToast?.("Could not fetch the group DM icon.", "warning");
            return;
        }
    }
    if (Number(channel?.type) !== 3) {
        native.showToast?.("This channel is not a Group DM.", "info");
        return;
    }
    showAsset("Group DM Icon", channel?.icon ? assetUrl(`channel-icons/${event.channelId}`, channel.icon) : undefined);
}


definePlugin({
    name: "ViewIcons",
    description: "Makes avatars and banners in user profiles clickable, adds View Icon/Banner/Avatar Decoration entries in the user, server and group channel context menu.",
    tags: ["Media", "Servers", "Appearance"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "TheKodeToad", id: "706152404072267788" },
        { name: "Nuckyz", id: "235834946571337729" },
        { name: "verticalsync.", id: "1280505961546649633" },
    ],
    settings,

    start() {
        for (const nav of ["user-context", "avatar-edit-context"]) {
            cleanups.push(
                ui.contextMenus.add(nav, {
                    icon: "icons/Image.svg",
                    id: "vc-view-avatar",
                    label: "View Avatar",
                    onClick: event => fetchUserAsset(event, "avatar"),
                }),
                ui.contextMenus.add(nav, {
                    icon: "icons/Image.svg",
                    id: "vc-view-banner",
                    label: "View Banner",
                    onClick: event => fetchUserAsset(event, "banner"),
                }),
                ui.contextMenus.add(nav, {
                    icon: "icons/Image.svg",
                    id: "vc-view-server-avatar",
                    label: "View Server Avatar",
                    onClick: event => fetchUserAsset(event, "member"),
                }),
                ui.contextMenus.add(nav, {
                    icon: "icons/Image.svg",
                    id: "vc-view-avatar-decoration",
                    label: "View Avatar Decoration",
                    onClick: event => fetchUserAsset(event, "decoration"),
                }),
            );
        }
        cleanups.push(
            ui.contextMenus.add("guild-context", {
                icon: "icons/Image.svg",
                id: "vc-view-guild-icon",
                label: "View Server Icon",
                async onClick(event) {
                    const guildId = getGuildId(event);
                    if (!guildId) return;
                    const guild = stores.guild(guildId) ?? await RestAPI.get(`/guilds/${guildId}`).then(res => res.body).catch(() => undefined);
                    showAsset("Server Icon", guild?.icon ? assetUrl(`icons/${guildId}`, guild.icon) : undefined);
                },
            }),
            ui.contextMenus.add("guild-context", {
                icon: "icons/Image.svg",
                id: "vc-view-guild-banner",
                label: "View Server Banner",
                async onClick(event) {
                    const guildId = getGuildId(event);
                    if (!guildId) return;
                    const cached = stores.guild(guildId);
                    const guild = cached?.banner ? cached : await RestAPI.get(`/guilds/${guildId}`).then(res => res.body).catch(() => cached);
                    showAsset("Server Banner", guild?.banner ? assetUrl(`banners/${guildId}`, guild.banner) : undefined);
                },
            }),
        );
        for (const nav of ["gdm-context", "channel-context"]) {
            cleanups.push(ui.contextMenus.add(nav, {
                icon: "icons/Image.svg",
                id: "vc-view-gdm-icon",
                label: "View Group DM Icon",
                onClick: showGroupIcon,
            }));
        }
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "avatar",
            description: "Copy the high-resolution CDN avatar URL for a user",
            usage: "/avatar [userId]",
            execute(ctx) {
                const id = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const user = id ? stores.user(id) : undefined;
                if (!user) {
                    messages.sendBotMessage(ctx.channelId, `ViewIcons: user ${id || "?"} not cached.`);
                    return { cancel: true };
                }
                const url = userAvatar(id, user);
                native.copyToClipboard?.(url);
                messages.sendBotMessage(ctx.channelId, `Copied avatar URL: ${url}`);
                return { cancel: true };
            },
        },
        {
            name: "servericon",
            description: "Copy the high-resolution CDN icon URL for a server",
            usage: "/servericon [guildId]",
            execute(ctx) {
                const guildId = ctx.args[0] || stores.channel(ctx.channelId)?.guild_id || "";
                const guild = guildId ? stores.guild(guildId) : undefined;
                if (!guild?.icon) {
                    messages.sendBotMessage(ctx.channelId, `ViewIcons: no icon found for server ${guildId || "?"}.`);
                    return { cancel: true };
                }
                const url = assetUrl(`icons/${guildId}`, guild.icon);
                native.copyToClipboard?.(url);
                messages.sendBotMessage(ctx.channelId, `Copied server icon URL: ${url}`);
                return { cancel: true };
            },
        },
    ],
});
