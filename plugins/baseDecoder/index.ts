import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native } = equicord;

const POPOVER_ID = "decode-base64";
const MENU_ID = "vc-decode-base64-alt";

function getTooltip(): string {
    return settings.store.clickMethod === "Right"
        ? "Copy Decoded (Left Click) / Decode Base64 (Right Click)"
        : "Decode Base64 (Left Click) / Copy Decoded (Right Click)";
}

function getContextMenuLabel(): string {
    return settings.store.clickMethod === "Right"
        ? "Decode Base64 (Modal)"
        : "Copy Decoded Base64";
}

function syncUi(): void {
    ui.messagePopover.update(POPOVER_ID, {
        tooltip: getTooltip(),
        clickMethod: settings.store.clickMethod,
    });
    ui.contextMenus.update("message", MENU_ID, {
        label: getContextMenuLabel(),
    });
}

const settings = definePluginSettings({
    clickMethod: {
        description: "Change the button to decode base64 content of any message.",
        type: OptionType.SELECT,
        options: [
            { label: "Left Click to decode the base64 content.", value: "Left", default: true },
            { label: "Right click to decode the base64 content.", value: "Right" },
        ],
        onChange: syncUi,
    },
});

const B64_RE = /(?<![A-Za-z0-9+/])(?:[A-Za-z0-9+/]{4})+(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?(?![A-Za-z0-9+/=])|(?<![A-Za-z0-9+/])[A-Za-z0-9+/]{2,3}={1,2}(?![A-Za-z0-9+/=])/g;

function decodeBase64Matches(text: string): string[] {
    const out: string[] = [];
    const matches = text.match(B64_RE) ?? [];
    for (const token of matches) {
        try {
            const bytes = Uint8Array.from(atob(token), character => character.charCodeAt(0));
            const decoded = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
            if (decoded && !/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/.test(decoded)) {
                out.push(decoded);
            }
        } catch {
            // Not valid base64
        }
    }
    return out;
}

let removePopover: (() => void) | null = null;
let removeMenu: (() => void) | null = null;

async function runDecodeAction(event: Equicord.UiClickEvent, mode: "modal" | "copy"): Promise<void> {
    const msg = await getContextMessage(event);
    const content = msg?.message_snapshots?.[0]?.message?.content ?? msg?.content;
    const decoded = typeof content === "string" ? decodeBase64Matches(content) : [];
    if (decoded.length === 0) {
        native.showToast?.("DecodeBase64: no base64 text found in message", "info");
        return;
    }
    const joined = decoded.join("\n");
    if (mode === "copy") {
        native.copyToClipboard?.(joined);
        native.showToast?.("Decoded content copied to clipboard!", "success");
        return;
    }
    ui.modals.confirm({
        title: "Decoded Base64 Content",
        body: joined,
        confirmText: "Copy Decoded Content",
        onConfirm: () => {
            if (native.copyToClipboard?.(joined)) {
                native.showToast?.("Decoded content copied to clipboard!", "success");
            }
        },
    });
}

definePlugin({
    name: "DecodeBase64",
    description: "Decode base64 content of any message and copy the decoded content.",
    tags: ["Appearance", "Customisation", "Chat"],
    authors: [{ name: "ThePirateStoner", id: "1196220620376121381" }],
    settings,

    start() {
        removePopover = ui.messagePopover.add(POPOVER_ID, {
            icon: "icons/AngleBrackets.svg",
            tooltip: getTooltip(),
            label: "Decode B64",
            color: "default",
            clickMethod: settings.store.clickMethod,
            onClick(event) {
                void runDecodeAction(event, settings.store.clickMethod === "Right" ? "copy" : "modal");
            },
        });
        removeMenu = ui.contextMenus.add("message", {
            id: MENU_ID,
            icon: "icons/AngleBrackets.svg",
            label: getContextMenuLabel(),
            onClick(event) {
                void runDecodeAction(event, settings.store.clickMethod === "Right" ? "modal" : "copy");
            },
        });
    },

    stop() {
        removePopover?.();
        removePopover = null;
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "decodeb64",
            description: "Decode base64 text or a cached message's base64 payload and copy it",
            usage: "/decodeb64 <base64|messageId>",
            execute(ctx) {
                const input = ctx.rawArgs.trim();
                if (!input) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /decodeb64 <base64|messageId>");
                    return { cancel: true };
                }
                const cached = /^\d{17,20}$/.test(input) ? stores.message(ctx.channelId, input) : undefined;
                const source = typeof cached?.content === "string" ? cached.content : input;
                const decoded = decodeBase64Matches(source);
                if (decoded.length === 0) {
                    messages.sendBotMessage(ctx.channelId, "No valid Base64 content found.");
                    return { cancel: true };
                }
                const joined = decoded.join("\n");
                native.copyToClipboard?.(joined);
                messages.sendBotMessage(ctx.channelId, `Decoded Base64 (copied): ${joined}`);
                return { cancel: true };
            },
        },
    ],
});
