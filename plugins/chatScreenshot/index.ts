import { saveBytes } from "@api/Files";
import { encodePng, text as renderText } from "@api/Images";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

import { getContextMessage } from "../viewRaw/messageContext";

const WIDTH = 1000;
const MARGIN = 36;
const TEXT_WIDTH = WIDTH - MARGIN * 2;

const selected = new Map<string, Record<string, any>>();
const options = { redact: true, hideText: false, light: false };
let account: string | undefined;
let panel: Equicord.CustomModalHandle | undefined;
let status = "";
let busy = false;

interface Block {
    y: number;
    text: string;
    size: 15 | 20 | 25;
    color: number;
}

const messages = () => [...selected.values()].sort((a, b) => (BigInt(a.id) < BigInt(b.id) ? -1 : 1));

function reset() {
    selected.clear();
    status = "";
}

async function pick(channelId: string, messageId: string) {
    const user = UserStore.getCurrentUser()?.id;
    if (account !== user) {
        reset();
        account = user;
    }
    const first = selected.values().next().value;
    if (first && first.channel_id !== channelId) return showToast?.("Select messages from one conversation. Clear the selection first.");
    if (selected.delete(messageId)) return showToast?.("Message removed from screenshot selection.");
    if (selected.size >= 15) return showToast?.("Select at most 15 messages.");

    const message = await getContextMessage({ channelId, messageId });
    if (!message) return showToast?.("Could not load that message.", "critical");
    selected.set(messageId, { ...message, channel_id: channelId });
    showToast?.(`${selected.size} selected for chat screenshot.`);
}

function pieces(line: string) {
    const out: string[] = [];
    while (line.length > 500) {
        const space = line.lastIndexOf(" ", 500);
        const cut = space > 0 ? space : 500;
        out.push(line.slice(0, cut));
        line = line.slice(cut);
    }
    out.push(line);
    return out;
}

async function drawBlock(pixels: Uint8Array, { y, text, size, color }: Block, background: number) {
    const indent = Math.min(Math.round(text.match(/^\s*/)![0].replaceAll("\t", "    ").length * size * 0.4), TEXT_WIDTH / 2);
    const width = TEXT_WIDTH - indent;
    const frame = await renderText(width, text.trimStart(), { size, color, background });
    if (y + frame.height > 4096 - 30) throw new Error("Screenshot is too tall. Select fewer messages.");
    const step = size * 1.2;
    const [r, g, b] = [background >>> 24, (background >>> 16) & 255, (background >>> 8) & 255];
    for (let top = 0; top < frame.height; top += step) {
        const bottom = Math.min(top + step, frame.height);
        let left = 0;
        scan: for (; left < width; left++) {
            for (let row = top; row < bottom; row++) {
                const at = (row * width + left) * 4;
                if (frame.data[at] !== r || frame.data[at + 1] !== g || frame.data[at + 2] !== b) break scan;
            }
        }
        for (let row = top; row < bottom; row++) {
            pixels.set(frame.data.subarray((row * width + left) * 4, (row + 1) * width * 4), ((y + row) * WIDTH + MARGIN + indent) * 4);
        }
    }
    return frame.height;
}

async function render() {
    const { redact, hideText, light } = options;
    const list = messages();
    const background = light ? 0xf5f6f8ff : 0x18191cff;
    const strong = light ? 0x25262bff : 0xeeeeefff;
    const pixels = new Uint8Array(WIDTH * 4096 * 4);
    new Uint32Array(pixels.buffer).fill(new Uint32Array(new Uint8Array([background >>> 24, background >>> 16, background >>> 8, 255]).buffer)[0]);
    let y = 20;

    const write = async (text: string, size: Block["size"], color: number) => {
        for (const line of text.split("\n").flatMap(pieces)) {
            if (!line.trim()) {
                y += size * 1.2;
                continue;
            }
            y += await drawBlock(pixels, { y, text: line, size, color }, background);
        }
    };

    await write("Selected Discord messages", 25, strong);
    await write("Text-only reconstruction · selected excerpts", 15, strong);
    y += 24;
    for (const message of list) {
        const content: string = hideText ? "[Message hidden]" : message.content || "[No text content]";
        if (content.length > 4000) throw new Error("A selected message is too long to render. Select a shorter message or hide the message text.");
        const label: string = redact ? `Participant ${list.findIndex(m => m.author.id === message.author.id) + 1}` : message.author.username;
        await write(label.slice(0, 80), 20, light ? 0x384aadff : 0xa8b3ffff);
        y += 6;
        await write(content, 20, light ? 0x222329ff : 0xe4e4e7ff);
        if (message.attachments?.length) await write(`[${message.attachments.length} attachment(s) omitted]`, 15, light ? 0x222329ff : 0xe4e4e7ff);
        y += 30;
    }
    return encodePng({ width: WIDTH, height: y, data: pixels.subarray(0, WIDTH * y * 4), delay: 0 });
}

