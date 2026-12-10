import { characters, type SekaiSticker } from "./characters";

const { OptionType, definePlugin, definePluginSettings, ui, messages, RestAPI, native } = equicord;

const SEKAI_STICKERS_URL = "https://st.ayaka.one/";
const SEKAI_IMG_BASE = "https://st.ayaka.one/img/";
const DEFAULT_INDEX = Math.min(49, Math.max(0, characters.length - 1));

const settings = definePluginSettings({
    AutoCloseModal: {
        type: OptionType.BOOLEAN,
        description: "Auto close modal when done",
        default: true,
    },
});

let removeBtn: (() => void) | null = null;
let pickerOpen = false;
let searchQuery = "";
let selectedIndex = DEFAULT_INDEX;
let customText = characters[DEFAULT_INDEX]?.defaultText.text ?? "Wonderhoy!";

function stickerUrl(sticker: SekaiSticker): string {
    return `${SEKAI_IMG_BASE}${sticker.img}`;
}

function searchStickers(query: string): Array<{ index: number; sticker: SekaiSticker; }> {
    const q = query.trim().toLowerCase();
    const out: Array<{ index: number; sticker: SekaiSticker; }> = [];
    for (let i = 0; i < characters.length; i++) {
        const c = characters[i];
        if (!q || q === c.id || c.name.toLowerCase().includes(q) || c.character.toLowerCase().includes(q)) {
            out.push({ index: i, sticker: c });
        }
    }
    return out;
}

function getSelectedSticker(): SekaiSticker {
    return characters[selectedIndex] ?? characters[0];
}

function syncPickerUi(): void {
    ui.chatButtons.update("sekai-stickers", {
        active: pickerOpen,
        color: pickerOpen ? "brand" : "default",
        node: pickerOpen ? renderPickerNode() : (null as any),
    });
}

function renderPickerNode(): Equicord.UiNode {
    const matches = searchStickers(searchQuery);
    const visible = matches.slice(0, 30);
    const current = getSelectedSticker();
    const options = visible.map(({ index, sticker }) => ({
        label: `${sticker.name} (${sticker.character})`,
        value: String(index),
    }));
    if (!options.some(o => o.value === String(selectedIndex))) {
        options.unshift({
            label: `${current.name} (${current.character})`,
            value: String(selectedIndex),
        });
    }

    return {
        type: "stack",
        gap: 6,
        children: [
            {
                type: "row",
                gap: 6,
                wrap: true,
                children: [
                    {
                        type: "input",
                        id: "sekai-search",
                        value: searchQuery,
                        placeholder: "Search character (e.g. Mafuyu, Kanade, Emu, Miku)",
                        action: "search",
                    },
                    {
                        type: "select",
                        id: "sekai-select",
                        value: String(selectedIndex),
                        options,
                        action: "select",
                    },
                ],
            },
            {
                type: "row",
                gap: 6,
                wrap: true,
                children: [
                    {
                        type: "input",
                        id: "sekai-text",
                        value: customText,
                        placeholder: current.defaultText.text || "Sticker caption",
                        action: "text",
                    },
                    {
                        type: "button",
                        id: "sekai-send",
                        label: "Send Sticker",
                        tooltip: "Post sticker image link to this channel",
                        icon: "icons/SendMessage.svg",
                        variant: "primary",
                        size: "small",
                        action: "send",
                    },
                    {
                        type: "button",
                        id: "sekai-copy",
                        label: "Copy URL",
                        tooltip: "Copy sticker image URL",
                        icon: "icons/Copy.svg",
                        variant: "secondary",
                        size: "small",
                        action: "copy",
                    },
                    {
                        type: "button",
                        id: "sekai-maker",
                        label: "Open Maker",
                        tooltip: "Open Sekai Stickers web canvas maker",
                        icon: "icons/LinkExternalSmall.svg",
                        variant: "secondary",
                        size: "small",
                        action: "maker",
                    },
                    {
                        type: "button",
                        id: "sekai-close",
                        label: "Close",
                        tooltip: "Close Sekai Stickers picker",
                        icon: "icons/XSmall.svg",
                        variant: "secondary",
                        size: "small",
                        action: "close",
                    },
                ],
            },
            {
                type: "text",
                text: `${current.name} (#${current.id} · ${current.color}) — ${matches.length} matching sticker${matches.length === 1 ? "" : "s"}`,
                size: 12,
                color: "muted",
            },
        ],
    };
}

