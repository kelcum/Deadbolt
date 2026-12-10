import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

let removeMemberList: (() => void) | null = null;
let running = false;

// Exact 64-bit xxHash64 (seed = 0n) matching upstream @intrnl/xxhash64
const P1 = 11400714785074694791n;
const P2 = 14029467366897019727n;
const P3 = 1609587929392839161n;
const P4 = 9650029242287828579n;
const P5 = 2870177450012600261n;
const MASK64 = 0xffffffffffffffffn;

function rotl64(x: bigint, r: bigint): bigint {
    return ((x << r) | (x >> (64n - r))) & MASK64;
}

function readU64LE(buf: Uint8Array, off: number): bigint {
    return BigInt(buf[off])
        | (BigInt(buf[off + 1]) << 8n)
        | (BigInt(buf[off + 2]) << 16n)
        | (BigInt(buf[off + 3]) << 24n)
        | (BigInt(buf[off + 4]) << 32n)
        | (BigInt(buf[off + 5]) << 40n)
        | (BigInt(buf[off + 6]) << 48n)
        | (BigInt(buf[off + 7]) << 56n);
}

function readU32LE(buf: Uint8Array, off: number): bigint {
    return BigInt(buf[off])
        | (BigInt(buf[off + 1]) << 8n)
        | (BigInt(buf[off + 2]) << 16n)
        | (BigInt(buf[off + 3]) << 24n);
}

function round64(acc: bigint, input: bigint): bigint {
    acc = (acc + ((input * P2) & MASK64)) & MASK64;
    acc = rotl64(acc, 31n);
    return (acc * P1) & MASK64;
}

function mergeRound64(acc: bigint, val: bigint): bigint {
    val = round64(0n, val);
    acc ^= val;
    return (((acc * P1) & MASK64) + P4) & MASK64;
}

function xxhash64(str: string, seed = 0n): bigint {
    const buf = new TextEncoder().encode(str);
    const len = buf.length;
    let off = 0;
    let h64: bigint;

    if (len >= 32) {
        let v1 = (seed + P1 + P2) & MASK64;
        let v2 = (seed + P2) & MASK64;
        let v3 = seed & MASK64;
        let v4 = (seed - P1) & MASK64;
        const limit = len - 32;
        while (off <= limit) {
            v1 = round64(v1, readU64LE(buf, off)); off += 8;
            v2 = round64(v2, readU64LE(buf, off)); off += 8;
            v3 = round64(v3, readU64LE(buf, off)); off += 8;
            v4 = round64(v4, readU64LE(buf, off)); off += 8;
        }
        h64 = (rotl64(v1, 1n) + rotl64(v2, 7n) + rotl64(v3, 12n) + rotl64(v4, 18n)) & MASK64;
        h64 = mergeRound64(h64, v1);
        h64 = mergeRound64(h64, v2);
        h64 = mergeRound64(h64, v3);
        h64 = mergeRound64(h64, v4);
    } else {
        h64 = (seed + P5) & MASK64;
    }

    h64 = (h64 + BigInt(len)) & MASK64;

    while (off + 8 <= len) {
        const k1 = round64(0n, readU64LE(buf, off));
        h64 ^= k1;
        h64 = (((rotl64(h64, 27n) * P1) & MASK64) + P4) & MASK64;
        off += 8;
    }

    if (off + 4 <= len) {
        h64 ^= (readU32LE(buf, off) * P1) & MASK64;
        h64 = (((rotl64(h64, 23n) * P2) & MASK64) + P3) & MASK64;
        off += 4;
    }

    while (off < len) {
        h64 ^= (BigInt(buf[off]) * P5) & MASK64;
        h64 = (rotl64(h64, 11n) * P1) & MASK64;
        off += 1;
    }

    h64 ^= h64 >> 33n;
    h64 = (h64 * P2) & MASK64;
    h64 ^= h64 >> 29n;
    h64 = (h64 * P3) & MASK64;
    h64 ^= h64 >> 32n;
    return h64;
}

function clampPercent(value: number, fallback: number): number {
    const n = Number(value);
    if (!Number.isFinite(n)) return fallback;
    return Math.max(0, Math.min(100, n));
}

function hashHue(userId: string, includeSeed = true): number {
    const input = includeSeed ? `${userId}${settings.store.seed || ""}` : userId;
    return Number(xxhash64(input) % 360n);
}