function body(): Equicord.UiNode {
    const { redact, hideText, light } = options;
    return {
        type: "stack",
        gap: 12,
        children: [
            { type: "text", text: "Right-click messages to select them. Export a clearly labeled text-only reconstruction. Avatars, attachments and embeds are omitted.", size: 14 },
            { type: "checkbox", label: "Hide identities", value: redact, action: "redact" },
            { type: "checkbox", label: "Hide message text", value: hideText, action: "hideText" },
            { type: "checkbox", label: "Light background", value: light, action: "light" },
            {
                type: "scroll",
                id: "chat-screenshot-list",
                maxHeight: 280,
                gap: 8,
                children: messages().map((message, i): Equicord.UiNode => ({
                    type: "stack",
                    gap: 2,
                    children: [
                        { type: "text", text: redact ? `Message ${i + 1}` : message.author.username, size: 12, color: "muted" },
                        { type: "text", text: hideText ? "[Message hidden]" : message.content?.slice(0, 180) || "[No text content]", size: 14 },
                    ],
                })),
            },
            { type: "text", text: status || "Identity hiding does not remove names or personal details inside message text.", size: 12, color: "muted" },
        ],
    };
}

function footer(): Equicord.CustomModalFooterButton[] {
    return [
        { label: "Clear selection", action: "clear", variant: "secondary" },
        { label: "Refresh selection", action: "refresh", variant: "secondary" },
        { label: "Save PNG", action: "save", variant: "primary", disabled: !selected.size || busy },
    ];
}

const redraw = () => panel?.update({ body: body(), footer: footer() });

async function save() {
    if (busy || !selected.size) return;
    busy = true;
    redraw();
    try {
        const png = await render();
        status = await saveBytes("discord-messages.png", png) ? "Image saved. Review it before sharing." : "";
    } catch (error) {
        status = error instanceof Error ? error.message : "Could not create image.";
    }
    busy = false;
    redraw();
}

function open() {
    if (account !== UserStore.getCurrentUser()?.id) reset();
    Object.assign(options, { redact: true, hideText: false, light: false });
    panel?.close();
    panel = openModal({
        title: "Chat screenshot",
        size: "lg",
        body: body(),
        footer: footer(),
        onAction(action) {
            if (action === "save") return void save();
            if (action === "clear") reset();
            else if (action === "redact" || action === "hideText" || action === "light") options[action] = !options[action];
            redraw();
        },
    });
}

definePlugin({
    name: "ChatScreenshot",
    description: "Turn explicitly selected messages into a labeled text image with optional identity and content masking.",
    authors: [DeadboltDevs.Zot],
    tags: ["Chat", "Media", "Privacy"],
    toolboxActions: { "Chat screenshot": open },

    contextMenus: {
        message(children, { channelId, messageId }) {
            if (channelId && messageId) children.push([{ id: "vc-chat-screenshot", label: "Toggle screenshot selection", onClick: () => pick(channelId, messageId) }]);
        },
    },

    settingsAboutComponent: () => ({ type: "button", id: "chat-screenshot-open", label: "Open chat screenshot", action: "open" }),
    onAboutAction: open,

    gateway: {
        MESSAGE_DELETE({ id }: Record<string, any>) {
            if (selected.delete(id)) redraw();
        },
        MESSAGE_DELETE_BULK({ ids }: Record<string, any>) {
            for (const id of ids ?? []) selected.delete(id);
            redraw();
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            const message = selected.get(data.id);
            if (message && typeof data.content === "string") selected.set(data.id, { ...message, content: data.content });
        },
    },

    stop() {
        reset();
        busy = false;
        panel?.close();
        panel = undefined;
    },
});
