import * as DataStore from "@api/DataStore";
import { refreshMemberListDecorators } from "@api/MemberListDecorators";
import { refreshMessageDecorations } from "@api/MessageDecorations";
import { definePluginSettings } from "@api/Settings";
import { EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { setCustomUserColors } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const DATASTORE_KEY = "equicord-customcolors";

let colors: Record<string, string> = {};
let active = false;

function refreshColors() {
    if (!active) return;
    setCustomUserColors?.(colors);
    refreshMemberListDecorators();
    refreshMessageDecorations();
}

function userColor(id: string | undefined) {
    const color = id && colors[id];
    return color && /^[0-9a-f]{6}$/i.test(color) ? "#" + color : undefined;
}

function openSetColorModal(id: string): void {
    let color = userColor(id)?.slice(1) ?? "05afff";
    const render = (): Equicord.UiNode => ({
        type: "stack",
        gap: 8,
        children: [
            { type: "heading", title: "Pick a Color" },
            { type: "color", id: "cuc-color", value: `#${color}`, action: "set-color" },
        ],
    });
    const modal = openModal({
        title: "Custom Color",
        size: "sm",
        body: render(),
        footer: [
            { label: "Save", variant: "primary", action: "save" },
            { label: "Delete Entry", variant: "critical-primary", action: "delete" },
        ],
        onAction(action, value) {
            if (action === "set-color" && typeof value === "string") {
                const hex = value.trim().replace(/^#/, "").toLowerCase();
                if (/^[0-9a-f]{6}$/.test(hex)) color = hex;
                modal.update({ body: render() });
                return;
            }
            if (action === "save") colors[id] = color;
            else if (action === "delete") delete colors[id];
            else return;
            void DataStore.set(DATASTORE_KEY, colors);
            refreshColors();
            modal.close();
        },
    });
}

const settings = definePluginSettings({
    dmList: {
        type: OptionType.BOOLEAN,
        description: "Show custom colors in the DM list.",
        default: true,
        onChange: refreshColors,
    },
    colorInServers: {
        type: OptionType.BOOLEAN,
        description: "Show custom colors in servers.",
        default: true,
        onChange: refreshColors,
    },
});

definePlugin({
    name: "CustomUserColors",
    description: "Show custom user colors in chat and member lists.",
    tags: ["Appearance", "Customisation", "Chat"],
    authors: [EquicordDevs.mochienya],
    contextMenus: {
        "user-context": (children, { userId }) => {
            if (!userId) return;
            children.push([{ id: "set-color", label: "Set Color", onClick: () => openSetColorModal(userId) }]);
        },
        "gdm-context": (children, { channelId }) => {
            if (!channelId) return;
            children.push([{ id: "set-color", label: "Set Color", onClick: () => openSetColorModal(channelId) }]);
        },
    },
    settings,

    renderMessageDecoration({ message, channel }) {
        if (setCustomUserColors) return null;
        if (!settings.store.colorInServers && (message.guild_id || channel?.guild_id)) return null;
        const color = userColor(message.author?.id);
        return color ? { type: "icon", icon: "icons/PaintPalette.svg", color, size: 14, tooltip: color } : null;
    },

    renderMemberListDecorator({ user, channel, type, guildId }) {
        if (type === "dm" ? !settings.store.dmList : guildId && !settings.store.colorInServers) return null;
        const id = user?.id ?? channel?.id;
        const color = userColor(id);
        return color ? { text: "●", color, tooltip: color, onClick: () => openSetColorModal(id) } : null;
    },

    async start() {
        active = true;
        const saved = await DataStore.get<Record<string, string>>(DATASTORE_KEY);
        if (!active) return;
        colors = saved ?? {};
        refreshColors();
    },

    stop() {
        active = false;
        setCustomUserColors?.({});
    },
});
