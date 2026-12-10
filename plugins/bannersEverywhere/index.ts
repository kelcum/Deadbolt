const { OptionType, definePlugin, definePluginSettings, ui, stores, RestAPI, native, dataStore, styles } = equicord;

const DATASTORE_KEY = "bannersEverywhere";
const SLOT_ID = "banners-everywhere";
const STYLE_ID = "banners-everywhere-style";

const MEMBER_LIST_CSS = `.vc-banners-everywhere-memberlist {
    position: absolute;
    left: 0;
    border-radius: var(--radius-sm);
    opacity: 0.8;
    -webkit-mask-image: linear-gradient(to right, transparent 20%, #fff);
    mask-image: linear-gradient(to right, transparent 20%, #fff);
    object-fit: cover;
    width: 100%;
    height: 100%;
    cursor: pointer;
}

.vc-banners-everywhere-memberlist ~ div {
    z-index: 1;
}`;

let running = false;
let bannerCache: Record<string, string> = {};
let removeSlot: (() => void) | null = null;
let removeStyle: (() => void) | null = null;

function syncSlot(): void {
    if (!removeSlot) return;
    ui.memberList.update(SLOT_ID, {
        tooltip: settings.store.animate ? "Member List Banners (Animated)" : "Member List Banners",
        active: settings.store.animate,
        color: settings.store.animate ? "brand" : "default",
        animate: settings.store.animate,
        preferNameplate: settings.store.preferNameplate,
    });
}

function cacheBanner(cacheKey: string, url: string): void {
    if (!cacheKey || !url || bannerCache[cacheKey] === url) return;
    bannerCache[cacheKey] = url;
    void dataStore.set(DATASTORE_KEY, bannerCache);
}

function cacheUserBanner(user: Record<string, any> | undefined): void {
    if (typeof user?.id === "string" && typeof user?.banner === "string" && user.banner) {
        const ext = user.banner.startsWith("a_") ? "gif" : "png";
        cacheBanner(user.id, `https://cdn.discordapp.com/banners/${user.id}/${user.banner}.${ext}?size=1024`);
    }
}

function cacheMemberBanner(member: Record<string, any> | undefined, guildId?: string): void {
    if (!member) return;
    cacheUserBanner(member.user);
    const uid = member.user?.id ?? member.user_id;
    const gid = guildId ?? member.guild_id;
    if (typeof uid === "string" && typeof gid === "string" && typeof member.banner === "string" && member.banner) {
        const ext = member.banner.startsWith("a_") ? "gif" : "png";
        cacheBanner(`${gid}:${uid}`, `https://cdn.discordapp.com/guilds/${gid}/users/${uid}/banners/${member.banner}.${ext}?size=1024`);
    }
}

function formatBannerUrl(url: string): string {
    return settings.store.animate ? url : url.replace(/\.gif(\?|$)/, ".png$1");
}

const settings = definePluginSettings({
    animate: {
        description: "Animate banners",
        type: OptionType.BOOLEAN,
        default: false,
        onChange: syncSlot,
    },
    preferNameplate: {
        description: "prefer nameplate over banner",
        type: OptionType.BOOLEAN,
        default: false,
        onChange: syncSlot,
    },
});

