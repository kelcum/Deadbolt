import { sendBotMessage } from "@api/Commands";
import { saveBytes } from "@api/Files";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings, migrateSettingsFromPlugin } from "@api/Settings";
import { ChannelStore, GuildStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

interface RawUser {
    id: string;
    username: string;
    discriminator?: string;
    global_name?: string | null;
    avatar?: string | null;
    bot?: boolean;
}

interface RawAttachment {
    id: string;
    filename: string;
    url: string;
    size?: number;
    content_type?: string;
}

interface RawEmbedField {
    name: string;
    value: string;
    inline?: boolean;
}

interface RawEmbed {
    type?: string;
    title?: string;
    description?: string;
    url?: string;
    color?: number;
    timestamp?: string;
    provider?: { name?: string; };
    author?: { name?: string; url?: string; icon_url?: string; };
    footer?: { text?: string; icon_url?: string; };
    image?: { url?: string; };
    thumbnail?: { url?: string; };
    video?: { url?: string; };
    fields?: RawEmbedField[];
}

interface RawReaction {
    count: number;
    emoji: { id?: string | null; name?: string | null; animated?: boolean; };
}

interface RawSticker {
    id: string;
    name: string;
}

interface RawMessage {
    id: string;
    type: number;
    content: string;
    timestamp: string;
    edited_timestamp?: string | null;
    pinned?: boolean;
    author: RawUser;
    attachments: RawAttachment[];
    embeds: RawEmbed[];
    mentions: RawUser[];
    reactions?: RawReaction[];
    sticker_items?: RawSticker[];
    message_reference?: { message_id?: string; };
    referenced_message?: RawMessage | null;
}

interface ExportMeta {
    title: string;
    kind: string;
    guildName?: string;
    exportedBy: string;
    exportedById: string;
    range: string;
    exportedAt: Date;
    truncatedAt?: number;
}

interface Resolver {
    user(id: string): string;
    channel(id: string): string;
    role(id: string): string;
}

type Source =
    | { kind: "time"; since: number; label: string; }
    | { kind: "message"; messageId: string; label: string; };

interface OutputFile {
    name: string;
    parts: string[];
}

const RANGE_HELP = "Use today or a time like 30m, 12h, 3d, 2w, 1mo, 1y or 1d12h.";

migrateSettingsFromPlugin("ChatExport", "BetterChatExports", "enabled", "formats", "maxMessages", "defaultRange", "menuRanges", "theme", "accentColor", "layout", "fontSize", "showAvatars", "showEmbeds", "showReactions", "use24Hour", "pageTitle", "footerText", "customCss");

const settings = definePluginSettings({
    olderMessages: {
        type: OptionType.SLIDER,
        description: "How many older messages to load before exporting, on top of the ones already loaded. Loads 100 at a time with a pause between, like scrolling up.",
        markers: [0, 250, 500, 1000, 2000],
        default: 500,
        stickToMarkers: true
    },
    timestamps: {
        type: OptionType.BOOLEAN,
        description: "Put the date and time in front of each message in text and HTML exports.",
        default: true
    },
    formats: {
        type: OptionType.SELECT,
        description: "Which files to create when you export.",
        options: [
            { label: "Both (.txt and .html)", value: "both", default: true },
            { label: "Text only (.txt)", value: "txt" },
            { label: "Web page only (.html)", value: "html" }
        ]
    },
    maxMessages: {
        type: OptionType.SLIDER,
        description: "Most messages a single export will fetch. Bigger exports take longer.",
        markers: [1000, 5000, 10000, 25000, 50000],
        default: 10000
    },
    defaultRange: {
        type: OptionType.STRING,
        description: `Default timing, used by the "Default" menu item and by /exportchat when you give no timing. ${RANGE_HELP}`,
        default: "24h",
        isValid: (value: string) => validateRange(value.trim()) || RANGE_HELP
    },
    menuRanges: {
        type: OptionType.STRING,
        description: `Timings shown in the Export Chat menu, separated by commas. Add your own, like 6h, 2w or 1mo. ${RANGE_HELP}`,
        default: "today, 24h, 3d, 7d",
        isValid: (value: string) => validateRangeList(value)
    },
    theme: {
        type: OptionType.SELECT,
        description: "Color theme of the exported .html page.",
        options: [
            { label: "Dark (default)", value: "dark", default: true },
            { label: "Discord dark", value: "discord" },
            { label: "Midnight blue", value: "midnight" },
            { label: "Light", value: "light" }
        ]
    },
    accentColor: {
        type: OptionType.STRING,
        description: "Accent color of the .html page, as a hex color.",
        default: "#5865f2",
        placeholder: "#5865f2",
        isValid: (value: string) => HEX_COLOR.test(value.trim()) || "Use a hex color like #5865f2."
    },
    layout: {
        type: OptionType.SELECT,
        description: "How roomy the .html page is.",
        options: [
            { label: "Cozy (default)", value: "cozy", default: true },
            { label: "Compact", value: "compact" }
        ]
    },
    fontSize: {
        type: OptionType.SLIDER,
        description: "Text size of the .html page (px).",
        markers: [13, 14, 15, 16, 17, 18],
        default: 15
    },
    showAvatars: {
        type: OptionType.BOOLEAN,
        description: "Show profile pictures in the .html page.",
        default: true
    },
    showEmbeds: {
        type: OptionType.BOOLEAN,
        description: "Show embeds (link previews, bot embeds) in the .html page.",
        default: true
    },
    showReactions: {
        type: OptionType.BOOLEAN,
        description: "Show reactions in the .html page.",
        default: true
    },
    use24Hour: {
        type: OptionType.BOOLEAN,
        description: "Use 24-hour times (14:30 instead of 2:30 PM) in exports.",
        default: false
    },
    pageTitle: {
        type: OptionType.STRING,
        description: "Name shown at the top of the .html page.",
        default: "Transcript"
    },
    footerText: {
        type: OptionType.STRING,
        description: "Text at the bottom of the .html page. Leave blank for none.",
        default: "Exported with Deadbolt"
    },
    customCss: {
        type: OptionType.STRING,
        description: "Extra CSS added to the .html page, for full control over how it looks.",
        default: "",
        placeholder: ".name { color: gold; }"
    }
});

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const WEEKDAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const pad = (n: number) => String(n).padStart(2, "0");
const shortDate = (date: Date) => `${date.getMonth() + 1}/${date.getDate()}/${date.getFullYear()}`;
const longDate = (date: Date) => `${MONTHS[date.getMonth()]} ${date.getDate()}, ${date.getFullYear()}`;
const time12 = (date: Date) => `${date.getHours() % 12 || 12}:${pad(date.getMinutes())} ${date.getHours() < 12 ? "AM" : "PM"}`;
const clock = (date: Date) => settings.store.use24Hour ? `${pad(date.getHours())}:${pad(date.getMinutes())}` : time12(date);
const formatDateTime = (date: Date) => `${shortDate(date)}, ${clock(date)}`;
const loadedStamp = (date: Date) => `${pad(date.getMonth() + 1)}/${pad(date.getDate())}/${date.getFullYear()} ${clock(date)}`;

const HEX_COLOR = /^#[0-9a-f]{6}$/i;

const UNIT_WORDS: Record<string, string> = { m: "minute", h: "hour", d: "day", w: "week", mo: "month", y: "year" };

function validateRange(text: string) {
    return text.toLowerCase() === "today" || parseDuration(text) !== null;
}

function splitRanges(raw: string) {
    return raw.split(",").map(item => item.trim()).filter(Boolean);
}

function validateRangeList(value: string) {
    const items = splitRanges(value);
    if (!items.length) return "Add at least one timing.";
    if (items.length > 15) return "Use 15 timings or fewer.";
    const bad = items.find(item => !validateRange(item));
    return bad ? `"${bad}" isn't a valid timing. ${RANGE_HELP}` : true;
}

function describeDuration(text: string) {
    return [...text.trim().toLowerCase().replace(/\s+/g, "").matchAll(/(\d+)(mo|[mhdwy])/g)]
        .map(([, amount, unit]) => `${amount} ${UNIT_WORDS[unit]}${Number(amount) === 1 ? "" : "s"}`)
        .join(" ");
}

function rangeLabel(text: string) {
    return text.trim().toLowerCase() === "today" ? "Today" : `Last ${describeDuration(text)}`;
}

function sourceFromText(raw: string): Source | null {
    const text = raw.trim();
    if (text.toLowerCase() === "today") return { kind: "time", since: startOfToday(), label: "Today" };

    const duration = parseDuration(text);
    return duration === null ? null : { kind: "time", since: Date.now() - duration, label: rangeLabel(text) };
}

function defaultRangeText() {
    const text = settings.store.defaultRange.trim();
    return validateRange(text) ? text : "24h";
}

function menuRanges() {
    const items = splitRanges(settings.store.menuRanges).filter(validateRange).slice(0, 15);
    return items.length ? items : ["today", "24h", "3d", "7d"];
}

const UNIT_MS = {
    m: 60 * 1000,
    h: 60 * 60 * 1000,
    d: 24 * 60 * 60 * 1000,
    w: 7 * 24 * 60 * 60 * 1000,
    mo: 30 * 24 * 60 * 60 * 1000,
    y: 365 * 24 * 60 * 60 * 1000
} as const;

const DISCORD_EPOCH = 1420070400000;
const PAGE_SIZE = 100;

const LOADED = 50;

const pause = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));

