import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { registerStyle, unregisterStyle } from "@api/Styles";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const ID = "CollapseLongMessages";
const CHARS_PER_LINE = 120;
const LINE_HEIGHT = 22;
const MAX_FOLDED = 150;

const folded = new Set<string>();
const expanded = new Set<string>();
let timer: ReturnType<typeof setTimeout> | undefined;

const settings = definePluginSettings({
    lines: {
        type: OptionType.SLIDER,
        description: "How many lines a message can have before it gets collapsed.",
        markers: [5, 10, 15, 20, 30, 40],
        default: 15,
        onChange: () => {
            folded.clear();
            applyStyle();
            render();
        },
    },
});

function isLong(content: string, lines: number) {
    let total = 0;
    for (const line of content.split("\n")) {
        total += Math.max(1, Math.ceil(line.length / CHARS_PER_LINE));
        if (total > lines) return true;
    }
    return false;
}

function applyStyle() {
    clearTimeout(timer);
    timer = undefined;
    if (!folded.size) {
        unregisterStyle(ID);
        return;
    }
    const selector = Array.from(folded, id => `#message-content-${id}`).join(",");
    registerStyle(ID, `${selector}{max-height:${settings.store.lines * LINE_HEIGHT}px;overflow:hidden}`);
}

function fold(id: string) {
    if (folded.has(id)) return;
    folded.add(id);
    if (folded.size > MAX_FOLDED) folded.delete(folded.values().next().value as string);
    timer ??= setTimeout(applyStyle);
}

function render() {
    addMessageAccessory(ID, ({ messageId, message }) => {
        if (!message.content || !isLong(message.content, settings.store.lines)) return null;
        const open = expanded.has(messageId);
        if (!open) fold(messageId);
        return { type: "button", id: `clm-${messageId}`, label: open ? "Show less" : "Show more", variant: "secondary", size: "small", action: `toggle:${messageId}` };
    }, undefined, ({ action }) => {
        const id = action?.split(":")[1];
        if (!id) return;
        if (expanded.delete(id)) {
            folded.add(id);
        } else {
            expanded.add(id);
            folded.delete(id);
        }
        applyStyle();
        render();
    });
}

definePlugin({
    name: ID,
    description: "Folds very long messages down to a few lines with a Show more button, so walls of text don't take over the chat.",
    tags: ["Chat", "Appearance"],
    authors: [DeadboltDevs.K3],
    settings,

    start: render,

    stop() {
        removeMessageAccessory(ID);
        folded.clear();
        expanded.clear();
        applyStyle();
    },
});
