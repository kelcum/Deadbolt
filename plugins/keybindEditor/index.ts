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

let listening: string | undefined;
let query = "";

function comboOf(e: KeyboardEvent) {
    const key = CODES[e.code] ?? e.code.match(/^(?:Key|Digit|Numpad)(\w)$/)?.[1].toLowerCase() ?? (/^F\d+$/.test(e.code) ? e.code.toLowerCase() : undefined);
    if (!key) return;
    return [e.ctrlKey && "ctrl", e.metaKey && "meta", e.altKey && "alt", e.shiftKey && "shift", key].filter(Boolean).join("+");
}

const pretty = (combo: string) => combo.split("+").map(part => PRETTY[part] ?? part.charAt(0).toUpperCase() + part.slice(1)).join("+");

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
        setBind(id, combo && combo !== "esc" ? combo : settings.store.deadbolt?.[id]);
        return;
    }
    if (!combo || e.textInputFocused !== false && !/^(ctrl|meta|alt)\+|(^|\+)f\d+$/.test(combo)) return;
    const binds = settings.store.deadbolt ?? {};
    if (!Object.values(binds).includes(combo)) return;
    const action = actions().find(a => binds[a.id] === combo);
    if (!action) return;
    e.preventDefault();
    action.run();
}

const settings = definePluginSettings({
    editor: {
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            const binds = settings.store.deadbolt ?? {};
            const all = actions();
            const rows = all.filter(a => a.label.toLowerCase().includes(query.toLowerCase())).map((a): Equicord.UiNode => {
                const bind = binds[a.id];
                const shared = bind ? all.filter(other => other.id !== a.id && binds[other.id] === bind).map(other => other.label) : [];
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
                                { type: "text", size: 12, color: listening === a.id ? "brand" : "muted", text: listening === a.id ? "Press the new shortcut, or Esc to cancel." : bind ? pretty(bind) : "No shortcut" },
                                ...(shared.length ? [{ type: "text", size: 12, color: "warn", text: `Also used by ${shared.join(", ")}.` } satisfies Equicord.UiNode] : [])
                            ]
                        },
                        { type: "button", id: `change-${a.id}`, label: "Change", size: "small", action: `change|${a.id}` },
                        { type: "button", id: `remove-${a.id}`, label: "Remove", size: "small", variant: "secondary", disabled: !bind, action: `remove|${a.id}` }
                    ]
                };
            });
            return {
                type: "stack",
                gap: 8,
                children: [
                    { type: "input", id: "keybind-search", value: query, placeholder: "Search shortcuts", action: "search" },
                    { type: "heading", title: "Deadbolt actions" },
                    ...rows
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
                setBind(id);
            }
        }
    }
}).withPrivateSettings<{ deadbolt?: Record<string, string>; }>();

export default definePlugin({
    name: "KeybindEditor",
    description: "Give Deadbolt actions keys of their own, with a warning when two share the same keys.",
    tags: ["Shortcuts", "Utility"],
    authors: [DeadboltDevs.K3],
    settings,
    start() {
        addKeyListener("keydown", onKeyDown);
    },
    stop() {
        removeKeyListener("keydown", onKeyDown);
        listening = undefined;
        query = "";
    }
});