function parseDuration(input: string): number | null {
    const text = input.trim().toLowerCase().replace(/\s+/g, "");
    if (!/^(?:\d+(?:mo|[mhdwy]))+$/.test(text)) return null;

    let total = 0;
    for (const match of text.matchAll(/(\d+)(mo|[mhdwy])/g)) {
        total += Number(match[1]) * UNIT_MS[match[2] as keyof typeof UNIT_MS];
    }
    return total > 0 ? total : null;
}

function startOfToday() {
    const date = new Date();
    date.setHours(0, 0, 0, 0);
    return date.getTime();
}

function timeToSnowflake(ms: number) {
    const clamped = Math.max(ms, DISCORD_EPOCH);
    return ((BigInt(clamped) - BigInt(DISCORD_EPOCH)) << 22n).toString();
}

function idBefore(id: string) {
    return (BigInt(id) - 1n).toString();
}

function displayTag(user: RawUser) {
    return user.discriminator && user.discriminator !== "0" ? `${user.username}#${user.discriminator}` : user.username;
}

function body(message: RawMessage) {
    const lines: string[] = [];
    if (message.content) lines.push(message.content);
    for (const attachment of message.attachments) lines.push(attachment.url);
    for (const sticker of message.sticker_items ?? []) lines.push(`[Sticker: ${sticker.name}]`);
    return lines.length ? lines.join("\n") : "[No text / Embed]";
}

async function buildText(messages: RawMessage[], meta: ExportMeta) {
    const header = [
        `Transcript: ${meta.title}`,
        `Type: ${meta.kind}`,
        ...(meta.guildName ? [`Server: ${meta.guildName}`] : []),
        `Exported By: ${meta.exportedBy} (${meta.exportedById})`,
        `Range: ${meta.range}`,
        `Messages: ${messages.length}`,
        ...(meta.truncatedAt ? [`Note: Stopped at ${meta.truncatedAt} messages (limit reached)`] : []),
        `Exported At: ${meta.exportedAt.toISOString()}`
    ];

    const entries = await inSlices(messages, message =>
        `${settings.store.timestamps ? `[${formatDateTime(new Date(message.timestamp))}] ` : ""}${displayTag(message.author)} (${message.author.id}):\n${body(message)}\n\n`);

    return [`${header.join("\n")}\n`, ...entries];
}

const GROUP_WINDOW_MS = 7 * 60 * 1000;
const CDN = "https://cdn.discordapp.com";

const SYSTEM_TEXT: Record<number, string> = {
    1: "added someone to the group.",
    2: "left the group.",
    3: "started a call.",
    4: "changed the group name.",
    5: "changed the group icon.",
    6: "pinned a message to this channel.",
    7: "joined the server.",
    8: "boosted the server.",
    9: "boosted the server.",
    10: "boosted the server.",
    11: "boosted the server.",
    18: "started a thread."
};

const NORMAL_TYPES = new Set([0, 19, 20, 23]);

interface Palette {
    scheme: "dark" | "light";
    bg: string;
    panel: string;
    panel2: string;
    line: string;
    text: string;
    strong: string;
    muted: string;
    link: string;
    code: string;
    quote: string;
    hover: string;
    spoiler: string;
    mentionText: string;
}

const PALETTES: Record<string, Palette> = {
    dark: { scheme: "dark", bg: "#080808", panel: "#111113", panel2: "#17171a", line: "#222226", text: "#dbdee1", strong: "#ffffff", muted: "#949ba4", link: "#00a8fc", code: "#0d0d0f", quote: "#4e5058", hover: "rgba(255,255,255,.025)", spoiler: "#1e1f22", mentionText: "#c9cdfb" },
    discord: { scheme: "dark", bg: "#1e1f22", panel: "#313338", panel2: "#2b2d31", line: "#3f4147", text: "#dbdee1", strong: "#ffffff", muted: "#949ba4", link: "#00a8fc", code: "#1e1f22", quote: "#4e5058", hover: "rgba(255,255,255,.03)", spoiler: "#1e1f22", mentionText: "#c9cdfb" },
    midnight: { scheme: "dark", bg: "#0b1020", panel: "#121a30", panel2: "#18223c", line: "#25314f", text: "#d7def2", strong: "#ffffff", muted: "#8d9bc0", link: "#5cc8ff", code: "#0a0f1f", quote: "#3a4a75", hover: "rgba(255,255,255,.03)", spoiler: "#0a0f1f", mentionText: "#c9d4ff" },
    light: { scheme: "light", bg: "#f2f3f5", panel: "#ffffff", panel2: "#f2f3f5", line: "#e3e5e8", text: "#313338", strong: "#060607", muted: "#5c5e66", link: "#0068e0", code: "#f2f3f5", quote: "#c4c9ce", hover: "rgba(0,0,0,.03)", spoiler: "#dfe1e5", mentionText: "#3c45a5" }
};