definePlugin({
    name: "SekaiStickers",
    description: "Sekai Stickers built in discord originally from github.com/TheOriginalAyaka",
    tags: ["Chat", "Emotes"],
    authors: [{ name: "Mai", id: "722647978577363026" }],
    settings,

    start() {
        removeBtn = ui.chatButtons.add("sekai-stickers", {
            icon: "icons/StickerPlus.svg",
            label: "Sekai Stickers",
            tooltip: "Sekai Stickers",
            active: pickerOpen,
            color: pickerOpen ? "brand" : "default",
            onClick({ action, value, channelId }) {
                if (!action) {
                    pickerOpen = !pickerOpen;
                    syncPickerUi();
                    return;
                }
                if (action === "close") {
                    pickerOpen = false;
                    syncPickerUi();
                    return;
                }
                if (action === "search") {
                    searchQuery = value ?? "";
                    const first = searchStickers(searchQuery)[0];
                    if (first) {
                        selectedIndex = first.index;
                        customText = first.sticker.defaultText.text;
                    }
                    syncPickerUi();
                    return;
                }
                if (action === "select") {
                    const idx = Number.parseInt(value ?? "", 10);
                    if (Number.isInteger(idx) && idx >= 0 && idx < characters.length) {
                        selectedIndex = idx;
                        customText = characters[idx].defaultText.text;
                    }
                    syncPickerUi();
                    return;
                }
                if (action === "text") {
                    customText = value ?? "";
                    syncPickerUi();
                    return;
                }

                const sticker = getSelectedSticker();
                const url = stickerUrl(sticker);

                if (action === "copy") {
                    native.copyToClipboard?.(url);
                    native.showToast?.(`Copied ${sticker.name} URL`, "success");
                    if (settings.store.AutoCloseModal) pickerOpen = false;
                    syncPickerUi();
                    return;
                }
                if (action === "maker") {
                    native.openExternal?.(SEKAI_STICKERS_URL);
                    native.showToast?.("Opened Sekai Stickers maker.", "success");
                    if (settings.store.AutoCloseModal) pickerOpen = false;
                    syncPickerUi();
                    return;
                }
                if (action === "send") {
                    const caption = customText.trim();
                    const content = caption && caption !== sticker.defaultText.text
                        ? `${caption}\n${url}`
                        : url;
                    if (channelId) {
                        void RestAPI.post({
                            url: `/channels/${channelId}/messages`,
                            body: { content },
                        }).then(
                            () => native.showToast?.(`Sent ${sticker.name}`, "success"),
                            () => {
                                native.copyToClipboard?.(url);
                                native.showToast?.(`Could not post directly; copied ${sticker.name} URL.`, "warning");
                            },
                        );
                    } else {
                        native.copyToClipboard?.(url);
                        native.showToast?.(`Copied ${sticker.name} URL`, "success");
                    }
                    if (settings.store.AutoCloseModal) pickerOpen = false;
                    syncPickerUi();
                }
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
        pickerOpen = false;
        searchQuery = "";
        selectedIndex = DEFAULT_INDEX;
        customText = characters[DEFAULT_INDEX]?.defaultText.text ?? "Wonderhoy!";
    },

    commands: [
        {
            name: "sekai",
            description: "Search or send Project Sekai stickers",
            usage: "/sekai <search <query> | send <id|name> | random>",
            execute(ctx) {
                const sub = (ctx.args[0] || "").toLowerCase();
                if (!sub || sub === "search" || sub === "list") {
                    const query = sub === "search" || sub === "list" ? ctx.args.slice(1).join(" ") : "";
                    const found = searchStickers(query);
                    if (!found.length) {
                        messages.sendBotMessage(ctx.channelId, `SekaiStickers: no stickers match "${query}".`);
                        return { cancel: true };
                    }
                    const preview = found.slice(0, 12).map(({ sticker }) => `• [${sticker.id}] ${sticker.name} — "${sticker.defaultText.text}"`);
                    messages.sendBotMessage(
                        ctx.channelId,
                        `SekaiStickers (${found.length} match${found.length === 1 ? "" : "es"}):\n${preview.join("\n")}\nUse /sekai send <id|name> to post.`,
                    );
                    return { cancel: true };
                }

                if (sub === "random") {
                    const pick = characters[Math.floor(Math.random() * characters.length)];
                    return { content: stickerUrl(pick) };
                }

                const query = sub === "send" ? ctx.args.slice(1).join(" ").trim() : ctx.rawArgs.trim();
                const found = searchStickers(query);
                if (!found.length) {
                    messages.sendBotMessage(ctx.channelId, `SekaiStickers: no sticker found for "${query}".`);
                    return { cancel: true };
                }
                return { content: stickerUrl(found[0].sticker) };
            },
        },
    ],
});
