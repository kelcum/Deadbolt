import { isPluginEnabled } from "@api/PluginManager";
import { addKeyListener, KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { openEquicordSettings, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const MODIFIERS = new Set(["Control", "Shift", "Alt", "Meta"]);
const PRETTY: Record<string, string> = { ctrl: "Ctrl", meta: "Win", alt: "Alt", shift: "Shift", esc: "Esc", enter: "Enter", pageup: "Page Up", pagedown: "Page Down", del: "Delete", ins: "Insert" };
const CODES: Record<string, string> = {
    Escape: "esc", Enter: "enter", NumpadEnter: "enter", Space: "space", Tab: "tab", Backspace: "backspace",
    ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right", PageUp: "pageup", PageDown: "pagedown",
    Home: "home", End: "end", Insert: "ins", Delete: "del", Minus: "-", Equal: "=", BracketLeft: "[", BracketRight: "]",
    Backslash: "\\", Semicolon: ";", Quote: "'", Comma: ",", Period: ".", Slash: "/", Backquote: "`"
};

const KEYS: Record<string, string> = { esc: "escape", del: "delete", ins: "insert" };
const NAMES: Record<string, string> = { escape: "esc", delete: "del", insert: "ins" };
const DISCORD: Record<string, string[]> = {
    SERVER_NEXT: ["ctrl+alt+down", "ctrl+shift+]", "ctrl+tab"],
    SERVER_PREV: ["ctrl+alt+up", "ctrl+shift+[", "ctrl+shift+tab"],
    CHANNEL_NEXT: ["alt+down"],
    CHANNEL_PREV: ["alt+up"],
    NAVIGATE_BACK: ["alt+left"],
    NAVIGATE_FORWARD: ["alt+right"],
    UNREAD_NEXT: ["alt+shift+down"],
    UNREAD_PREV: ["alt+shift+up"],
    MENTION_CHANNEL_NEXT: ["ctrl+alt+shift+down"],
    MENTION_CHANNEL_PREV: ["ctrl+alt+shift+up"],
    TOGGLE_PREVIOUS_GUILD: ["ctrl+alt+right"],
    MARK_CHANNEL_READ_PAGE: ["shift+pagedown"],
    MARK_SERVER_READ: ["shift+esc"],
    TOGGLE_CHANNEL_PINS: ["ctrl+p"],
    TOGGLE_INBOX: ["ctrl+i"],
    MARK_TOP_INBOX_CHANNEL_READ: ["ctrl+shift+e"],
    TOGGLE_USERS: ["ctrl+u"],
    TOGGLE_HELP: ["ctrl+shift+h", "f1"],
    TOGGLE_CATEGORY_COLLAPSED: ["ctrl+shift+a"],
    SCROLL_UP: ["pageup"],
    SCROLL_DOWN: ["pagedown"],
    QUICKSWITCHER_SHOW: ["ctrl+k"],
    OPEN_CHANNEL_TAB: ["ctrl+t"],
    CLOSE_CHANNEL_TAB: ["ctrl+w"],
    REOPEN_CLOSED_CHANNEL_TAB: ["ctrl+shift+t"],
    TOGGLE_CHANNEL_TAB_PIN: ["ctrl+shift+p"],
    MOVE_CHANNEL_TAB_EARLIER: ["ctrl+shift+up"],
    MOVE_CHANNEL_TAB_LATER: ["ctrl+shift+down"],
    CREATE_THREAD: ["ctrl+alt+shift+n"],
    SEARCH_EMOJIS: ["ctrl+e"],
    SEARCH_GIFS: ["ctrl+g"],
    SEARCH_STICKERS: ["ctrl+s"],
    SEARCH_SOUNDBOARD: ["ctrl+shift+b"],
    TOGGLE_HOTKEYS: ["ctrl+/", "ctrl+shift+/"],
    JUMP_TO_FIRST_UNREAD: ["shift+pageup"],
    CREATE_GUILD: ["ctrl+shift+n"],
    UPLOAD_FILE: ["ctrl+shift+u"],
    RECORD_VOICE_MESSAGE: ["alt+r"],
    RETURN_TO_AUDIO_CHANNEL: ["ctrl+alt+left"],
    CALL_ACCEPT: ["ctrl+enter"],
    CALL_START: ["ctrl+'", "ctrl+shift+'"],
    FOCUS_SEARCH: ["ctrl+f", "ctrl+shift+f"],
    JUMP_TO_CURRENT_CALL: ["ctrl+alt+shift+v"],
    COPY_CHANNEL_LINK: ["ctrl+shift+l"],
    USER_SETTINGS: ["ctrl+,"],
    ZOOM_IN: ["ctrl+="],
    ZOOM_OUT: ["ctrl+-"],
    ZOOM_RESET: ["ctrl+0"],
    ...Object.fromEntries(Array.from({ length: 9 }, (_, i) => [`JUMP_TO_GUILD_${i + 1}`, [`ctrl+${i + 1}`]])),
    ...Object.fromEntries(Array.from({ length: 5 }, (_, i) => [`SWITCH_TO_ACCOUNT_${i + 1}`, [`alt+${i + 1}`]]))
};

let listening: string | undefined;
let query = "";

function comboOf(e: KeyboardEvent) {
    const key = CODES[e.code] ?? e.code.match(/^(?:Key|Digit|Numpad)(\w)$/)?.[1].toLowerCase() ?? (/^F\d+$/.test(e.code) ? e.code.toLowerCase() : undefined);
    if (!key) return;
    return [e.ctrlKey && "ctrl", e.metaKey && "meta", e.altKey && "alt", e.shiftKey && "shift", key].filter(Boolean).join("+");
}

const pretty = (combo: string) => combo.split("+").map(part => PRETTY[part] ?? part.charAt(0).toUpperCase() + part.slice(1)).join("+");

function nameOf(id: string) {
    const words = id.toLowerCase().replaceAll("_", " ");
    return words.charAt(0).toUpperCase() + words.slice(1);
}

const typeable = (combo: string) => !/^(ctrl|meta|alt)\+|(^|\+)f\d+$/.test(combo);

function actions() {
    const page = (title: string) => () => {
        if (!openEquicordSettings?.(title)) showToast?.(`Could not open ${title}.`, "danger");
    };
    return [
        { id: "Deadbolt:Settings", label: "Open Deadbolt settings", run: page("Deadbolt") },
        { id: "Deadbolt:Plugins", label: "Open plugins", run: page("Plugins") },
        { id: "Deadbolt:QuickCSS", label: "Edit QuickCSS", run: page("QuickCSS") },
        ...(equicord.native.listToolboxActions?.() ?? []).filter(([plugin]) => isPluginEnabled(plugin)).map(([plugin, label]) => ({
            id: `${plugin}:${label}`,
            label: `${plugin}: ${label}`,
            run: () => equicord.native.runToolboxAction?.(plugin, label)
        }))
    ];
}

function setDiscord(id: string, binds?: string[]) {
    const next = { ...settings.store.discord };
    if (binds) next[id] = binds;
    else delete next[id];
    settings.store.discord = next;
}

function setBind(id: string, combo?: string) {
    const next = { ...settings.store.deadbolt };
    if (combo) next[id] = combo;
    else delete next[id];
    settings.store.deadbolt = next;
}

function onKeyDown(e: KeyboardEvent) {
    if (e.repeat || MODIFIERS.has(e.key)) return;
    const combo = comboOf(e);
    if (listening) {
        e.preventDefault();
        const id = listening;
        listening = undefined;
        if (!combo || combo === "esc") return;
        if (id in DISCORD) setDiscord(id, [combo]);
        else setBind(id, combo);
        return;
    }
    if (!combo || e.textInputFocused !== false && typeable(combo)) return;
    const binds = settings.store.deadbolt ?? {};
    if (!Object.values(binds).includes(combo)) return;
    const action = actions().find(a => binds[a.id] === combo);
    if (!action) return;
    e.preventDefault();
    action.run();
}

function remap(data: Equicord.KeyEvent) {
    const discord = settings.store.discord ?? {};
    const changed = Object.keys(discord).filter(id => id in DISCORD);
    if (listening || !changed.length) return;
    const combo = [data.ctrl && "ctrl", data.meta && "meta", data.alt && "alt", data.shift && "shift", NAMES[data.key] ?? data.key].filter(Boolean).join("+");
    const id = data.textInputFocused !== false && typeable(combo) ? undefined : changed.find(id => discord[id].includes(combo));
    if (!id) return changed.some(id => DISCORD[id].includes(combo)) ? false : undefined;
    const parts = DISCORD[id][0].split("+");
    const key = parts[parts.length - 1];
    return { ...data, ctrl: parts.includes("ctrl"), alt: parts.includes("alt"), shift: parts.includes("shift"), meta: false, key: KEYS[key] ?? key, keyChar: null };
}

const settings = definePluginSettings({
    editor: {
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            const { deadbolt = {}, discord = {} } = settings.store;
            const deadboltRows = actions().map(a => ({ id: a.id, label: a.label, binds: deadbolt[a.id] ? [deadbolt[a.id]] : [], changed: a.id in deadbolt }));
            const discordRows = Object.keys(DISCORD).map(id => ({ id, label: nameOf(id), binds: discord[id] ?? DISCORD[id], changed: id in discord }));
            const all = [...deadboltRows, ...discordRows];
            const show = (list: typeof all) => list.filter(a => a.label.toLowerCase().includes(query.toLowerCase())).map((a): Equicord.UiNode => {
                const shared = all.filter(other => other.id !== a.id && other.binds.some(bind => a.binds.includes(bind))).map(other => other.label);
                return {
                    type: "row",
                    gap: 8,
                    align: "center",
                    children: [
                        {
                            type: "stack",
                            flexGrow: 1,
                            children: [
                                { type: "text", text: a.label, weight: 500 },
                                { type: "text", size: 12, color: listening === a.id ? "brand" : "muted", text: listening === a.id ? "Press the new shortcut, or Esc to cancel." : a.binds.map(pretty).join(", ") || "No shortcut" },
                                ...(shared.length ? [{ type: "text", size: 12, color: "warn", text: `Also used by ${shared.join(", ")}.` } satisfies Equicord.UiNode] : [])
                            ]
                        },
                        { type: "button", id: `change-${a.id}`, label: "Change", size: "small", action: `change|${a.id}` },
                        { type: "button", id: `remove-${a.id}`, label: "Remove", size: "small", variant: "secondary", disabled: !a.binds.length, action: `remove|${a.id}` },
                        ...(a.id in DISCORD ? [{ type: "button", id: `reset-${a.id}`, label: "Reset", size: "small", variant: "secondary", disabled: !a.changed, action: `reset|${a.id}` } satisfies Equicord.UiNode] : [])
                    ]
                };
            });
            return {
                type: "stack",
                gap: 8,
                children: [
                    { type: "input", id: "keybind-search", value: query, placeholder: "Search shortcuts", action: "search" },
                    { type: "heading", title: "Deadbolt actions" },
                    ...show(deadboltRows),
                    { type: "heading", title: "Discord shortcuts" },
                    ...show(discordRows)
                ]
            };
        },
        onAction(action, value) {
            const separator = action.indexOf("|");
            const id = action.slice(separator + 1);
            if (action === "search") query = value ?? "";
            else if (action.startsWith("change|")) listening = id;
            else {
                listening = undefined;
                if (id in DISCORD) setDiscord(id, action.startsWith("reset|") ? undefined : []);
                else setBind(id);
            }
        }
    }
}).withPrivateSettings<{ deadbolt?: Record<string, string>; discord?: Record<string, string[]>; }>();

export default definePlugin({
    name: "KeybindEditor",
    description: "Change the keys for Discord's own shortcuts and give Deadbolt actions keys of their own, with a warning when two share the same keys.",
    tags: ["Shortcuts", "Utility"],
    authors: [DeadboltDevs.K3],
    settings,
    gatewayBefore: {
        "equicord:keydown": remap
    },
    start() {
        addKeyListener("keydown", onKeyDown);
    },
    stop() {
        removeKeyListener("keydown", onKeyDown);
        listening = undefined;
        query = "";
    }
});