function accentRgb(hex: string) {
    const value = parseInt(hex.slice(1), 16);
    return `${(value >> 16) & 255},${(value >> 8) & 255},${value & 255}`;
}

function buildStyle() {
    const { theme, accentColor, layout, fontSize, customCss } = settings.store;
    const p = PALETTES[theme] ?? PALETTES.dark;
    const accent = HEX_COLOR.test(accentColor.trim()) ? accentColor.trim() : "#5865f2";
    const compact = layout === "compact";

    return `
:root{color-scheme:${p.scheme};--bg:${p.bg};--panel:${p.panel};--panel2:${p.panel2};--line:${p.line};--text:${p.text};--strong:${p.strong};--muted:${p.muted};--link:${p.link};--accent:${accent};--code:${p.code};--quote:${p.quote};--hover:${p.hover};--spoiler:${p.spoiler};--mention-bg:rgba(${accentRgb(accent)},.3);--mention-text:${p.mentionText}}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--text);font:${fontSize}px/1.4 "gg sans","Segoe UI",system-ui,-apple-system,Roboto,sans-serif}
.wrap{max-width:980px;margin:0 auto;padding:0 16px 48px}
.top{display:flex;align-items:center;gap:10px;padding:18px 0;border-bottom:1px solid var(--line)}
.brand{width:30px;height:30px;border-radius:9px;background:var(--accent);display:grid;place-items:center;font-weight:700;color:#fff;font-size:14px}
.brand-name{font-weight:700;color:var(--strong)}
.brand-sub{color:var(--muted);font-size:13px}
h1.title{margin:22px 0 4px;font-size:26px;overflow-wrap:anywhere;color:var(--strong)}
.chips{display:flex;flex-wrap:wrap;gap:8px;margin:14px 0 20px}
.chip{background:var(--panel);border:1px solid var(--line);border-radius:10px;padding:8px 12px;font-size:13px;max-width:100%;overflow-wrap:anywhere}
.chip b{display:block;color:var(--muted);font-weight:600;font-size:11px;text-transform:uppercase;letter-spacing:.6px;margin-bottom:2px}
.log{background:var(--panel);border:1px solid var(--line);border-radius:14px;padding:6px 0 12px;overflow:hidden}
.divider{display:flex;align-items:center;gap:12px;margin:18px 16px 6px;color:var(--muted);font-size:12px;font-weight:600}
.divider::before,.divider::after{content:"";flex:1;height:1px;background:var(--line)}
.msg{display:flex;gap:14px;padding:2px 16px;margin-top:14px}
.msg.compact{margin-top:0}
.msg:hover{background:var(--hover)}
.avatar{width:40px;height:40px;border-radius:50%;flex:none;margin-top:2px;background:var(--panel2)}
.gutter{width:40px;flex:none;font-size:10px;color:transparent;text-align:right;padding-top:5px}
.msg.compact:hover .gutter{color:var(--muted)}
.body{min-width:0;flex:1}
.meta{display:flex;align-items:baseline;gap:8px;flex-wrap:wrap}
.name{font-weight:600;color:var(--strong)}
.bot-tag{background:var(--accent);color:#fff;font-size:10px;font-weight:700;padding:1px 5px;border-radius:4px;text-transform:uppercase;align-self:center}
.pin{font-size:11px;color:var(--muted)}
time{color:var(--muted);font-size:12px}
.content{overflow-wrap:anywhere}
.edited{color:var(--muted);font-size:11px;margin-left:4px}
a{color:var(--link);text-decoration:none}
a:hover{text-decoration:underline}
.mention{background:var(--mention-bg);color:var(--mention-text);border-radius:4px;padding:0 3px;font-weight:500}
.emoji{width:22px;height:22px;vertical-align:-5px}
.h1{font-size:1.5em;font-weight:700;margin:6px 0 2px}
.h2{font-size:1.25em;font-weight:700;margin:6px 0 2px}
.h3{font-size:1.1em;font-weight:700;margin:6px 0 2px}
pre.code{background:var(--code);border:1px solid var(--line);border-radius:6px;padding:8px 10px;margin:4px 0;overflow-x:auto;white-space:pre;font:13px/1.4 Consolas,"Courier New",monospace}
code.inline{background:var(--code);border-radius:4px;padding:1px 4px;font:13px Consolas,"Courier New",monospace}
blockquote{margin:2px 0;padding:0 10px;border-left:4px solid var(--quote)}
.spoiler{background:var(--spoiler);color:transparent;border-radius:4px;cursor:pointer}
.spoiler:hover,.spoiler:focus{color:inherit;background:var(--hover);outline:none}
.reply{display:flex;align-items:center;gap:6px;color:var(--muted);font-size:13px;margin-bottom:2px;min-width:0}
.reply .mini{width:16px;height:16px;border-radius:50%}
.reply .rname{font-weight:600;color:var(--text);flex:none}
.reply .rtext{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.att-img{display:block;max-width:min(440px,100%);max-height:340px;border-radius:8px;margin-top:4px}
.file{display:inline-flex;flex-direction:column;background:var(--panel2);border:1px solid var(--line);border-radius:8px;padding:8px 12px;margin-top:4px;max-width:100%}
.file small{color:var(--muted)}
.embed{max-width:520px;margin-top:6px;background:var(--panel2);border-left:4px solid var(--c,var(--line));border-radius:4px;padding:8px 12px 10px;display:grid;gap:6px}
.embed .eprov{font-size:12px;color:var(--muted)}
.embed .eauthor{display:flex;align-items:center;gap:8px;font-size:13px;font-weight:600}
.embed .eauthor img{width:22px;height:22px;border-radius:50%}
.embed .etitle{font-weight:600;color:var(--strong)}
.embed .edesc{font-size:14px}
.embed .fields{display:flex;flex-wrap:wrap;gap:8px 16px}
.embed .field{flex:1 1 100%;font-size:14px}
.embed .field.inline{flex:1 1 30%;min-width:120px}
.embed .field b{display:block;font-size:13px;color:var(--strong)}
.embed .ethumb{max-width:80px;max-height:80px;border-radius:6px;justify-self:end}
.embed .efoot{display:flex;align-items:center;gap:6px;font-size:12px;color:var(--muted)}
.embed .efoot img{width:18px;height:18px;border-radius:50%}
.reactions{display:flex;flex-wrap:wrap;gap:6px;margin-top:6px}
.reaction{display:inline-flex;align-items:center;gap:6px;background:var(--panel2);border:1px solid var(--line);border-radius:8px;padding:2px 8px;font-size:13px}
.reaction .emoji{width:18px;height:18px;vertical-align:middle}
.system{align-items:center;color:var(--muted);margin-top:8px}
.system b{color:var(--strong);font-weight:600}
.system .arrow{width:40px;text-align:center;flex:none}
.foot{color:var(--muted);font-size:12px;text-align:center;margin-top:22px}
${compact ? ".msg{margin-top:6px;gap:10px}.msg.compact{margin-top:0}.avatar{width:28px;height:28px}.gutter{width:28px}.system .arrow{width:28px}.meta{gap:6px}.reply{font-size:12px}" : ""}
@media(max-width:600px){.msg{gap:10px;padding:2px 10px}.avatar,.gutter,.system .arrow{width:32px;height:32px}.gutter{height:auto}h1.title{font-size:21px}}
${customCss.replace(/<\/style/gi, "")}
`;
}

