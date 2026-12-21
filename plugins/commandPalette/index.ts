import { addKeyListener, type KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { isPluginEnabled, plugins } from "@api/PluginManager";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings, Settings } from "@api/Settings";
import * as Storage from "@api/Storage";
import { ChannelStore, RelationshipStore, SelectedChannelStore, UserStore, VoiceActions } from "@api/Stores";
import { getLegacyUserSetting, getUserSettingLazy, updateUserSettings } from "@api/UserSettings";
import { EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { getDebugInfo, openChannel, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const DEFAULT_HOTKEY = [getDebugInfo?.()?.os === "macos" ? "meta" : "ctrl", "shift", "p"];
const saved = Storage.get<string>("hotkey", "").toLowerCase().split("+").map(key => key.trim()).filter(Boolean);
const statuses = [["online", "Online"], ["idle", "Idle"], ["dnd", "Do Not Disturb"], ["invisible", "Invisible"]];
const themes = [["light", "Light"], ["darker", "Ash"], ["dark", "Dark"], ["midnight", "Onyx"]];
let palette: Equicord.CustomModalHandle | undefined;
let handlePaletteKey: ((key: string) => boolean) | undefined;

function closePalette() {
    palette?.close();
    palette = undefined;
    handlePaletteKey = undefined;
}

interface Item {
    label: string;
    keywords?: string;
    run?: () => unknown;
    page?: () => { placeholder: string; items: Item[]; };
    plugin?: Equicord.PluginInfo;
}

const settings = definePluginSettings({
    hotkey: {
        type: OptionType.COMPONENT,
        default: saved.length ? saved : DEFAULT_HOTKEY,
        render(): Equicord.UiNode {
            const current = settings.store.hotkey.map(key => key[0]?.toUpperCase() + key.slice(1)).join("+");
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "text", text: "Open palette hotkey", weight: 600 },
                    {
                        type: "input",
                        id: "cp-hotkey",
                        value: current,
                        placeholder: DEFAULT_HOTKEY.join("+"),
                        action: "set-hotkey",
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "set-hotkey" && typeof value === "string") {
                const next = value.toLowerCase().split("+").map(key => key.trim()).filter(Boolean);
                settings.store.hotkey = next.length ? next : DEFAULT_HOTKEY;
            }
        },
    },
    closeAfterExecute: {
        description: "Close the palette after running a command.",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

function onKeyDown(event: KeyboardEvent) {
    if (!event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey && handlePaletteKey?.(event.key)) {
        event.preventDefault();
        return;
    }
    if (event.repeat || (event.textInputFocused && !event.ctrlKey && !event.metaKey && !event.altKey)) return;
    const keys = [event.key === " " ? "space" : event.key.toLowerCase()];
    if (event.ctrlKey) keys.push("ctrl");
    if (event.metaKey) keys.push("meta");
    if (event.shiftKey) keys.push("shift");
    if (event.altKey) keys.push("alt");
    if (keys.sort().join("+") !== [...settings.store.hotkey].sort().join("+")) return;
    event.preventDefault();
    if (palette) {
        closePalette();
        return;
    }

    const items: Item[] = [];
    const guildId = ChannelStore.getChannel(SelectedChannelStore.getChannelId() ?? "")?.guild_id;
    if (guildId && openChannel) {
        items.push({
            label: "Go to Channel",
            keywords: "jump",
            page: () => ({
                placeholder: "Search channels...",
                items: ChannelStore.getChannels(guildId)
                    .filter(channel => channel.name && [0, 5, 10, 11, 12, 15, 16].includes(channel.type))
                    .map(channel => ({ label: "#" + channel.name, run: () => openChannel?.(channel.id, guildId) })),
            }),
        });
    }
    if (openChannel) {
        items.push({
            label: "Open DM",
            keywords: "friends",
            page: () => ({
                placeholder: "Search friends...",
                items: RelationshipStore.getFriends().flatMap(friend => {
                    const user = friend.user ?? UserStore.getUser(friend.id);
                    if (!user?.id || !user.username) return [];
                    return [{
                        label: user.global_name || user.username,
                        keywords: user.username,
                        async run() {
                            const { body } = await RestAPI.post<{ id: string }>({
                                url: "/users/@me/channels",
                                body: { recipient_id: user.id },
                            });
                            if (body?.id) openChannel?.(body.id);
                        },
                    }];
                }),
            }),
        });
    }
    items.push(
        { label: "Toggle Mute", keywords: "microphone voice", run: VoiceActions.toggleSelfMute },
        { label: "Toggle Deafen", keywords: "audio voice", run: VoiceActions.toggleSelfDeaf },
        {
            label: "Set Status",
            page: () => ({
                placeholder: "Search statuses...",
                items: statuses.map(([value, label]) => ({
                    label,
                    async run() {
                        await getUserSettingLazy<string>("status", "status").updateSetting(value);
                        showToast?.("Status set to " + label + ".", "success");
                    },
                })),
            }),
        },
        {
            label: "Toggle Theme",
            keywords: "light ash dark onyx appearance",
            async run() {
                const current = getLegacyUserSetting("theme", "dark");
                const [theme, label] = themes[(themes.findIndex(([value]) => value === current) + 1) % themes.length];
                await updateUserSettings({ theme });
                showToast?.("Theme set to " + label + ".", "success");
            },
        },
        {
            label: "Manage Plugins",
            keywords: "enable disable toggle",
            page: () => ({
                placeholder: "Search plugins...",
                items: Object.values(plugins).filter(plugin => !plugin.required)
                    .sort((a, b) => a.name.localeCompare(b.name))
                    .map(plugin => ({ label: plugin.name, plugin })),
            }),
        },
    );

    const home = { placeholder: "Search for commands...", items };
    let page = home;
    let selected = 0;
    let query = "";
    let results: Item[] = [];
    function render(): Equicord.UiNode {
        const search = query.toLowerCase().trim();
        results = page.items.filter(item => (item.label + " " + (item.keywords ?? "")).toLowerCase().includes(search));
        return {
            type: "stack",
            gap: 6,
            children: [
                { type: "input", id: "search", value: query, placeholder: page.placeholder, action: "search" },
                results.length ? {
                    type: "scroll",
                    maxHeight: 360,
                    children: results.map(({ label, plugin }, index) => {
                        if (!plugin) return { type: "button", id: String(index), action: String(index), active: selected === index, label, variant: "secondary" };
                        return {
                            type: "row", gap: 6, wrap: true, align: "center",
                            children: [
                                { type: "text", text: label },
                                { type: "button", id: "toggle-" + label, action: String(index), active: selected === index, label: isPluginEnabled(label) ? "Disable Plugin" : "Enable Plugin", variant: "secondary" },
                                { type: "button", id: "settings-" + label, action: "settings:" + index, label: "Open Plugin Settings", variant: "secondary" },
                            ],
                        };
                    }),
                } : { type: "text", text: "No results" },
            ],
        };
    }

    function onAction(action: string, value?: string) {
        if (action === "search") {
            selected = 0;
            query = value ?? "";
            palette?.update({ body: render() });
            return;
        }
        const item = results[Number(action.replace(/^settings:/, ""))];
        if (item?.plugin) {
            const { name, requiresRestart } = item.plugin;
            if (action.startsWith("settings:")) {
                openModal({ title: name, size: "lg", body: { type: "plugin_settings", name } });
                return;
            }
            const enabled = !isPluginEnabled(name);
            Settings.plugins[name].enabled = enabled;
            const result = name + (enabled ? " enabled." : " disabled.");
            if (requiresRestart) showToast?.(result + " Restart to apply.");
            else showToast?.(result, "success");
            palette?.update({ body: render() });
        } else if (item?.page) {
            selected = 0;
            page = item.page();
            query = "";
            palette?.update({ title: item.label, body: render() });
        } else if (item?.run) {
            void Promise.resolve(item.run()).catch(() => {});
            if (settings.store.closeAfterExecute) closePalette();
        }
    }

    palette = openModal({
        title: "Equicord",
        body: render(),
        onAction,
        onClose() {
            palette = undefined;
            handlePaletteKey = undefined;
        },
    });
    if (!palette.native) {
        palette = undefined;
        return;
    }
    handlePaletteKey = key => {
        if (key === "ArrowDown" || key === "ArrowUp") {
            selected = Math.max(0, Math.min(results.length - 1, selected + (key === "ArrowDown" ? 1 : -1)));
            palette?.update({ body: render() });
        } else if (key === "Enter") {
            onAction(String(selected));
        } else if (key === "Escape" && query) {
            onAction("search", "");
        } else if ((key === "Escape" || (key === "Backspace" && !query)) && page !== home) {
            page = home;
            query = "";
            selected = 0;
            palette?.update({ title: "Equicord", body: render() });
        } else {
            return false;
        }
        return true;
    };
}

definePlugin({
    name: "CommandPalette",
    description: "Raycast style command palette for running actions anywhere in Discord",
    tags: ["Customisation", "Commands", "Shortcuts"],
    authors: [EquicordDevs.justjxke],
    settings,
    start() {
        addKeyListener("keydown", onKeyDown);
    },
    stop() {
        removeKeyListener("keydown", onKeyDown);
        closePalette();
    },
});
