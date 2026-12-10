import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native, styles, users } = equicord;

const FONT_STYLE_ID = "quoter-font-style";
const FONT_CSS = `@import url('https://fonts.googleapis.com/css2?family=M+PLUS+Rounded+1c:wght@300&display=swap');
@import url('https://fonts.googleapis.com/css2?family=Open+Sans:ital,wght@0,300..800;1,300..800&display=swap');
@import url('https://fonts.googleapis.com/css2?family=Momo+Signature&display=swap');
@import url('https://fonts.googleapis.com/css2?family=Lora:ital,wght@0,400..700;1,400..700&display=swap');
@import url('https://fonts.googleapis.com/css2?family=Merriweather:wght@300;400;700&display=swap');`;

const settings = definePluginSettings({
    quoteFont: {
        type: OptionType.SELECT,
        description: "Font for quote text (author/username always use M PLUS Rounded 1c)",
        options: [
            { label: "M PLUS Rounded 1c", value: "M PLUS Rounded 1c", default: true },
            { label: "Open Sans", value: "Open Sans" },
            { label: "Momo Signature", value: "Momo Signature" },
            { label: "Lora", value: "Lora" },
            { label: "Merriweather", value: "Merriweather" },
        ],
    },
    watermark: {
        type: OptionType.STRING,
        description: "Custom watermark text (max 32 characters)",
        default: "Made with Equicord",
    },
    grayscale: {
        type: OptionType.BOOLEAN,
        description: "Enable grayscale by default",
        default: true,
        hidden: true,
    },
    showWatermark: {
        type: OptionType.BOOLEAN,
        description: "Show watermark by default",
        default: false,
        hidden: true,
    },
    saveAsGif: {
        type: OptionType.BOOLEAN,
        description: "Save as GIF by default",
        default: false,
        hidden: true,
    },
});

const cleanups: (() => void)[] = [];

function fixUpQuote(quote: string): string {
    return quote.replace(/<@!?(\d+)>/g, (match, userId: string) => {
        const user = stores.user(userId) ?? users.get(userId);
        return user?.username ? `@${user.username}` : match;
    });
}

function generateFileNamePreview(message: string): string {
    const words = message.split(" ");
    const preview = words.length > 6 ? words.slice(0, 6).join(" ") : words.join(" ");
    return preview.slice(0, 10);
}

function formatQuote(msg: Record<string, any>): string {
    const cleanText = fixUpQuote(String(msg.content));
    const displayName = msg.author?.global_name || msg.author?.username || "Unknown";
    const handle = msg.author?.username ? ` (@${msg.author.username})` : "";
    const year = msg.timestamp ? String(msg.timestamp).slice(0, 4) : String(new Date().getFullYear());
    const wmText = (settings.store.watermark || "").slice(0, 32).trim();
    const wm = settings.store.showWatermark && wmText ? `\n— ${wmText}` : "";
    const quotedLines = cleanText.split(/\r?\n/).map(line => `> ${line}`).join("\n");
    return `${quotedLines}\n— **${displayName}**${handle}, ${year}${wm}`;
}