function esc(value: string) {
    return value
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;")
        .replace(/'/g, "&#39;");
}

function safeUrl(url?: string | null) {
    return url && /^https?:\/\//i.test(url) ? esc(url) : "";
}

function formatBytes(bytes?: number) {
    if (!bytes) return "";
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function displayName(user: RawUser) {
    return user.global_name || user.username;
}

function avatarUrl(user: RawUser) {
    if (user.avatar) {
        const ext = user.avatar.startsWith("a_") ? "gif" : "png";
        return `${CDN}/avatars/${user.id}/${user.avatar}.${ext}?size=64`;
    }
    const index = user.discriminator && user.discriminator !== "0"
        ? Number(user.discriminator) % 5
        : Number((BigInt(user.id) >> 22n) % 6n);
    return `${CDN}/embed/avatars/${index}.png`;
}

function sameDay(a: Date, b: Date) {
    return a.toDateString() === b.toDateString();
}

function stash(store: string[], html: string) {
    store.push(html);
    return `\u0001${store.length - 1}\u0002`;
}

function renderMarkup(input: string, resolver: Resolver) {
    const store: string[] = [];
    let text = input.replace(/[\u0001\u0002]/g, "");

    text = text.replace(/```(?:[\w+#.-]*\n)?([\s\S]*?)```/g, (_, code: string) =>
        stash(store, `<pre class="code">${esc(code.replace(/\n$/, ""))}</pre>`));
    text = text.replace(/`([^`\n]+)`/g, (_, code: string) =>
        stash(store, `<code class="inline">${esc(code)}</code>`));

    text = esc(text);

    text = text.replace(/&lt;(a?):(\w+):(\d+)&gt;/g, (_, animated: string, name: string, id: string) =>
        stash(store, `<img class="emoji" src="${CDN}/emojis/${id}.${animated ? "gif" : "webp"}?size=48" alt=":${name}:" title=":${name}:">`));
    text = text.replace(/&lt;@!?(\d+)&gt;/g, (_, id: string) =>
        stash(store, `<span class="mention">@${esc(resolver.user(id))}</span>`));
    text = text.replace(/&lt;@&amp;(\d+)&gt;/g, (_, id: string) =>
        stash(store, `<span class="mention">@${esc(resolver.role(id))}</span>`));
    text = text.replace(/&lt;#(\d+)&gt;/g, (_, id: string) =>
        stash(store, `<span class="mention">#${esc(resolver.channel(id))}</span>`));
    text = text.replace(/&lt;t:(-?\d+)(?::[tTdDfFR])?&gt;/g, (_, seconds: string) =>
        stash(store, `<span class="mention">${esc(formatDateTime(new Date(Number(seconds) * 1000)))}</span>`));
    text = text.replace(/@(everyone|here)\b/g, (_, word: string) =>
        stash(store, `<span class="mention">@${word}</span>`));

    text = text.replace(/https?:\/\/(?:(?!&(?:lt|gt|quot);)[^\s<>\u0001])+/g, (url: string) => {
        const trailing = /[.,!?:)\]]+$/.exec(url)?.[0] ?? "";
        const clean = trailing ? url.slice(0, -trailing.length) : url;
        return stash(store, `<a href="${clean}" target="_blank" rel="noopener noreferrer">${clean}</a>`) + trailing;
    });

    text = text.replace(/\|\|([\s\S]+?)\|\|/g, '<span class="spoiler" tabindex="0">$1</span>');
    text = text.replace(/\*\*([\s\S]+?)\*\*/g, "<strong>$1</strong>");
    text = text.replace(/__([\s\S]+?)__/g, "<u>$1</u>");
    text = text.replace(/(?<![\w*])\*(?!\s)([^*\n]+?)\*(?!\w)/g, "<em>$1</em>");
    text = text.replace(/(?<![\w_])_(?!\s)([^_\n]+?)_(?![\w_])/g, "<em>$1</em>");
    text = text.replace(/~~([\s\S]+?)~~/g, "<s>$1</s>");

    let html = "";
    let previousWasBlock = true;
    let quote: string[] = [];

    const append = (piece: string, block: boolean) => {
        if (!block && !previousWasBlock) html += "<br>";
        html += piece;
        previousWasBlock = block;
    };
    const flushQuote = () => {
        if (!quote.length) return;
        append(`<blockquote>${quote.join("<br>")}</blockquote>`, true);
        quote = [];
    };

    for (const line of text.split("\n")) {
        const quoted = /^&gt;(?:&gt;&gt;)? ?(.*)$/.exec(line);
        if (quoted) {
            quote.push(quoted[1]);
            continue;
        }
        flushQuote();
        const heading = /^(#{1,3}) (.+)$/.exec(line);
        if (heading) append(`<div class="h${heading[1].length}">${heading[2]}</div>`, true);
        else append(line, false);
    }
    flushQuote();

    return html.replace(/\u0001(\d+)\u0002/g, (_, index: string) => store[Number(index)] ?? "");
}

function renderAttachment(attachment: RawAttachment) {
    const url = safeUrl(attachment.url);
    if (!url) return "";
    const type = attachment.content_type ?? "";
    const name = esc(attachment.filename);

    if (type.startsWith("image/") || /\.(png|jpe?g|gif|webp|avif)$/i.test(attachment.filename)) {
        return `<a href="${url}" target="_blank" rel="noopener noreferrer"><img class="att-img" loading="lazy" src="${url}" alt="${name}"></a>`;
    }
    if (type.startsWith("video/") || /\.(mp4|webm|mov)$/i.test(attachment.filename)) {
        return `<video class="att-img" src="${url}" controls preload="metadata"></video>`;
    }
    if (type.startsWith("audio/") || /\.(mp3|ogg|wav|m4a)$/i.test(attachment.filename)) {
        return `<audio src="${url}" controls preload="none"></audio>`;
    }
    return `<a class="file" href="${url}" target="_blank" rel="noopener noreferrer">${name}<small>${esc(formatBytes(attachment.size))}</small></a>`;
}

