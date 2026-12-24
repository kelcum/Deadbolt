import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

type Scope = "user" | "channel" | "server";
type Rule = { scope: Scope; id: string; owner: string; expires: number; };

const SUPPRESS_NOTIFICATIONS = 1 << 12;
const DURATIONS = [[15, "15 minutes"], [60, "1 hour"], [480, "8 hours"], [1440, "24 hours"], [0, "Until removed"]] as const;

const settings = definePluginSettings({
    rules: { type: OptionType.CUSTOM, description: "Local notification rules", default: [] as Rule[], hidden: true },
});

let panel: Equicord.CustomModalHandle | undefined;

const validId = (value: string) => /^\d{17,20}$/.test(value);

function activeRules() {
    const now = Date.now();
    return settings.store.rules.filter(r => r.expires === 0 || r.expires > now);
}

const matches = (rule: Rule, owner: string, scope: string, id: string) => rule.owner === owner && rule.scope === scope && rule.id === id;

function add(owner: string, scope: Scope, id: string, minutes: number) {
    if (UserStore.getCurrentUser()?.id !== owner) return;
    const old = activeRules().filter(r => !matches(r, owner, scope, id));
    if (old.length >= 200) return void showToast?.("Notification rule limit reached.", "critical");
    settings.store.rules = [...old, { scope, id, owner, expires: minutes ? Date.now() + minutes * 60_000 : 0 }];
    showToast?.("Local notification rule saved.");
}

function remove(owner: string, scope: string, id: string) {
    if (UserStore.getCurrentUser()?.id !== owner) return;
    settings.store.rules = activeRules().filter(r => !matches(r, owner, scope, id));
}

function menuRow(scope: Scope, id: string | undefined): Equicord.ContextMenuRow[] | null {
    const owner = UserStore.getCurrentUser()?.id;
    if (!owner || !id || !validId(id) || id === owner) return null;
    const children: Equicord.ContextMenuChildItem[] = DURATIONS.map(([minutes, title]) => ({
        id: `db-notify-${scope}-${minutes}`,
        label: minutes ? `Silence for ${title}` : "Silence until removed",
        onClick: () => add(owner, scope, id, minutes),
    }));
    if (activeRules().some(r => matches(r, owner, scope, id))) children.push({ id: `db-notify-remove-${scope}`, label: "Remove silence rule", onClick: () => remove(owner, scope, id) });
    return [{ id: `db-notify-${scope}`, label: "Local notification control", children }];
}

function label(rule: Rule) {
    if (rule.scope === "user") return UserStore.getUser(rule.id)?.username ?? rule.id;
    if (rule.scope === "server") return GuildStore.getGuild(rule.id)?.name ?? rule.id;
    return ChannelStore.getChannel(rule.id)?.name || rule.id;
}

function render(owner: string): Equicord.UiNode {
    const note: Equicord.UiNode = { type: "text", text: "Local silence rules. Unread badges are left untouched.", color: "muted" };
    if (UserStore.getCurrentUser()?.id !== owner) return { type: "stack", gap: 8, children: [note, { type: "text", text: "Account changed." }] };
    const rules = activeRules().filter(r => r.owner === owner);
    return {
        type: "stack",
        gap: 8,
        children: [
            note,
            ...rules.length ? [] : [{ type: "text" as const, text: "No active rules. Right click a user, server or channel to add one." }],
            {
                type: "scroll",
                maxHeight: 400,
                gap: 8,
                children: rules.map(r => ({
                    type: "row",
                    justify: "between",
                    align: "center",
                    gap: 8,
                    children: [
                        {
                            type: "stack",
                            children: [
                                { type: "text", text: label(r), weight: 600 },
                                { type: "text", text: `${r.scope} · ${r.expires ? new Date(r.expires).toLocaleString() : "Until removed"}`, size: 12, color: "muted" },
                            ],
                        },
                        { type: "button", id: `unsilence-${r.scope}-${r.id}`, label: "Unsilence", size: "small", variant: "secondary", action: `remove:${r.scope}:${r.id}` },
                    ],
                })),
            },
        ],
    };
}

function open() {
    const owner = UserStore.getCurrentUser()?.id;
    if (!owner) return;
    panel?.close();
    panel = openModal({
        title: "Notification control",
        size: "md",
        body: render(owner),
        footer: [
            { label: "Refresh", action: "refresh", variant: "secondary" },
            { label: "Close", action: "close", variant: "primary" },
        ],
        onAction(action) {
            if (action === "close") return void panel?.close();
            const [verb, scope, id] = action.split(":");
            if (verb === "remove") remove(owner, scope, id);
            panel?.update({ body: render(owner) });
        },
    });
}

definePlugin({
    name: "NotificationControl",
    description: "Silence local message notifications from selected people, channels and servers for a chosen duration without altering unread counts.",
    authors: [DeadboltDevs.Zot],
    tags: ["Notifications", "Utility"],
    settings,

    contextMenus: {
        "user-context": (children, { userId }) => void children.push(menuRow("user", userId)),
        "channel-context": (children, { channelId }) => void children.push(menuRow("channel", channelId)),
        "thread-context": (children, { channelId }) => void children.push(menuRow("channel", channelId)),
        "gdm-context": (children, { channelId }) => void children.push(menuRow("channel", channelId)),
        "guild-context": (children, { guildId }) => void children.push(menuRow("server", guildId)),
    },

    toolboxActions: { "Notification rules": open },
    settingsAboutComponent: () => ({ type: "button", id: "open-rules", label: "Open notification rules", size: "small", action: "open" }),
    onAboutAction: open,

    gatewayBefore: {
        MESSAGE_CREATE(message: Record<string, any>) {
            const owner = UserStore.getCurrentUser()?.id;
            const user: string | undefined = message.author?.id;
            if (!owner || user === owner) return;
            const ids = { user, channel: message.channel_id, server: message.guild_id ?? ChannelStore.getChannel(message.channel_id)?.guild_id };
            if (!activeRules().some(r => r.owner === owner && r.id === ids[r.scope])) return;
            return { ...message, flags: (message.flags ?? 0) | SUPPRESS_NOTIFICATIONS };
        },
    },

    stop() {
        panel?.close();
        panel = undefined;
    },
});
