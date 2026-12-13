import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, native, styles, users } = equicord;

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
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