function renderEmbed(embed: RawEmbed, resolver: Resolver) {
    const kind = embed.type ?? "rich";

    if (kind === "image") {
        const src = safeUrl(embed.thumbnail?.url ?? embed.url);
        return src ? `<a href="${src}" target="_blank" rel="noopener noreferrer"><img class="att-img" loading="lazy" src="${src}" alt=""></a>` : "";
    }
    if (kind === "gifv" || (kind === "video" && /\.(?:mp4|webm|mov)(?:$|\?)/i.test(embed.video?.url ?? ""))) {
        const video = safeUrl(embed.video?.url);
        const poster = safeUrl(embed.thumbnail?.url);
        return video ? `<video class="att-img" src="${video}"${poster ? ` poster="${poster}"` : ""} controls muted loop playsinline></video>` : "";
    }

    const parts: string[] = [];
    const color = typeof embed.color === "number" ? `#${embed.color.toString(16).padStart(6, "0")}` : "#2a2a2e";

    if (embed.provider?.name) parts.push(`<div class="eprov">${esc(embed.provider.name)}</div>`);

    if (embed.author?.name) {
        const icon = safeUrl(embed.author.icon_url);
        parts.push(`<div class="eauthor">${icon ? `<img src="${icon}" alt="">` : ""}<span>${esc(embed.author.name)}</span></div>`);
    }
    if (embed.title) {
        const link = safeUrl(embed.url);
        const title = renderMarkup(embed.title, resolver);
        parts.push(`<div class="etitle">${link ? `<a href="${link}" target="_blank" rel="noopener noreferrer">${title}</a>` : title}</div>`);
    }
    if (embed.description) parts.push(`<div class="edesc">${renderMarkup(embed.description, resolver)}</div>`);

    if (embed.fields?.length) {
        const fields = embed.fields.map(field =>
            `<div class="field${field.inline ? " inline" : ""}"><b>${renderMarkup(field.name, resolver)}</b>${renderMarkup(field.value, resolver)}</div>`);
        parts.push(`<div class="fields">${fields.join("")}</div>`);
    }

    const image = safeUrl(embed.image?.url);
    if (image) parts.push(`<a href="${image}" target="_blank" rel="noopener noreferrer"><img class="att-img" loading="lazy" src="${image}" alt=""></a>`);

    const thumb = safeUrl(embed.thumbnail?.url);
    if (thumb) parts.push(`<img class="ethumb" loading="lazy" src="${thumb}" alt="">`);

    if (embed.footer?.text || embed.timestamp) {
        const icon = safeUrl(embed.footer?.icon_url);
        const stamp = embed.timestamp ? formatDateTime(new Date(embed.timestamp)) : "";
        const text = [embed.footer?.text, stamp].filter(Boolean).map(part => esc(part as string)).join(" • ");
        parts.push(`<div class="efoot">${icon ? `<img src="${icon}" alt="">` : ""}<span>${text}</span></div>`);
    }

    return parts.length ? `<div class="embed" style="--c:${color}">${parts.join("")}</div>` : "";
}

function renderReactions(message: RawMessage) {
    if (!message.reactions?.length) return "";
    const chips = message.reactions.map(({ count, emoji }) => {
        const icon = emoji.id
            ? `<img class="emoji" src="${CDN}/emojis/${esc(emoji.id)}.${emoji.animated ? "gif" : "webp"}?size=48" alt="">`
            : esc(emoji.name ?? "");
        return `<span class="reaction">${icon}<span>${count}</span></span>`;
    });
    return `<div class="reactions">${chips.join("")}</div>`;
}

function renderReply(message: RawMessage, resolver: Resolver) {
    if (!message.message_reference) return "";
    const original = message.referenced_message;
    if (!original) return "<div class=\"reply\"><span>↪ Original message isn't part of this export</span></div>";

    const preview = original.content
        ? esc(original.content.replace(/\s+/g, " ").slice(0, 140))
        : "Click to see attachment";
    return `<div class="reply"><span>↪</span>${settings.store.showAvatars ? `<img class="mini" src="${esc(avatarUrl(original.author))}" alt="">` : ""}<span class="rname">${esc(displayName(original.author))}</span><span class="rtext">${preview}</span></div>`;
}

function renderMessage(message: RawMessage, previous: RawMessage | null, resolver: Resolver) {
    const sent = new Date(message.timestamp);
    const full = esc(formatDateTime(sent));

    if (!NORMAL_TYPES.has(message.type)) {
        const text = SYSTEM_TEXT[message.type] ?? "sent a system message.";
        return `<div class="msg system" id="m-${esc(message.id)}"><div class="arrow">→</div><div><b>${esc(displayName(message.author))}</b> ${esc(text)} <time title="${full}">${esc(clock(sent))}</time></div></div>`;
    }

    const grouped = !!previous
        && NORMAL_TYPES.has(previous.type)
        && previous.author.id === message.author.id
        && !message.message_reference
        && sameDay(new Date(previous.timestamp), sent)
        && sent.getTime() - new Date(previous.timestamp).getTime() < GROUP_WINDOW_MS;

    const edited = message.edited_timestamp ? `<span class="edited" title="${esc(formatDateTime(new Date(message.edited_timestamp)))}">(edited)</span>` : "";
    const content = message.content ? `<div class="content">${renderMarkup(message.content, resolver)}${edited}</div>` : "";
    const attachments = message.attachments.map(renderAttachment).join("");
    const embeds = settings.store.showEmbeds ? message.embeds.map(embed => renderEmbed(embed, resolver)).join("") : "";
    const stickers = (message.sticker_items ?? [])
        .map(sticker => `<img class="att-img" style="max-width:160px" loading="lazy" src="https://media.discordapp.net/stickers/${esc(sticker.id)}.png?size=160" alt="${esc(sticker.name)}">`)
        .join("");
    const extras = `${attachments}${embeds}${stickers}${settings.store.showReactions ? renderReactions(message) : ""}`;

    const { showAvatars } = settings.store;

    if (grouped) {
        const gutter = showAvatars ? `<div class="gutter" title="${full}">${esc(clock(sent))}</div>` : "";
        return `<div class="msg compact" id="m-${esc(message.id)}">${gutter}<div class="body" title="${full}">${content}${extras}</div></div>`;
    }

    const bot = message.author.bot ? "<span class=\"bot-tag\">Bot</span>" : "";
    const pin = message.pinned ? "<span class=\"pin\">📌 pinned</span>" : "";
    return `<div class="msg" id="m-${esc(message.id)}">${showAvatars ? `<img class="avatar" loading="lazy" src="${esc(avatarUrl(message.author))}" alt="">` : ""}<div class="body">${renderReply(message, resolver)}<div class="meta"><span class="name">${esc(displayName(message.author))}</span>${bot}<time title="${full}">${esc(shortDate(sent))} ${esc(clock(sent))}</time>${pin}</div>${content}${extras}</div></div>`;
}

