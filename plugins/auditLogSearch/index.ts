import { RestAPI } from "@api/RestAPI";
import { ChannelStore, GuildStore, PermissionStore, UserStore } from "@api/Stores";
import { DeadboltDevs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import { formatDateTime } from "@utils/text";
import definePlugin from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const PAGE = 100;

let modal: Equicord.CustomModalHandle | undefined;

const ACTIONS: Record<number, string> = {
    1: "Updated the server",
    10: "Created a channel", 11: "Updated a channel", 12: "Deleted a channel",
    13: "Added a channel permission", 14: "Updated a channel permission", 15: "Removed a channel permission",
    20: "Kicked a member", 21: "Pruned members", 22: "Banned a member", 23: "Unbanned a member",
    24: "Updated a member", 25: "Changed a member's roles", 26: "Moved members in voice", 27: "Disconnected members from voice", 28: "Added a bot",
    30: "Created a role", 31: "Updated a role", 32: "Deleted a role",
    40: "Created an invite", 41: "Updated an invite", 42: "Deleted an invite",
    50: "Created a webhook", 51: "Updated a webhook", 52: "Deleted a webhook",
    60: "Added an emoji", 61: "Updated an emoji", 62: "Deleted an emoji",
    72: "Deleted messages", 73: "Bulk deleted messages", 74: "Pinned a message", 75: "Unpinned a message",
    80: "Added an integration", 81: "Updated an integration", 82: "Removed an integration",
    83: "Started a stage", 84: "Updated a stage", 85: "Ended a stage",
    90: "Added a sticker", 91: "Updated a sticker", 92: "Deleted a sticker",
    100: "Created an event", 101: "Updated an event", 102: "Cancelled an event",
    110: "Created a thread", 111: "Updated a thread", 112: "Deleted a thread",
    121: "Updated command permissions",
    130: "Added a soundboard sound", 131: "Updated a soundboard sound", 132: "Deleted a soundboard sound",
    140: "Created an AutoMod rule", 141: "Updated an AutoMod rule", 142: "Deleted an AutoMod rule",
    143: "AutoMod blocked a message", 144: "AutoMod flagged a message", 145: "AutoMod timed out a member", 146: "AutoMod quarantined a member",
};

interface Row {
    id: string;
    title: string;
    details: string;
    ids: string;
}

function textOf(value: unknown): string {
    if (value === null || value === undefined) return "nothing";
    if (Array.isArray(value)) return value.map(textOf).join(", ");
    if (typeof value === "object") return "name" in value ? String(value.name) : Object.values(value).map(textOf).join(" ");
    return String(value);
}

function openSearch(guildId: string) {
    const names = new Map<string, string>();
    let rows: Row[] = [];
    let query = "";
    let more = true;
    let loading = false;

    const nameOf = (id: string) => {
        const user = UserStore.getUser(id);
        const channel = ChannelStore.getChannel(id);
        return names.get(id) ?? user?.username ?? (channel && `#${channel.name}`) ?? GuildStore.getGuild(guildId)?.roles?.find((role: any) => role.id === id)?.name ?? id;
    };

    const list = (): Equicord.UiNode[] => {
        const words = query.toLowerCase().split(/\s+/);
        const found = rows.filter(({ title, details, ids }) => words.every(word => `${title}\n${details}\n${ids}`.toLowerCase().includes(word)));
        if (!found.length) return [{ type: "text", text: loading ? "Loading the audit log..." : rows.length ? "No entries match your search." : more ? "Couldn't load the audit log." : "No audit log entries yet.", color: "muted" }];
        return found.map(({ id, title, details }) => ({
            type: "stack",
            gap: 4,
            children: [
                { type: "text", text: title, weight: 600 },
                { type: "text", text: [formatDateTime(timestampFromSnowflake(id)), details].filter(Boolean).join("\n"), size: 14, color: "muted" },
            ],
        }));
    };
    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 12,
        children: [
            { type: "input", id: "audit-search", value: query, placeholder: "Search names, reasons and changes", action: "search" },
            { type: "text", text: `Searching the newest ${rows.length} entries.`, size: 12, color: "muted" },
            { type: "scroll", maxHeight: 400, gap: 12, children: list() },
        ],
    });
    const footer = (): Equicord.CustomModalFooterButton[] => [
        { label: "Load older entries", action: "more", variant: "secondary", disabled: loading || !more },
        { label: "Close", action: "close", variant: "primary" },
    ];
    const refresh = () => modal?.update({ body: body(), footer: footer() });

    async function load() {
        if (loading) return;
        loading = true;
        refresh();
        try {
            const { body } = await RestAPI.get({ url: `/guilds/${guildId}/audit-logs`, query: { limit: PAGE, before: rows.at(-1)?.id } });
            for (const user of [...body.users, ...body.webhooks, ...body.integrations]) names.set(user.id, user.username ?? user.name);
            rows = [...rows, ...body.audit_log_entries.map((entry: Record<string, any>) => ({
                id: entry.id,
                ids: `${entry.user_id} ${entry.target_id}`,
                title: `${entry.user_id ? nameOf(entry.user_id) : "Discord"}: ${ACTIONS[entry.action_type] ?? `Action ${entry.action_type}`}`,
                details: [
                    entry.target_id && `Target: ${nameOf(entry.target_id)}`,
                    entry.reason && `Reason: ${entry.reason}`,
                    ...(entry.changes ?? []).map((change: any) => `${change.key.replace(/[$_]/g, " ").trim()}: ${textOf(change.old_value)} to ${textOf(change.new_value)}`),
                ].filter(Boolean).join("\n"),
            }))];
            more = body.audit_log_entries.length === PAGE;
        } catch {
            showToast?.("Couldn't load the audit log.", "critical");
        }
        loading = false;
        refresh();
    }

    modal?.close();
    modal = openModal({
        title: "Search audit log",
        size: "lg",
        body: body(),
        footer: footer(),
        onAction(action, value) {
            if (action === "close") modal?.close();
            else if (action === "more") load();
            else {
                query = value ?? "";
                refresh();
            }
        },
    });
    load();
}

definePlugin({
    name: "AuditLogSearch",
    description: "Right click a server to search its audit log by names, reasons and changed values.",
    tags: ["Servers", "Utility"],
    authors: [DeadboltDevs.K3],
    contextMenus: {
        "guild-context"(children, { guildId }) {
            const guild = guildId && GuildStore.getGuild(guildId);
            if (guild && PermissionStore.can(PermissionsBits.VIEW_AUDIT_LOG, guild)) children.push({ id: "vc-auditlogsearch", label: "Search Audit Log", onClick: () => openSearch(guildId) });
        },
    },
    stop() {
        modal?.close();
    },
});
