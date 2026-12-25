import { addServerListElement } from "@api/ServerList";
import { ChannelStore, GuildStore, UserStore } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel, showToast } from "@utils/native";
import definePlugin from "@utils/types";

let removeButton: (() => void) | undefined;
let picker: { close(): void; } | undefined;

definePlugin({
    name: "ServerSearch",
    description: "Navigate your servers better with a quick search button",
    tags: ["Shortcuts", "Servers"],
    authors: [EquicordDevs.camila314],

    start() {
        removeButton = addServerListElement("server-search", {
            icon: "icons/Search.svg",
            label: "Search",
            tooltip: "Search",
            onClick() {
                picker?.close();
                const guilds = new Map(GuildStore.getGuilds().map(g => [g.id, g.name]));
                const channels = new Map<string, { name: string; guild: string; guildId: string | null; }>();
                for (const ch of ChannelStore.getChannels()) {
                    if (!ch?.id || ![0, 1, 3, 5, 10, 11, 12, 15, 16].includes(ch.type)) continue;
                    const guild = guilds.get(ch.guild_id) || "";
                    let name = ch.name;
                    if (!name && !ch.guild_id) {
                        const recipients = ch.recipients ?? ch.recipient_ids ?? [];
                        name = recipients.map((user: any) => {
                            const cached = UserStore.getUser(user.id ?? user);
                            return cached?.global_name || cached?.username || user.global_name || user.username;
                        }).filter(Boolean).join(", ");
                    }
                    if (name) channels.set(ch.id, { name, guild, guildId: ch.guild_id ?? null });
                }
                function body(query: string): Equicord.UiNode {
                    const words = query.trim().toLowerCase().replace(/^[#@]/, "").split(/\s+/);
                    const matches: Equicord.UiNode[] = [];
                    for (const [id, ch] of channels) {
                        const target = (ch.guild + " " + ch.name + " " + id).toLowerCase();
                        if (!words.every(word => target.includes(word))) continue;
                        matches.push({
                            type: "button", id: "channel-" + id, action: "open:" + id, variant: "secondary",
                            label: ch.guild ? ch.guild + " / #" + ch.name : ch.name,
                        });
                        if (matches.length === 50) break;
                    }
                    if (!matches.length) matches.push({ type: "text", text: "No matching channels", color: "muted" });
                    return { type: "stack", gap: 8, children: [
                        { type: "input", id: "query", value: query, action: "query", placeholder: "Server, channel or DM" },
                        { type: "scroll", maxHeight: 360, gap: 4, children: matches },
                    ] };
                }
                const modal = openModal({
                    title: "Search",
                    body: body(""),
                    onAction(action, value) {
                        if (action === "query") {
                            modal.update({ body: body(value ?? "") });
                            return;
                        }
                        if (!action.startsWith("open:")) return;
                        const id = action.slice(5);
                        const channel = channels.get(id);
                        if (!channel) return;
                        if (openChannel?.(id, channel.guildId)) modal.close();
                        else showToast?.("Could not open this channel.", "danger");
                    },
                    onClose() {
                        if (picker === modal) picker = undefined;
                    },
                });
                picker = modal;
            },
        });
    },

    stop() {
        picker?.close();
        removeButton?.();
    },
});
