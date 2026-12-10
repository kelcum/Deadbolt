const { definePlugin, stores, users, messages, native } = equicord;

const IMAGE_EXTENSION = /\.(?:png|jpe?g|gif|webp|avif|bmp)(?:$|[?#])/i;

function defaultAvatarIndex(userId: string, discriminator?: string | null): number {
    if (discriminator && discriminator !== "0" && /^\d+$/.test(discriminator)) {
        return Number(discriminator) % 5;
    }
    if (/^\d+$/.test(userId)) {
        return Number((BigInt(userId) >> 22n) % 6n);
    }
    return 0;
}

function resolveAvatarUrl(userId: string, guildId?: string, noServerPfp = false): string {
    if (guildId && !noServerPfp) {
        const guild = stores.guild(guildId);
        const member = Array.isArray(guild?.members)
            ? guild.members.find((m: any) => String(m?.user?.id ?? m?.user_id ?? "") === userId)
            : undefined;
        if (typeof member?.avatar === "string" && member.avatar) {
            return `https://cdn.discordapp.com/guilds/${guildId}/users/${userId}/avatars/${member.avatar}.png?size=256`;
        }
    }
    const user = stores.user(userId) ?? users.get(userId);
    if (user?.avatar) {
        return `https://cdn.discordapp.com/avatars/${userId}/${user.avatar}.png?size=256`;
    }
    const index = defaultAvatarIndex(userId, (user as Record<string, any> | undefined)?.discriminator);
    return `https://cdn.discordapp.com/embed/avatars/${index}.png`;
}

function findRecentImageUrl(channelId: string): string | undefined {
    const recent = stores.messages(channelId, 20).reverse();
    for (const msg of recent) {
        if (Array.isArray(msg?.attachments)) {
            for (const att of msg.attachments) {
                const url = String(att?.url ?? att?.proxy_url ?? "");
                if (!url) continue;
                if (String(att?.content_type ?? "").startsWith("image/") || IMAGE_EXTENSION.test(url)) {
                    return url;
                }
            }
        }
        if (Array.isArray(msg?.embeds)) {
            for (const emb of msg.embeds) {
                const url = String(emb?.image?.url ?? emb?.thumbnail?.url ?? "");
                if (url.startsWith("http://") || url.startsWith("https://")) return url;
            }
        }
    }
    return undefined;
}

function findUserIdByName(channelId: string, query: string): string | undefined {
    const lower = query.toLowerCase();
    const guildId = stores.channel(channelId)?.guild_id;
    if (guildId) {
        const guild = stores.guild(guildId);
        if (Array.isArray(guild?.members)) {
            const match = guild.members.find((m: any) => {
                const u = m?.user;
                return String(m?.nick ?? "").toLowerCase() === lower
                    || String(u?.username ?? "").toLowerCase() === lower
                    || String(u?.global_name ?? "").toLowerCase() === lower;
            });
            if (match?.user?.id) return String(match.user.id);
        }
    }
    const friend = stores.friends().find(r => {
        const u = r?.user ?? (r?.id ? stores.user(String(r.id)) : undefined);
        return String(u?.username ?? "").toLowerCase() === lower
            || String(u?.global_name ?? "").toLowerCase() === lower;
    });
    return friend?.id ? String(friend.id) : undefined;
}

definePlugin({
    name: "PetPet",
    description: "Adds a /petpet slash command to create headpet gifs from any image",
    tags: ["Fun", "Commands"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "u32", id: "1063237286818488351" },
    ],

    commands: [
        {
            name: "petpet",
            description: "Create a petpet gif. You can only specify one of the image options",
            usage: "/petpet [userId|@mention|username|imageUrl|image] [--no-server-pfp] [delay=20]",
            execute(ctx) {
                let noServerPfp = false;
                let delay: number | undefined;
                const positional: string[] = [];

                for (const token of ctx.args) {
                    const lower = token.toLowerCase();
                    if (lower === "--no-server-pfp" || lower === "no-server-pfp" || lower === "no-server-pfp=true") {
                        noServerPfp = true;
                    } else if (lower.startsWith("delay=")) {
                        delay = Number(token.slice(6));
                    } else {
                        positional.push(token);
                    }
                }

                if (delay !== undefined && (Number.isNaN(delay) || delay < 20)) {
                    messages.sendBotMessage(ctx.channelId, "Delay must be at least 20.");
                    return { cancel: true };
                }

                const raw = positional.join(" ").trim().replace(/^<(.+)>$/, "$1");
                const guildId = stores.channel(ctx.channelId)?.guild_id
                    ? String(stores.channel(ctx.channelId)!.guild_id)
                    : undefined;

                let imageUrl = "";
                if (raw.startsWith("http://") || raw.startsWith("https://")) {
                    imageUrl = raw;
                } else if (raw.toLowerCase() === "image" || raw.toLowerCase() === "last") {
                    const found = findRecentImageUrl(ctx.channelId);
                    if (!found) {
                        messages.sendBotMessage(ctx.channelId, "No recent image attachment found in this channel.");
                        return { cancel: true };
                    }
                    imageUrl = found;
                } else if (!raw) {
                    const selfId = stores.me()?.id;
                    if (!selfId) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /petpet <userId|imageUrl>");
                        return { cancel: true };
                    }
                    imageUrl = resolveAvatarUrl(String(selfId), guildId, noServerPfp);
                } else {
                    const mentionMatch = raw.match(/^@?!?(\d+)$/) ?? raw.match(/^(\d+)$/);
                    const userId = mentionMatch?.[1] ?? findUserIdByName(ctx.channelId, raw);
                    if (!userId) {
                        messages.sendBotMessage(ctx.channelId, `Could not resolve user or image URL from "${raw}". Usage: /petpet <userId|imageUrl>`);
                        return { cancel: true };
                    }
                    imageUrl = resolveAvatarUrl(userId, guildId, noServerPfp);
                }
                const petUrl = `https://api.popcat.xyz/pet?image=${encodeURIComponent(imageUrl)}`;
                native.copyToClipboard?.(petUrl);
                return { content: petUrl };
            },
        },
    ],
});