async function buildHtml(messages: RawMessage[], meta: ExportMeta, resolver: Resolver) {
    const parts = await inSlices(messages, (message, i) => {
        const previous = messages[i - 1] ?? null;
        const sent = new Date(message.timestamp);
        const divider = !previous || !sameDay(new Date(previous.timestamp), sent)
            ? `<div class="divider"><span>${esc(`${WEEKDAYS[sent.getDay()]}, ${longDate(sent)}`)}</span></div>\n`
            : "";
        return `${divider}${renderMessage(message, previous, resolver)}\n`;
    });

    const chips: [string, string][] = [
        ["Type", meta.kind],
        ...(meta.guildName ? [["Server", meta.guildName] as [string, string]] : []),
        ["Exported by", meta.exportedBy],
        ["Range", meta.range],
        ["Messages", String(messages.length)],
        ["Exported at", formatDateTime(meta.exportedAt)],
        ...(meta.truncatedAt ? [["Note", `Stopped at ${meta.truncatedAt} messages`] as [string, string]] : [])
    ];
    const pageTitle = settings.store.pageTitle.trim() || "Transcript";
    const footerText = settings.store.footerText.trim();
    const chipHtml = chips.map(([label, value]) => `<div class="chip"><b>${esc(label)}</b>${esc(value)}</div>`).join("");

    return [`<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex">
<meta name="theme-color" content="#080808">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src https: data:; media-src https:; style-src 'unsafe-inline'">
<title>${esc(pageTitle)} - ${esc(meta.title)}</title>
<style>${buildStyle()}</style>
</head>
<body>
<div class="wrap">
<div class="top"><div class="brand">${esc((pageTitle[0] ?? "T").toUpperCase())}</div><div><div class="brand-name">${esc(pageTitle)}</div><div class="brand-sub">Chat export</div></div></div>
<h1 class="title">${esc(meta.title)}</h1>
<div class="chips">${chipHtml}</div>
<div class="log">`, ...parts, `</div>
${footerText ? `<div class="foot">${esc(footerText)}</div>` : ""}
</div>
</body>
</html>
`];
}

let exporting = false;
let run = 0;
let rangeModal: Equicord.CustomModalHandle | undefined;

async function inSlices<T>(items: T[], map: (item: T, index: number) => string) {
    const token = run;
    const out: string[] = [];
    for (let i = 0; i < items.length; i++) {
        if (i && i % 100 === 0) {
            await pause(0);
            if (token !== run) throw new Error("Export stopped.");
        }
        out.push(map(items[i], i));
    }
    return out;
}

async function getPage(channelId: string, query: Record<string, string | number | undefined>): Promise<RawMessage[]> {
    for (let attempt = 0; ; attempt++) {
        try {
            const res = await RestAPI.get<RawMessage[]>({ url: `/channels/${channelId}/messages`, query });
            return res.body;
        } catch (error) {
            const { status, body: reply } = error as { status?: number; body?: { retry_after?: number; }; };
            if (status !== 429 || attempt === 2) throw error;
            await pause((reply?.retry_after ?? 2) * 1000);
        }
    }
}

const oldestFirst = (a: RawMessage, b: RawMessage) => (BigInt(a.id) < BigInt(b.id) ? -1 : 1);

async function fetchAfter(channelId: string, afterId: string, limit: number) {
    const token = run;
    const collected = new Map<string, RawMessage>();
    let cursor = afterId;
    let more = true;
    let truncated = false;

    while (more) {
        const page = await getPage(channelId, { limit: PAGE_SIZE, after: cursor });
        if (token !== run) throw new Error("Export stopped.");

        for (const message of page) collected.set(message.id, message);
        cursor = page.reduce((newest, message) => (BigInt(message.id) > BigInt(newest) ? message.id : newest), cursor);

        more = page.length === PAGE_SIZE;
        if (more && collected.size >= limit) {
            truncated = true;
            more = false;
        }
        if (more) await pause(250);
    }

    return { messages: [...collected.values()].sort(oldestFirst).slice(0, limit), truncated };
}

async function fetchRecent(channelId: string, wanted: number) {
    const token = run;
    const collected: RawMessage[] = [];
    while (collected.length < wanted) {
        const limit = Math.min(PAGE_SIZE, wanted - collected.length);
        if (collected.length) await pause(1000);
        const page = await getPage(channelId, { limit, before: collected.at(-1)?.id });
        if (token !== run) throw new Error("Export stopped.");
        collected.push(...page);
        if (page.length < limit) break;
    }
    return collected.sort(oldestFirst);
}

const recipientsOf = (channel: Record<string, any>): string[] => channel.recipient_ids ?? channel.recipients?.map((user: { id: string; }) => user.id) ?? [];

function describeChannel(channel: Record<string, any>) {
    const guildName: string | undefined = channel.guild_id ? GuildStore.getGuild(channel.guild_id)?.name : undefined;
    const names = recipientsOf(channel).map(id => UserStore.getUser(id)?.username).filter(Boolean);

    if (channel.type === 1) return { title: `dm-${names[0] ?? channel.id}`, kind: "Direct Message", guildName, name: names[0] ?? channel.id };
    if (channel.type === 3) return { title: channel.name || names.join(", ") || channel.id, kind: "Group Chat", guildName, name: channel.name || channel.id };
    return { title: `#${channel.name}`, kind: [10, 11, 12].includes(channel.type) ? "Thread" : "Server Channel", guildName, name: channel.name || channel.id };
}

function makeResolver(messages: RawMessage[], channel: Record<string, any>): Resolver {
    const known = new Map<string, string>();
    for (const message of messages) {
        known.set(message.author.id, message.author.global_name || message.author.username);
        for (const user of message.mentions ?? []) known.set(user.id, user.global_name || user.username);
    }
    const roles: { id: string; name: string; }[] = (channel.guild_id && GuildStore.getGuild(channel.guild_id)?.roles) || [];

    return {
        user: id => known.get(id) ?? UserStore.getUser(id)?.global_name ?? UserStore.getUser(id)?.username ?? "unknown-user",
        channel: id => ChannelStore.getChannel(id)?.name ?? "unknown-channel",
        role: id => roles.find(role => role.id === id)?.name ?? "role"
    };
}

