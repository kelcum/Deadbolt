import { addServerListElement } from "@api/ServerList";
import { ChannelStore, GuildStore, PermissionStore, UserStore } from "@api/Stores";
import { EquicordDevs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel, showToast } from "@utils/native";
import definePlugin from "@utils/types";

let removeButton: (() => void) | undefined;
let picker: Equicord.CustomModalHandle | undefined;

interface Destination {
    id: string;
    guildId?: string;
    server: string;
    channel: string;
    position: number;
}

function openSearch() {
    if (picker) return;
    const names = new Map(GuildStore.getGuilds().map(guild => [guild.id, guild.name]));
    const channels: Destination[] = [];
    for (const channel of ChannelStore.getChannels()) {
        if (channel.type === 1 || channel.type === 3) {
            const recipients: any[] = channel.recipients ?? channel.recipient_ids ?? [];
            const name = channel.name || recipients.map(user => {
                const cached = UserStore.getUser(user.id ?? user) ?? user;
                return cached.global_name || cached.username;
            }).filter(Boolean).join(", ");
            if (name) channels.push({ id: channel.id, channel: name, server: "", position: 0 });
            continue;
        }
        const server = names.get(channel.guild_id);
        if (!server || !channel.name || ![0, 5, 15, 16].includes(channel.type)) continue;
        if (!PermissionStore.can(PermissionsBits.VIEW_CHANNEL, channel)) continue;
        channels.push({
            id: channel.id, guildId: channel.guild_id, channel: channel.name, server,
            position: channel.position ?? 0,
        });
    }
    channels.sort((a, b) => Number(!a.guildId) - Number(!b.guildId) || a.server.localeCompare(b.server) || a.position - b.position);
    let visible: Destination[] = [];
    let query = "";

    function render(): Equicord.UiNode {
        const search = query.trim().toLowerCase();
        const words = search.replace(/^[#@]/, "").split(/\s+/);
        const seen = new Set<string>();
        visible = [];
        for (const item of channels) {
            if (search.startsWith(item.guildId ? "@" : "#")) continue;
            if (item.guildId && !search.startsWith("#") && item.server.toLowerCase().includes(search)) {
                if (seen.has(item.guildId)) continue;
                seen.add(item.guildId);
            } else {
                const target = (item.server + " " + item.channel).toLowerCase();
                if (!words.every(word => target.includes(word))) continue;
            }
            visible.push(item);
            if (visible.length === 20) break;
        }
        const children: Equicord.UiNode[] = [
            { type: "input", id: "search", action: "search", value: query, placeholder: "Search servers or #channels" },
        ];
        for (const item of visible) {
            const action = "open:" + item.id;
            children.push({ type: "button", id: action, action, label: item.guildId ? item.server + " · #" + item.channel : item.channel, variant: "secondary" });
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
            if (channel && (!target.guildId || PermissionStore.can(PermissionsBits.VIEW_CHANNEL, channel))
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
