const { definePlugin, ui, stores, messages, native, RestAPI, files } = equicord;

const STICKER_EXT: Record<number, string> = {
    1: "png",
    2: "apng",
    3: "json",
    4: "gif",
};

interface DumpedAsset {
    kind: "emoji" | "sticker";
    id: string;
    name: string;
    filename: string;
    ext: string;
    url: string;
}

function sanitizeName(name: unknown, fallback: string): string {
    const raw = typeof name === "string" && name.trim() ? name.trim() : fallback;
    return raw.replace(/[<>:"/\\|?*]/g, "_");
}

function formatEmojiAssets(emojis: any[]): DumpedAsset[] {
    const out: DumpedAsset[] = [];
    for (const e of emojis) {
        if (!e?.id) continue;
        const id = String(e.id);
        const ext = e.animated ? "gif" : "png";
        const name = sanitizeName(e.name, "emoji");
        out.push({
            kind: "emoji",
            id,
            name,
            ext,
            filename: `${name}_${id}.${ext}`,
            url: `https://cdn.discordapp.com/emojis/${id}.${ext}?size=512&quality=lossless`,
        });
    }
    return out;
}

function formatStickerAssets(stickers: any[]): DumpedAsset[] {
    const out: DumpedAsset[] = [];
    for (const s of stickers) {
        if (!s?.id) continue;
        const id = String(s.id);
        const formatType = Number(s.format_type);
        const ext = STICKER_EXT[formatType] ?? "png";
        const name = sanitizeName(s.name, "sticker");
        const url = formatType === 3
            ? `https://cdn.discordapp.com/stickers/${id}.json`
            : `https://media.discordapp.net/stickers/${id}.${formatType === 2 ? "png" : ext}?size=4096&lossless=true`;
        out.push({
            kind: "sticker",
            id,
            name,
            ext,
            filename: `${name}_${id}.${ext}`,
            url,
        });
    }
    return out;
}

async function resolveGuildAssets(guildId: string, kind: "emojis" | "stickers" | "all", allowRest = true): Promise<DumpedAsset[]> {
    const guild = stores.guild(guildId);
    const out: DumpedAsset[] = [];

    if (kind === "emojis" || kind === "all") {
        let emojis = Array.isArray(guild?.emojis) ? formatEmojiAssets(guild.emojis) : [];
        if (emojis.length === 0 && allowRest) {
            try {
                const res = await RestAPI.get<any[]>({ url: `/guilds/${guildId}/emojis` });
                if (Array.isArray(res.body)) emojis = formatEmojiAssets(res.body);
            } catch {
                // ignore
            }
        }
        out.push(...emojis);
    }

    if (kind === "stickers" || kind === "all") {
        let stickers = Array.isArray(guild?.stickers) ? formatStickerAssets(guild.stickers) : [];
        if (stickers.length === 0 && allowRest) {
            try {
                const res = await RestAPI.get<any[]>({ url: `/guilds/${guildId}/stickers` });
                if (Array.isArray(res.body)) stickers = formatStickerAssets(res.body);
            } catch {
                // ignore
            }
        }
        out.push(...stickers);
    }

    return out;
}

function dumpCachedGuildAssets(guildId: string, kind: "emojis" | "stickers" | "all"): DumpedAsset[] {
    const guild = stores.guild(guildId);
    if (!guild) return [];
    const out: DumpedAsset[] = [];
    if ((kind === "emojis" || kind === "all") && Array.isArray(guild.emojis)) {
        out.push(...formatEmojiAssets(guild.emojis));
    }
    if ((kind === "stickers" || kind === "all") && Array.isArray(guild.stickers)) {
        out.push(...formatStickerAssets(guild.stickers));
    }
    return out;
}

async function saveAssetsManifest(guildId: string, guildName: string, kind: string, assets: DumpedAsset[]): Promise<boolean> {
    const safeGuild = sanitizeName(guildName, guildId);
    const payload = JSON.stringify({
        guildId,
        guildName,
        type: kind,
        count: assets.length,
        assets,
    }, null, 2);
    return files.saveJson(`${safeGuild}-${kind}.json`, payload);
}

let active = false;
const cleanups: (() => void)[] = [];

definePlugin({
    name: "GuildPickerDumper",
    description: "Context menu to dump and download a server's emojis and stickers.",
    tags: ["Emotes", "Servers", "Utility"],
    authors: [
        { name: "Cortex", id: "913205935319691335" },
        { name: "Samwich", id: "976176454511509554" },
        { name: "synthxcx", id: "1116836557396119613" },
        { name: "thororen", id: "848339671629299742" },
    ],

    start() {
        active = true;
        const dumpFromEvent = (kind: "emojis" | "stickers") => async (event: Equicord.UiClickEvent) => {
            const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined) || "";
            if (!guildId) {
                native.showToast?.("GuildPickerDumper: no server in context (use /dumpguild <guildId>)", "warning");
                return;
            }
            const assets = await resolveGuildAssets(guildId, kind, true);
            if (!active) return;
            const guildName = stores.guild(guildId)?.name || guildId;
            if (assets.length === 0) {
                native.showToast?.(`GuildPickerDumper: no ${kind} found in ${guildName}`, "info");
                return;
            }
            const urls = assets.map(a => a.url);
            native.copyToClipboard?.(urls.join("\n"));
            native.showToast?.(`GuildPickerDumper: copied ${urls.length} ${kind} URL(s) from ${guildName}`, "success");
            ui.modals.confirm({
                title: `${guildName} · ${assets.length} ${kind}`,
                body: `Copied ${assets.length} ${kind} URL(s) to clipboard.\n\nSave a JSON manifest with filenames & CDN links?`,
                confirmText: "Save JSON",
                onConfirm() {
                    if (!active) return;
                    void saveAssetsManifest(guildId, guildName, kind, assets).then(saved => {
                        if (active && saved) native.showToast?.(`Saved ${guildName}-${kind}.json`, "success");
                    });
                },
            });
        };

        for (const navId of ["guild-context", "guild-header-popout"] as const) {
            cleanups.push(
                ui.contextMenus.add(navId, {
                    icon: "icons/Download.svg",
                    id: "emoji.download",
                    label: "Download Emojis",
                    subtext: "Copy emoji CDN links",
                    onClick: dumpFromEvent("emojis"),
                }),
                ui.contextMenus.add(navId, {
                    icon: "icons/Download.svg",
                    id: "sticker.download",
                    label: "Download Stickers",
                    subtext: "Copy sticker CDN links",
                    onClick: dumpFromEvent("stickers"),
                }),
            );
        }
    },

    stop() {
        active = false;
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "dumpguild",
            description: "Copy all emoji and/or sticker CDN URLs for a server to your clipboard",
            usage: "/dumpguild <guildId> [emojis|stickers|all] [save]",
            execute(ctx) {
                const guildId = ctx.args[0] || stores.channel(ctx.channelId)?.guild_id || "";
                const kindRaw = (ctx.args[1] || "all").toLowerCase();
                const kind = kindRaw === "emojis" || kindRaw === "stickers" ? kindRaw : "all";
                const shouldSave = ctx.args.some(a => a.toLowerCase() === "save");
                if (!guildId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /dumpguild <guildId> [emojis|stickers|all] [save]");
                    return { cancel: true };
                }
                const guildName = stores.guild(guildId)?.name || guildId;
                const cached = dumpCachedGuildAssets(guildId, kind);
                if (cached.length > 0 && kind !== "all") {
                    native.copyToClipboard?.(cached.map(a => a.url).join("\n"));
                    messages.sendBotMessage(ctx.channelId, `Copied ${cached.length} ${kind} URL(s) from server ${guildId} to clipboard.`);
                    if (shouldSave) void saveAssetsManifest(guildId, guildName, kind, cached);
                    return { cancel: true };
                }
                void resolveGuildAssets(guildId, kind, true).then(fetched => {
                    if (!active) return;
                    if (fetched.length === 0) {
                        messages.sendBotMessage(ctx.channelId, `No ${kind} found for server ${guildId}.`);
                        return;
                    }
                    native.copyToClipboard?.(fetched.map(a => a.url).join("\n"));
                    messages.sendBotMessage(ctx.channelId, `Copied ${fetched.length} ${kind} URL(s) from server ${guildId} to clipboard.`);
                    if (shouldSave) void saveAssetsManifest(guildId, guildName, kind, fetched);
                });
                return { cancel: true };
            },
        },
    ],
});
