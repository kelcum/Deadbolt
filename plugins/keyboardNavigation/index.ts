import { addKeyListener, type KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { plugins } from "@api/PluginManager";
import { definePluginSettings, migrateSettingFromStorage, Settings } from "@api/Settings";
import { GuildStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { checkForUpdates, getDebugInfo, openEquicordSettings, openExternal, openSettingsFolder, relaunch, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const DEFAULT_HOTKEY = ["Control", "Shift", "P"];
const pages = new Map([
    ["Open Equicord tab", "Equicord"],
    ["Open Plugin tab", "Plugins"],
    ["Open Themes tab", "Themes"],
    ["Open Updater tab", "Updater"],
    ["Open Cloud tab", "Cloud"],
    ["Open Backup & Restore tab", "Backup & Restore"],
    ["Open Quick CSS File", "QuickCSS"],
]);

function getHotkey(): string[] {
    const keys = settings.store.hotkey;
    return Array.isArray(keys) && keys.length > 0 ? keys : DEFAULT_HOTKEY;
}

function formatHotkey(): string {
    return getHotkey().map(k => k.charAt(0).toUpperCase() + k.slice(1)).join(" + ");
}

const settings = definePluginSettings({
    hotkey: {
        description: "The hotkey to open the command palette.",
        type: OptionType.COMPONENT,
        default: DEFAULT_HOTKEY,
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            {
                                type: "input",
                                id: "kb-nav-hotkey",
                                value: formatHotkey(),
                                placeholder: "Control + Shift + P",
                                action: "set-hotkey",
                            },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-hotkey" && typeof value === "string") {
                const parsed = value.split("+").map(s => s.trim()).filter(Boolean);
                settings.store.hotkey = parsed.length ? parsed : DEFAULT_HOTKEY;
            }
        },
    },
    allowMouseControl: {
        description: "Allow the mouse to control the command palette.",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

let modal: Equicord.CustomModalHandle | undefined;
let navigate: ((key: string) => void) | undefined;

function closePalette() {
    modal?.close();
    modal = undefined;
    navigate = undefined;
}

function onKeyDown(event: KeyboardEvent) {
    if (modal && event.key === "Escape") {
        event.preventDefault();
        closePalette();
        return;
    }
    if (navigate && ["ArrowUp", "ArrowDown", "Enter"].includes(event.key)) {
        event.preventDefault();
        navigate(event.key);
        return;
    }
    if (event.repeat || modal) return;
    const modifiers: Record<string, boolean> = { control: event.ctrlKey, ctrl: event.ctrlKey, shift: event.shiftKey, meta: event.metaKey, alt: event.altKey };
    const keys = getHotkey().map(key => key.toLowerCase());
    if (!keys.includes(event.key.toLowerCase()) || !keys.every(key => modifiers[key] ?? key === event.key.toLowerCase())) return;
    event.preventDefault();
    let choices = [
        ...pages.keys(), "Open Settings Folder", "Check for Updates", "Navigate to Server",
        "Copy Git Info", "Open in Browser", "Open in Github", "Quick Fetch", "Restart Client", "Toggle Plugin",
    ];
    let servers: string[] | undefined;
    let selected = 0;
    let query = "";
    let plugin = "";
    let prompt = "";
    let filtered: number[] = [];
    function render(): Equicord.UiNode {
        const search = query.toLowerCase();
        filtered = choices.flatMap((label, index) => label.toLowerCase().includes(search) ? [index] : []);
        const start = Math.max(0, selected - 19);
        return {
            type: "stack", gap: 6, children: [
                { type: "input", id: "query", action: "search", value: query, placeholder: prompt || "Search the Command Palette" },
                ...filtered.slice(start, start + 20).map((index, i): Equicord.UiNode => ({
                    type: "button", id: String(i), action: String(start + i), label: choices[index],
                    active: selected === start + i, disabled: !settings.store.allowMouseControl, variant: "secondary",
                })),
            ],
        };
    }
    async function choose(index: number) {
        const label = choices[index];
        if (!prompt && !label) return;
        if (prompt) {
            const fetchText = prompt.startsWith("Enter URL");
            closePalette();
            try {
                const url = new URL(query.trim().replace(/^(?:https?:\/\/)?([\w-]+\.)/i, "https://$1"));
                if (url.protocol !== "https:") throw new Error();
                if (fetchText) {
                    const response = await fetch(url.href);
                    copyToClipboard?.(await response.text());
                    showToast?.("Copied response to clipboard!", "success");
                } else openExternal?.(url.href);
            } catch {
                showToast?.(fetchText ? "Issue fetching URL" : "Invalid URL", "critical");
            }
            return;
        }
        if (servers) {
            closePalette();
            openExternal?.(`discord://-/channels/${servers[index]}`);
            return;
        }
        if (plugin) {
            closePalette();
            Settings.plugins[plugin].enabled = label === "Enable";
            return;
        }
        if (choices !== commands) {
            plugin = label;
            choices = ["Enable", "Disable"];
        } else if (label === "Navigate to Server") {
            const guilds = GuildStore.getGuilds().filter(guild => guild.name);
            servers = guilds.map(guild => guild.id);
            choices = guilds.map(guild => guild.name);
        } else if (label === "Toggle Plugin") {
            choices = Object.keys(plugins).filter(name => !plugins[name].required).sort();
        } else if (label === "Open in Browser" || label === "Quick Fetch") {
            prompt = label === "Quick Fetch" ? "Enter URL to fetch (GET only)" : "Enter a URL";
            choices = [];
        } else {
            closePalette();
            if (label === "Open Settings Folder") openSettingsFolder?.();
            if (label === "Check for Updates") checkForUpdates?.();
            const page = label === "Check for Updates" ? "Updater" : pages.get(label);
            if (page && !openEquicordSettings?.(page)) showToast?.(`Could not open ${page}.`, "danger");
            if (label === "Restart Client") relaunch?.();
            if (label === "Open in Github") openExternal?.("https://github.com/Equicord/Equicord-2");
            if (label === "Copy Git Info") {
                copyToClipboard?.(`gitHash: ${getDebugInfo?.().gitHash.slice(0, 7)}\ngitRemote: Equicord/Equicord-2`);
                showToast?.("Copied git info to clipboard!", "success");
            }
            return;
        }
        query = "";
        selected = 0;
        modal?.update({ title: prompt ? "Text Input" : "Multiple Choice", body: render() });
    }
    const commands = choices;
    modal = openModal({
        title: "Command Palette",
        body: render(),
        onAction(action, value) {
            if (action === "search") {
                query = value ?? "";
                selected = 0;
                if (!prompt) modal?.update({ body: render() });
            } else if (settings.store.allowMouseControl) void choose(filtered[Number(action)]);
        },
        onClose() {
            navigate = undefined;
            modal = undefined;
        },
    });
    if (!modal.native) {
        modal = undefined;
        return;
    }
    navigate = key => {
        if (key === "Enter") return void choose(filtered[selected]);
        selected = Math.max(0, Math.min(filtered.length - 1, selected + (key === "ArrowDown" ? 1 : -1)));
        modal?.update({ body: render() });
    };
}

definePlugin({
    name: "KeyboardNavigation",
    description: "Allows you to navigate the UI with a keyboard.",
    tags: ["Accessibility", "Shortcuts"],
    authors: [Devs.Ethan],
    settings,
    start() {
        addKeyListener("keydown", onKeyDown);
    },
    stop() {
        removeKeyListener("keydown", onKeyDown);
        closePalette();
    },
});

migrateSettingFromStorage("hotkey", "hotkey", keys =>
    Array.isArray(keys) && keys.length > 0 && keys.every(key => typeof key === "string" && key.trim().length > 0));