function escapeXml(text: string): string {
    return text
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;")
        .replace(/'/g, "&apos;");
}

function buildQuoteSvg(msg: Record<string, any>): string {
    const cleanText = fixUpQuote(String(msg.content)).replace(/<a?:(\w+):\d+>/g, ":$1:");
    const displayName = msg.author?.global_name || msg.author?.username || "Unknown";
    const username = msg.author?.username || "unknown";
    const avatarUrl = msg.author?.id && msg.author?.avatar
        ? `https://cdn.discordapp.com/avatars/${msg.author.id}/${msg.author.avatar}.png?size=512`
        : "";
    const font = settings.store.quoteFont || "M PLUS Rounded 1c";
    const wm = settings.store.showWatermark ? (settings.store.watermark || "").slice(0, 32).trim() : "";
    const grayFilter = settings.store.grayscale ? ` filter="grayscale(100%)"` : "";
    const words = cleanText.split(/\s+/);
    const lines: string[] = [];
    let cur = "";
    for (const w of words) {
        const next = cur ? `${cur} ${w}` : w;
        if (next.length > 28 && cur) {
            lines.push(cur);
            cur = w;
        } else {
            cur = next;
        }
    }
    if (cur) lines.push(cur);
    const fontSize = lines.length > 6 ? 24 : lines.length > 3 ? 32 : 42;
    const lineHeight = Math.round(fontSize * 1.25);
    const startY = Math.max(80, Math.round((600 - (lines.length * lineHeight + 110)) / 2));
    const textEls = lines
        .map((line, i) => `<text x="900" y="${startY + (i + 1) * lineHeight}" text-anchor="middle" fill="#ffffff" font-family="'${escapeXml(font)}', sans-serif" font-size="${fontSize}" font-weight="300">${escapeXml(line)}</text>`)
        .join("");
    const authorY = startY + lines.length * lineHeight + 60;
    const wmEl = wm
        ? `<text x="1180" y="580" text-anchor="end" fill="#888888" font-family="'M PLUS Rounded 1c', sans-serif" font-size="18">${escapeXml(wm)}</text>`
        : "";
    const avatarEl = avatarUrl
        ? `<image href="${escapeXml(avatarUrl)}" x="0" y="0" width="600" height="600" preserveAspectRatio="xMidYMid slice"${grayFilter}/>`
        : "";
    return `<svg xmlns="http://www.w3.org/2000/svg" width="1200" height="600" viewBox="0 0 1200 600"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0"><stop offset="0%" stop-color="#000000" stop-opacity="0"/><stop offset="100%" stop-color="#000000" stop-opacity="1"/></linearGradient></defs><rect width="1200" height="600" fill="#000000"/>${avatarEl}<rect x="200" y="0" width="400" height="600" fill="url(#g)"/>${textEls}<text x="900" y="${authorY}" text-anchor="middle" fill="#ffffff" font-family="'M PLUS Rounded 1c', sans-serif" font-style="italic" font-size="${Math.max(22, Math.round(fontSize * 0.6))}">- ${escapeXml(displayName)}</text><text x="900" y="${authorY + 28}" text-anchor="middle" fill="#888888" font-family="'M PLUS Rounded 1c', sans-serif" font-size="${Math.max(18, Math.round(fontSize * 0.45))}">@${escapeXml(username)}</text>${wmEl}</svg>`;
}

definePlugin({
    name: "Quoter",
    description: "Adds the ability to create an inspirational quote image from a message.",
    tags: ["Chat"],
    authors: [
        { name: "Samwich", id: "976176454511509554" },
        { name: "thororen", id: "848339671629299742" },
        { name: "neoarz", id: "218675193592283137" },
        { name: "prism", id: "390884143749136386" },
    ],
    settings,

    start() {
        cleanups.push(styles.register(FONT_STYLE_ID, FONT_CSS));
        const quoteMessage = async (event: Equicord.UiClickEvent) => {
            const msg = await getContextMessage(event);
            if (!msg?.content) {
                native.showToast?.("Quoter: no text on this message", "warning");
                return;
            }
            const formatted = formatQuote(msg);
            native.copyToClipboard?.(formatted);
            ui.modals.alert("Catch Them In 4K.", formatted);
        };
        cleanups.push(
            ui.contextMenus.add("message", {
                icon: "icons/Quote.svg",
                id: "vc-quote",
                label: "Quote",
                onClick: quoteMessage,
            }),
            ui.messagePopover.add("quoter", {
                icon: "icons/Quote.svg",
                tooltip: "Quote Message",
                label: "Quote",
                color: "default",
                onClick: quoteMessage,
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "quote",
            description: "Format a cached message as an attributed quote (or SVG card) and copy it to clipboard",
            usage: "/quote [messageId] [svg]",
            execute(ctx) {
                const wantSvg = ctx.args.some(a => a.toLowerCase() === "svg");
                const msgId = ctx.args.find(a => a.toLowerCase() !== "svg");
                const recent = stores.messages(ctx.channelId, 20);
                const msg = msgId ? stores.message(ctx.channelId, msgId) : recent[recent.length - 1];
                if (!msg?.content) {
                    messages.sendBotMessage(ctx.channelId, "Quoter: no cached text message found.");
                    return { cancel: true };
                }
                if (wantSvg) {
                    const svg = buildQuoteSvg(msg);
                    const filePreview = generateFileNamePreview(String(msg.content));
                    native.copyToClipboard?.(svg);
                    messages.sendBotMessage(ctx.channelId, `Copied SVG quote card (${filePreview} - ${msg.author?.username ?? "user"}.svg, ${svg.length} bytes).`);
                    return { cancel: true };
                }
                const formatted = formatQuote(msg);
                native.copyToClipboard?.(formatted);
                messages.sendBotMessage(ctx.channelId, `Copied quote:\n${formatted}`);
                return { cancel: true };
            },
        },
    ],
});