interface Row {
    id: string;
    time: string;
    edited: string | null;
    authorId: string;
    author: string;
    content: string;
    replyTo: string | null;
    attachments: { filename: string; url: string; }[];
    embeds: { title?: string; description?: string; url?: string; }[];
}

function nameOf(userId: string, guildId: string | undefined): string | undefined {
    const user = UserStore.getUser(userId);
    const member = guildId ? GuildStore.getGuild(guildId)?.members?.find((m: any) => (m.user?.id ?? m.user_id) === userId) : undefined;
    return member?.nick || user?.global_name || user?.username;
}

function toRow(m: RawMessage, guildId: string | undefined): Row {
    return {
        id: m.id,
        time: m.timestamp,
        edited: m.edited_timestamp ?? null,
        authorId: m.author.id,
        author: nameOf(m.author.id, guildId) ?? m.author.global_name ?? m.author.username,
        content: m.content,
        replyTo: m.message_reference?.message_id ?? null,
        attachments: (m.attachments ?? []).map(a => ({ filename: a.filename, url: a.url })),
        embeds: (m.embeds ?? []).map(e => ({ title: e.title, description: e.description, url: e.url }))
    };
}

function plainContent(content: string, guildId: string | undefined) {
    return content
        .replace(/<@!?(\d+)>/g, (m, id: string) => {
            const name = nameOf(id, guildId);
            return name ? `@${name}` : m;
        })
        .replace(/<#(\d+)>/g, (m, id: string) => {
            const channel = ChannelStore.getChannel(id);
            return channel ? `#${channel.name}` : m;
        })
        .replace(/<a?(:\w+:)\d+>/g, "$1");
}

function recentText(rows: Row[], guildId: string | undefined) {
    const { timestamps } = settings.store;
    return inSlices(rows, (r, i) => {
        const prefix = timestamps ? `[${loadedStamp(new Date(r.time))}] ` : "";
        const lines = [`${prefix}${r.author}: ${plainContent(r.content, guildId)}`.trimEnd()];
        for (const e of r.embeds) {
            const text = [e.title, e.description, e.url].filter(Boolean).join(" | ");
            if (text) lines.push(`    ${text}`);
        }
        for (const a of r.attachments) lines.push(`    ${a.filename}: ${a.url}`);
        return (i ? "\n" : "") + lines.join("\n");
    });
}

async function recentHtml(rows: Row[], channel: Record<string, any>) {
    const { timestamps } = settings.store;
    const title = esc(describeChannel(channel).name);
    const link = (url: string, label: string) => safeUrl(url) ? `<a href="${safeUrl(url)}" rel="noreferrer noopener">${esc(label)}</a>` : esc(label);
    const body = await inSlices(rows, r => {
        const parts = [
            `<div class="head"><b>${esc(r.author)}</b>${timestamps ? ` <time datetime="${esc(r.time)}">${esc(loadedStamp(new Date(r.time)))}</time>` : ""}${r.edited ? " <i>(edited)</i>" : ""}</div>`
        ];
        if (r.content) parts.push(`<div class="text">${esc(plainContent(r.content, channel.guild_id))}</div>`);
        for (const e of r.embeds) {
            const text = [e.title, e.description].filter((part): part is string => !!part).map(esc).join("<br>");
            if (text || e.url) parts.push(`<div class="embed">${text}${e.url ? `${text ? "<br>" : ""}${link(e.url, e.url)}` : ""}</div>`);
        }
        for (const a of r.attachments) parts.push(`<div class="file">${link(a.url, a.filename)}</div>`);
        return `<div class="msg" id="m${r.id}">${parts.join("")}</div>\n`;
    });

    return [`<!doctype html>
<html><head><meta charset="utf-8"><title>${title}</title>
<style>
body{margin:0;padding:24px;background:#313338;color:#dbdee1;font:15px/1.4 system-ui,sans-serif}
h1{font-size:20px;margin:0 0 4px}p.sub{color:#949ba4;margin:0 0 20px}
.msg{padding:6px 0;border-top:1px solid #3f4147}.head time,.head i{color:#949ba4;font-size:12px}
.text{white-space:pre-wrap;word-wrap:break-word}.embed{border-left:4px solid #4e5058;padding:4px 8px;margin:4px 0;background:#2b2d31}
a{color:#00a8fc}
</style></head><body>
<h1>${title}</h1><p class="sub">${rows.length} messages, exported ${esc(`${longDate(new Date())} ${clock(new Date())}`)}</p>
`, ...body, `</body></html>
`];
}

async function save({ name, parts }: OutputFile) {
    const encoder = new TextEncoder();
    const chunks: Uint8Array[] = [];
    let size = 0;
    for (let i = 0; i < parts.length; i++) {
        if (i && i % 100 === 0) await pause(0);
        const chunk = encoder.encode(parts[i]);
        chunks.push(chunk);
        size += chunk.length;
    }
    const bytes = new Uint8Array(size);
    let offset = 0;
    for (const chunk of chunks) {
        bytes.set(chunk, offset);
        offset += chunk.length;
    }
    return saveBytes(name, bytes);
}

async function whileExporting(work: () => Promise<void>) {
    if (exporting) {
        showToast?.("An export is already running.", "critical");
        return;
    }
    exporting = true;
    const token = run;
    try {
        await work();
    } catch (error) {
        if (token !== run) return;
        log.error("[ChatExport] Export failed.", String(error));
        const forbidden = (error as { status?: number; }).status === 403;
        showToast?.(forbidden ? "You don't have permission to read this channel's history." : "Export failed. Try again in a bit.", "critical");
    } finally {
        if (token === run) exporting = false;
    }
}

const counted = (count: number) => count === 1 ? "Exported 1 message." : `Exported ${count} messages.`;

function exportRecent(channel: Record<string, any>, format: "txt" | "html" | "json") {
    return whileExporting(async () => {
        showToast?.(`Loading up to ${settings.store.olderMessages + LOADED} messages, this takes a few seconds.`);
        const messages = await fetchRecent(channel.id, settings.store.olderMessages + LOADED);
        if (!messages.length) {
            showToast?.("There are no messages to export here yet.", "critical");
            return;
        }

        const rows = messages.map(m => toRow(m, channel.guild_id));
        const { name } = describeChannel(channel);
        const now = new Date();
        let parts: string[];
        if (format === "html") parts = await recentHtml(rows, channel);
        else if (format === "txt") parts = await recentText(rows, channel.guild_id);
        else {
            const head = JSON.stringify({ channel: { id: channel.id, guildId: channel.guild_id ?? null, name }, exportedAt: now.toISOString() }, null, 2);
            const items = await inSlices(rows, (row, i) => `${i ? "," : ""}\n${JSON.stringify(row, null, 2).replace(/^/gm, "    ")}`);
            parts = [`${head.slice(0, -2)},\n  "messages": [`, ...items, "\n  ]\n}"];
        }

        const filename = `${name.replace(/[^\w.-]+/g, "_")}-${now.getFullYear()}-${pad(now.getMonth() + 1)}-${pad(now.getDate())}.${format}`;
        if (await save({ name: filename, parts })) showToast?.(counted(rows.length), "success");
    });
}

