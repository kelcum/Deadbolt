import { addServerListElement } from "@api/ServerList";
import { ChannelStore, GuildStore, PermissionStore } from "@api/Stores";
import { EquicordDevs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel, showToast } from "@utils/native";
import definePlugin from "@utils/types";

let removeButton: (() => void) | undefined;
let picker: Equicord.CustomModalHandle | undefined;

interface Destination {
    id: string;
    guildId: string;
    server: string;
    channel: string;
    position: number;
}

function openSearch() {
    if (picker) return;
    const names = new Map(GuildStore.getGuilds().map(guild => [guild.id, guild.name]));
    const channels: Destination[] = [];
    for (const channel of ChannelStore.getChannels()) {
        const server = names.get(channel.guild_id);
        if (!server || !channel.name || ![0, 5, 15, 16].includes(channel.type)) continue;
        if (!PermissionStore.can(PermissionsBits.VIEW_CHANNEL, channel)) continue;
        channels.push({
            id: channel.id, guildId: channel.guild_id, channel: channel.name, server,
            position: channel.position ?? 0,
        });
    }
    channels.sort((a, b) => a.server.localeCompare(b.server) || a.position - b.position);
    let visible: Destination[] = [];
    let query = "";

    function render(): Equicord.UiNode {
        const search = query.trim().toLowerCase();
        const seen = new Set<string>();
        visible = [];
        for (const item of channels) {
            if (!search.startsWith("#") && item.server.toLowerCase().includes(search)) {
                if (seen.has(item.guildId)) continue;
                seen.add(item.guildId);
            } else if (!item.channel.toLowerCase().includes(search.replace(/^#/, ""))) continue;
            visible.push(item);
            if (visible.length === 20) break;
        }
        const children: Equicord.UiNode[] = [
            { type: "input", id: "search", action: "search", value: query, placeholder: "Search servers or #channels" },
        ];
        for (const item of visible) {
            const action = "open:" + item.id;
            children.push({ type: "button", id: action, action, label: item.server + " · #" + item.channel, variant: "secondary" });
        }
        if (!visible.length) children.push({ type: "text", text: "No matching servers or channels", color: "muted" });
        return { type: "stack", gap: 6, children };
    }

    const modal = openModal({
        title: "Server Search",
        body: render(),
        onAction(action, value) {
            if (picker !== modal) return;
            if (action === "search") {
                query = value ?? "";
                modal.update({ body: render() });
                return;
            }
            const target = visible.find(item => action === "open:" + item.id);
            if (!target) return;
            const channel = ChannelStore.getChannel(target.id);
            if (channel?.guild_id === target.guildId && PermissionStore.can(PermissionsBits.VIEW_CHANNEL, channel)
                && openChannel?.(target.id, target.guildId)) modal.close();
            else showToast?.("Channel unavailable", "warning");
        },
        onClose() {
            if (picker === modal) picker = undefined;
        },
    });
    if (modal.native) picker = modal;
}

definePlugin({
    name: "ServerSearch",
    description: "Search servers and channels from the server list.",
    tags: ["Shortcuts", "Servers"],
    authors: [EquicordDevs.camila314],
    start() {
        removeButton = addServerListElement("server-search", {
            position: "above", icon: "icons/MagnifyingGlass.svg", label: "Search", tooltip: "Search",
            onClick: openSearch,
        });
    },
    stop() {
        removeButton?.();
        removeButton = undefined;
        picker?.close();
        picker = undefined;
    },
});