async function inspectMemberBanner(event: Equicord.UiClickEvent): Promise<void> {
    const userId = event.userId || stores.me()?.id || "";
    if (!userId) {
        settings.store.animate = !settings.store.animate;
        syncSlot();
        native.showToast?.(`BannersEverywhere: animate banners ${settings.store.animate ? "enabled" : "disabled"}.`, "info");
        return;
    }

    const cachedUser = stores.user(userId);
    let bannerHash = typeof cachedUser?.banner === "string" ? cachedUser.banner : "";
    const displayName = cachedUser?.global_name || cachedUser?.username || userId;
    let bannerPath = `/banners/${userId}`;

    if (event.guildId || !bannerHash) {
        try {
            const res = await RestAPI.get<Record<string, any>>({
                url: `/users/${userId}/profile`,
                query: event.guildId ? { guild_id: event.guildId } : undefined,
            });
            const guildBanner = res.body?.guild_member_profile?.banner;
            if (event.guildId && typeof guildBanner === "string" && guildBanner) {
                bannerPath = `/guilds/${event.guildId}/users/${userId}/banners`;
                bannerHash = guildBanner;
            } else {
                const fetched = res.body?.user_profile?.banner || res.body?.user?.banner;
                if (typeof fetched === "string" && fetched) bannerHash = fetched;
            }
        } catch {
            // Fall back to locally cached banner URL if offline
        }
    }

    syncSlot();

    let bannerUrl = "";
    const guildCacheKey = event.guildId ? `${event.guildId}:${userId}` : "";
    if (bannerHash) {
        const rawExt = bannerHash.startsWith("a_") ? "gif" : "png";
        const rawUrl = `https://cdn.discordapp.com${bannerPath}/${bannerHash}.${rawExt}?size=1024`;
        cacheBanner(bannerPath.startsWith("/guilds/") && guildCacheKey ? guildCacheKey : userId, rawUrl);
        bannerUrl = formatBannerUrl(rawUrl);
    } else if (guildCacheKey && bannerCache[guildCacheKey]) {
        bannerUrl = formatBannerUrl(bannerCache[guildCacheKey]);
    } else if (bannerCache[userId]) {
        bannerUrl = formatBannerUrl(bannerCache[userId]);
    }

    if (bannerUrl) {
        native.copyToClipboard?.(bannerUrl);
        native.showToast?.(`Copied banner URL for ${displayName}.`, "success");
        ui.modals.confirm({
            title: `Banner — ${displayName}`,
            body: `Banner URL copied to clipboard:\n${bannerUrl}\n\nAnimate banners: ${settings.store.animate ? "On" : "Off"} | Prefer nameplate: ${settings.store.preferNameplate ? "On" : "Off"}`,
            confirmText: "Open in Browser",
            onConfirm() {
                native.openExternal?.(bannerUrl);
            },
        });
        return;
    }

    ui.modals.confirm({
        title: `Banners Everywhere — ${displayName}`,
        body: `No banner found for ${displayName}.\nAnimate banners: ${settings.store.animate ? "On" : "Off"}\nPrefer nameplate: ${settings.store.preferNameplate ? "On" : "Off"}`,
        confirmText: settings.store.animate ? "Disable Banner Animation" : "Enable Banner Animation",
        onConfirm() {
            settings.store.animate = !settings.store.animate;
            syncSlot();
            native.showToast?.(`BannersEverywhere: animate banners ${settings.store.animate ? "enabled" : "disabled"}.`, "info");
        },
    });
}

definePlugin({
    name: "BannersEverywhere",
    description: "Displays banners in the member list ",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "lillith <3", id: "799319081723232267" },
        { name: "AutumnVN", id: "393694671383166998" },
    ],
    settings,

    start() {
        running = true;
        removeStyle = styles.register(STYLE_ID, MEMBER_LIST_CSS);
        removeSlot = ui.memberList.add(SLOT_ID, {
            header: true,
            icon: "icons/Image.svg",
            tooltip: settings.store.animate ? "Member List Banners (Animated)" : "Member List Banners",
            label: "Member List Banners",
            active: settings.store.animate,
            color: settings.store.animate ? "brand" : "default",
            animate: settings.store.animate,
            preferNameplate: settings.store.preferNameplate,
            onClick(event) {
                void inspectMemberBanner(event);
            },
        });
        void dataStore.get<Record<string, string>>(DATASTORE_KEY)
            .then(saved => {
                if (!running || !saved || typeof saved !== "object") return;
                bannerCache = { ...saved, ...bannerCache };
            })
            .catch(() => {});
    },

    stop() {
        running = false;
        void dataStore.set(DATASTORE_KEY, bannerCache);
        bannerCache = {};
        removeSlot?.();
        removeSlot = null;
        removeStyle?.();
        removeStyle = null;
    },

    gateway: {
        READY(data: Record<string, any>) {
            cacheUserBanner(data?.user);
            if (Array.isArray(data?.users)) {
                for (const u of data.users) cacheUserBanner(u);
            }
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) {
                    if (Array.isArray(g?.members)) {
                        for (const m of g.members) cacheMemberBanner(m, g.id);
                    }
                }
            }
        },
        GUILD_CREATE(g: Record<string, any>) {
            if (Array.isArray(g?.members)) {
                for (const m of g.members) cacheMemberBanner(m, g.id);
            }
        },
        GUILD_MEMBER_ADD(m: Record<string, any>) {
            cacheMemberBanner(m);
        },
        GUILD_MEMBER_UPDATE(m: Record<string, any>) {
            cacheMemberBanner(m);
        },
        GUILD_MEMBERS_CHUNK(data: Record<string, any>) {
            if (Array.isArray(data?.members)) {
                for (const m of data.members) cacheMemberBanner(m, data.guild_id);
            }
        },
        MESSAGE_CREATE(msg: Record<string, any>) {
            cacheUserBanner(msg?.author);
            if (msg?.member && msg?.guild_id) {
                cacheMemberBanner({ ...msg.member, user: msg.author }, msg.guild_id);
            }
        },
        USER_UPDATE(user: Record<string, any>) {
            cacheUserBanner(user);
        },
    },
});
