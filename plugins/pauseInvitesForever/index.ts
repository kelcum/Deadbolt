const { definePlugin, RestAPI, native, stores, ui } = equicord;

const channelToGuild = new Map<string, string>();
const guildFeatures = new Map<string, string[]>();
let removeMenu: (() => void) | null = null;

function recordGuild(g: { id?: string; features?: unknown; channels?: { id?: string }[] }): void {
    if (typeof g?.id !== "string") return;
    if (Array.isArray(g.features)) {
        guildFeatures.set(g.id, g.features.map(String));
    }
    if (Array.isArray(g.channels)) {
        for (const ch of g.channels) {
            if (typeof ch?.id === "string") channelToGuild.set(ch.id, g.id);
        }
    }
}

function hydrateFromStores(): void {
    for (const g of stores.guilds()) recordGuild(g);
    for (const ch of stores.channels()) {
        if (typeof ch?.id === "string" && typeof ch?.guild_id === "string") {
            channelToGuild.set(ch.id, ch.guild_id);
        }
    }
}

async function resolveGuildFeatures(guildId: string): Promise<string[]> {
    const cached = guildFeatures.get(guildId);
    if (cached) return cached;
    const storeFeatures = stores.guild(guildId)?.features;
    if (Array.isArray(storeFeatures)) {
        const list = storeFeatures.map(String);
        guildFeatures.set(guildId, list);
        return list;
    }
    const { body } = await RestAPI.get<{ features?: unknown }>(`/guilds/${guildId}`);
    const fetched = Array.isArray(body?.features) ? body.features.map(String) : [];
    guildFeatures.set(guildId, fetched);
    return fetched;
}

function setInvitesPaused(guildId: string, pause: boolean): void {
    const cached = guildFeatures.get(guildId) ?? (
        Array.isArray(stores.guild(guildId)?.features)
            ? (stores.guild(guildId)!.features as unknown[]).map(String)
            : null
    );

    const apply = (current: string[]) => {
        const cur = new Set(current);
        if (pause) cur.add("INVITES_DISABLED");
        else cur.delete("INVITES_DISABLED");
        const next = [...cur];
        return RestAPI.patch({ url: `/guilds/${guildId}`, body: { features: next } }).then(() => {
            guildFeatures.set(guildId, next);
            native.showToast?.(pause ? "Paused invites indefinitely." : "Resumed invites.", "success");
        });
    };

    const run = cached ? apply(cached) : resolveGuildFeatures(guildId).then(apply);
    run.catch(() => native.showToast?.("Failed to update guild invite pause state.", "danger"));
}

definePlugin({
    name: "PauseInvitesForever",
    description: "Brings back the option to pause invites indefinitely that stupit Discord removed.",
    authors: [
        { name: "Dolfies", id: "852892297661906993" },
        { name: "amia", id: "142007603549962240" },
    ],
    tags: ["Servers"],

    start() {
        hydrateFromStores();
        removeMenu = ui.contextMenus.add("guild-context", {
            id: "vc-pause-invites-forever",
            label: "Pause / Resume Invites Forever",
            icon: "icons/Pause.svg",
            async onClick(event) {
                const guildId = event.guildId;
                if (!guildId) return;
                try {
                    const features = await resolveGuildFeatures(guildId);
                    const currentlyPaused = features.includes("INVITES_DISABLED");
                    setInvitesPaused(guildId, !currentlyPaused);
                } catch {
                    native.showToast?.("Failed to load guild invite state.", "danger");
                }
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
        channelToGuild.clear();
        guildFeatures.clear();
    },

    gateway: {
        READY(data: { guilds?: any[] }) {
            if (Array.isArray(data?.guilds)) {
                for (const g of data.guilds) recordGuild(g);
            }
        },
        GUILD_CREATE(g: any) {
            recordGuild(g);
        },
        GUILD_UPDATE(g: any) {
            recordGuild(g);
        },
        GUILD_DELETE(g: { id?: string }) {
            if (typeof g?.id !== "string") return;
            guildFeatures.delete(g.id);
            for (const [cid, gid] of channelToGuild) {
                if (gid === g.id) channelToGuild.delete(cid);
            }
        },
        CHANNEL_CREATE(ch: { id?: string; guild_id?: string }) {
            if (typeof ch?.id === "string" && typeof ch?.guild_id === "string") {
                channelToGuild.set(ch.id, ch.guild_id);
            }
        },
        CHANNEL_DELETE(ch: { id?: string }) {
            if (typeof ch?.id === "string") channelToGuild.delete(ch.id);
        },
    },

    commands: [
        {
            name: "pauseinvites",
            description: "Pause server invites indefinitely",
            usage: "/pauseinvites [guildId]",
            execute(ctx) {
                const guildId = ctx.args[0] || channelToGuild.get(ctx.channelId) || stores.channel(ctx.channelId)?.guild_id;
                if (!guildId) {
                    native.showToast?.("PauseInvitesForever: run inside a server channel or pass a guild ID.", "warning");
                    return { cancel: true };
                }
                setInvitesPaused(String(guildId), true);
                return { cancel: true };
            },
        },
        {
            name: "resumeinvites",
            description: "Resume paused server invites",
            usage: "/resumeinvites [guildId]",
            execute(ctx) {
                const guildId = ctx.args[0] || channelToGuild.get(ctx.channelId) || stores.channel(ctx.channelId)?.guild_id;
                if (!guildId) {
                    native.showToast?.("PauseInvitesForever: run inside a server channel or pass a guild ID.", "warning");
                    return { cancel: true };
                }
                setInvitesPaused(String(guildId), false);
                return { cancel: true };
            },
        },
    ],
});