const slug = (text: string) => text.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");

function runExport(channel: Record<string, any>, source: Source) {
    if (channel.type === 15 || channel.type === 16) {
        showToast?.("This is a forum. Right-click one of its posts to export that post instead.", "critical");
        return;
    }
    return whileExporting(async () => {
        showToast?.("Exporting chat...");

        const afterId = source.kind === "time" ? timeToSnowflake(source.since) : idBefore(source.messageId);
        const { messages, truncated } = await fetchAfter(channel.id, afterId, settings.store.maxMessages);

        if (!messages.length) {
            showToast?.("No messages found in that range.", "critical");
            return;
        }

        const info = describeChannel(channel);
        const me = UserStore.getCurrentUser();
        const meta: ExportMeta = {
            title: info.title,
            kind: info.kind,
            guildName: info.guildName,
            exportedBy: me?.username ?? "unknown",
            exportedById: me?.id ?? "unknown",
            range: source.label,
            exportedAt: new Date(),
            truncatedAt: truncated ? messages.length : undefined
        };

        const at = meta.exportedAt;
        const stamp = `${at.getFullYear()}-${pad(at.getMonth() + 1)}-${pad(at.getDate())}_${pad(at.getHours())}${pad(at.getMinutes())}`;
        const base = `transcript-${[slug(info.guildName ?? ""), slug(info.title) || "chat"].filter(Boolean).join("-")}-${stamp}`;
        const { formats } = settings.store;

        const files: OutputFile[] = [];
        if (formats !== "html") files.push({ name: `${base}.txt`, parts: await buildText(messages, meta) });
        if (formats !== "txt") files.push({ name: `${base}.html`, parts: await buildHtml(messages, meta, makeResolver(messages, channel)) });

        let saved = false;
        for (const file of files) saved = await save(file) || saved;
        if (saved) showToast?.(truncated ? `Exported ${messages.length} messages (stopped at your limit).` : counted(messages.length), "success");
    });
}

function runExportText(channel: Record<string, any>, text: string) {
    const source = sourceFromText(text);
    if (source) runExport(channel, source);
}

function openCustomModal(channel: Record<string, any>) {
    let value = "";
    const footer = (): Equicord.CustomModalFooterButton[] => [{ label: "Export", action: "export", variant: "primary", disabled: !validateRange(value.trim()) }];
    rangeModal = openModal({
        title: "Export Chat",
        size: "sm",
        body: {
            type: "stack",
            gap: 8,
            children: [
                { type: "text", text: "m = minutes, h = hours, d = days, w = weeks, mo = months, y = years. You can combine them, like 1d12h.", size: 14, color: "muted" },
                { type: "input", id: "chat-export-range", value: "", placeholder: "30m, 12h, 3d, 2w, 1mo, 1y, 1d12h or today", action: "range" },
            ],
        },
        footer: footer(),
        onAction(action, input) {
            if (action === "range") {
                value = input ?? "";
                rangeModal?.update({ footer: footer() });
            } else if (validateRange(value.trim())) {
                rangeModal?.close();
                runExportText(channel, value);
            }
        },
    });
}

function exportMenu(channel: Record<string, any>): Equicord.ContextMenuRow {
    const defaultText = defaultRangeText();
    return {
        id: "vc-chat-export",
        label: "Export Chat",
        children: [
            {
                id: "vc-chat-export-recent",
                label: "Recent Messages",
                children: [
                    { id: "vc-chat-export-txt", label: "As Text", onClick: () => exportRecent(channel, "txt") },
                    { id: "vc-chat-export-html", label: "As HTML", onClick: () => exportRecent(channel, "html") },
                    { id: "vc-chat-export-json", label: "As JSON", onClick: () => exportRecent(channel, "json") },
                ],
            },
            { type: "separator" },
            { id: "vc-export-chat-default", label: `Default (${rangeLabel(defaultText)})`, onClick: () => runExportText(channel, defaultText) },
            { type: "separator" },
            ...menuRanges().map(text => ({ id: `vc-export-chat-${text.replace(/[^a-z0-9]/gi, "")}`, label: rangeLabel(text), onClick: () => runExportText(channel, text) })),
            { type: "separator" },
            { id: "vc-export-chat-custom", label: "Custom...", onClick: () => openCustomModal(channel) },
        ],
    };
}

const exportable = (channelId: string | undefined) => {
    const channel = channelId ? ChannelStore.getChannel(channelId) : undefined;
    return channel && ![4, 14, 15, 16].includes(channel.type) ? channel : undefined;
};

const channelMenu: Equicord.NavContextMenuPatchCallback = (children, { channelId }) => {
    const channel = exportable(channelId);
    if (channel) children.push([exportMenu(channel)]);
};

definePlugin({
    name: "ChatExport",
    description: "Right click a channel or DM and pick Export Chat to save recent messages as text, HTML or JSON, or a chosen time range as a text file and web page.",
    tags: ["Chat", "Utility"],
    authors: [DeadboltDevs.K3, DeadboltDevs.dxcoy],
    settings,

    commands: [{
        name: "exportchat",
        description: "Export this chat. Works in servers, DMs and group chats.",
        inputType: 0,
        options: [{
            name: "range",
            description: "today, or a time like 30m, 12h, 3d, 2w, 1mo, 1y or 1d12h. Leave blank to use your default.",
            type: 3,
            required: false,
        }],
        execute(args, ctx) {
            const text = String(args.find(arg => arg.name === "range")?.value ?? "").trim() || defaultRangeText();
            const source = sourceFromText(text);
            const channel = ChannelStore.getChannel(ctx.channel.id) ?? ctx.channel;
            if (source) runExport(channel, source);
            else sendBotMessage(ctx.channel.id, `"${text}" isn't a valid timing. ${RANGE_HELP}`);
        },
    }],

    contextMenus: {
        "channel-context": channelMenu,
        "thread-context": channelMenu,
        "gdm-context": channelMenu,
        "user-context"(children, { userId, channelId }) {
            const channel = exportable(channelId ?? SelectedChannelStore.getChannelId() ?? undefined);
            if (channel?.type === 1 && recipientsOf(channel)[0] === userId) children.push([exportMenu(channel)]);
        },
        message(children, { channelId, messageId }) {
            const channel = exportable(channelId);
            if (!channel || !messageId) return;
            children.push([{ id: "vc-export-from-here", label: "Export Chat From Here", onClick: () => runExport(channel, { kind: "message", messageId, label: `From message ${messageId} onward` }) }]);
        },
    },

    stop() {
        run++;
        exporting = false;
        rangeModal?.close();
    },
});