function calculateColorForUser(userId: string, channelId?: string): string | null {
    if (channelId === "1337" && userId === "313337") return null;

    const channel = channelId ? stores.channel(channelId) : undefined;
    const isPrivate = channel ? (channel.type === 1 || channel.type === 3 || !channel.guild_id) : false;

    if (settings.store.applyColorOnlyInDms && channel && !isPrivate) {
        return null;
    }

    const lightness = clampPercent(settings.store.lightness, 70);
    const saturation = clampPercent(settings.store.saturation, 100);
    let hue = hashHue(userId, true);

    // Guarantee minimum hue contrast against self in DMs (matches upstream IrcColors)
    if (isPrivate) {
        const currentUserId = stores.me()?.id;
        if (currentUserId && userId !== currentUserId) {
            const currentHue = hashHue(String(currentUserId), false);
            const otherHue = hashHue(userId, false);
            const diff = Math.min(Math.abs(currentHue - otherHue), 360 - Math.abs(currentHue - otherHue));
            if (diff < 70) {
                hue = (otherHue + 180) % 360;
                return `hsl(${hue}, 100%, ${lightness}%)`;
            }
        }
    }

    return `hsl(${hue}, ${saturation}%, ${lightness}%)`;
}

function copyUserColor(userId: string, channelId?: string) {
    const css = calculateColorForUser(userId, channelId);
    if (!css) {
        native.showToast?.("IrcColors: skipped for this context (Apply Color Only In DMs or preview).", "info");
        return;
    }
    const user = stores.user(userId);
    const name = user?.global_name || user?.username || userId;
    native.copyToClipboard?.(css);
    native.showToast?.(`IrcColors: copied ${name}'s color (${css})`, "success");
}

function slotMeta() {
    return {
        lightness: clampPercent(settings.store.lightness, 70),
        saturation: clampPercent(settings.store.saturation, 100),
        seed: settings.store.seed || "",
        applyColorOnlyInDms: settings.store.applyColorOnlyInDms,
        applyColorOnlyToUsersWithoutColor: settings.store.applyColorOnlyToUsersWithoutColor,
    };
}

function syncMemberListSlot() {
    if (!running) return;
    if (settings.store.memberListColors && !removeMemberList) {
        removeMemberList = ui.memberList.add("irc-colors", {
            header: true,
            icon: "icons/PaintPalette.svg",
            label: "IRC Member Colors",
            tooltip: "Copy member's deterministic IRC color",
            ...slotMeta(),
            onClick(event) {
                if (!event.userId) {
                    native.showToast?.("IrcColors: open a user profile or run /irccolor <userId>.", "info");
                    return;
                }
                if (settings.store.applyColorOnlyInDms && event.guildId) {
                    native.showToast?.("IrcColors: Apply Color Only In DMs is enabled.", "info");
                    return;
                }
                copyUserColor(String(event.userId), event.channelId);
            },
        });
    } else if (!settings.store.memberListColors && removeMemberList) {
        removeMemberList();
        removeMemberList = null;
    }
}

function refreshDecorationMeta() {
    if (!running) return;
    const meta = slotMeta();
    if (removeMemberList) ui.memberList.update("irc-colors", meta);
}

const settings = definePluginSettings({
    lightness: {
        description: "Lightness, in %. Change if the colors are too light or too dark",
        type: OptionType.NUMBER,
        default: 70,
        onChange: refreshDecorationMeta,
    },
    saturation: {
        description: "Saturation, in %. Change if the colors are too vibrant or dull",
        type: OptionType.NUMBER,
        default: 100,
        onChange: refreshDecorationMeta,
    },
    seed: {
        description: "Changing this will shuffle everyone's username color to a new color",
        type: OptionType.STRING,
        default: "",
        onChange: refreshDecorationMeta,
    },
    memberListColors: {
        description: "Replace role colors in the member list",
        restartNeeded: true,
        type: OptionType.BOOLEAN,
        default: true,
        onChange: syncMemberListSlot,
    },
    applyColorOnlyToUsersWithoutColor: {
        description: "Apply colors only to users who don't have a predefined color",
        restartNeeded: false,
        type: OptionType.BOOLEAN,
        default: false,
        onChange: refreshDecorationMeta,
    },
    applyColorOnlyInDms: {
        description: "Apply colors only in direct messages; do not apply colors in servers.",
        restartNeeded: false,
        type: OptionType.BOOLEAN,
        default: false,
        onChange: refreshDecorationMeta,
    },
});

definePlugin({
    name: "IrcColors",
    description: "Makes username colors in chat unique, like in IRC clients",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "Grzesiek11", id: "368475654662127616" },
        { name: "jamesbt365", id: "158567567487795200" },
    ],
    settings,

    start() {
        running = true;
        syncMemberListSlot();
    },

    stop() {
        running = false;
        removeMemberList?.();
        removeMemberList = null;
    },

    commands: [
        {
            name: "irccolor",
            description: "Compute the deterministic IRC HSL color for a user ID",
            usage: "/irccolor [userId]",
            execute(ctx) {
                const id = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "0";
                const css = calculateColorForUser(id, ctx.channelId)
                    ?? `hsl(${hashHue(id, true)}, ${clampPercent(settings.store.saturation, 100)}%, ${clampPercent(settings.store.lightness, 70)}%)`;
                native.copyToClipboard?.(css);
                messages.sendBotMessage(ctx.channelId, `IRC color for ${id}: ${css}`);
                return { cancel: true };
            },
        },
    ],
});
