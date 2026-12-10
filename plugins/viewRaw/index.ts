import { getContextMessage } from "./messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI, native } = equicord;

const SENSITIVE_KEYS = new Set([
    "email",
    "phone",
    "token",
    "mfa_enabled",
    "storeCountry",
    "store_country",
    "personalConnectionId",
    "personal_connection_id",
]);

let running = false;
let removeMessageContext: (() => void) | null = null;
const cleanups: (() => void)[] = [];

function getPopoverTooltip(): string {
    return settings.store.clickMethod === "Right"
        ? "Copy Raw (Click) / View Raw (Right Click)"
        : "View Raw (Click) / Copy Raw (Right Click)";
}

function syncMessageContextMenu(): void {
    if (!running) return;
    if (settings.store.messageContextMenu) {
        if (!removeMessageContext) {
            removeMessageContext = ui.contextMenus.add("message", {
                icon: "icons/AngleBrackets.svg",
                id: "vc-view-message-raw",
                label: "View Raw",
                onClick: handleViewRaw("message"),
            });
        }
    } else if (removeMessageContext) {
        removeMessageContext();
        removeMessageContext = null;
    }
}

const settings = definePluginSettings({
    clickMethod: {
        description: "Change the button to view the raw content/data of any message.",
        type: OptionType.SELECT,
        options: [
            { label: "Left Click to view the raw content.", value: "Left", default: true },
            { label: "Right click to view the raw content.", value: "Right" },
        ],
        onChange() {
            if (!running) return;
            ui.messagePopover.update("view-raw", {
                tooltip: getPopoverTooltip(),
                clickMethod: settings.store.clickMethod,
            });
        },
    },
    messageContextMenu: {
        description: "Show in message context menu",
        type: OptionType.BOOLEAN,
        default: false,
        onChange() {
            syncMessageContextMenu();
        },
    },
    sortKeys: {
        description: "Alphabetically sort the keys of the raw data.",
        type: OptionType.BOOLEAN,
        default: true,
    },
    stripSensitiveData: {
        description: "Remove sensitive data from the raw data, such as your email and phone number.",
        type: OptionType.BOOLEAN,
        default: true,
    },
});

function sanitize(value: any): any {
    if (Array.isArray(value)) return value.map(sanitize);
    if (!value || typeof value !== "object") return value;
    const keys = Object.keys(value);
    if (settings.store.sortKeys) keys.sort((a, b) => a.localeCompare(b));
    const out: Record<string, any> = {};
    for (const k of keys) {
        if (settings.store.stripSensitiveData && SENSITIVE_KEYS.has(k)) continue;
        out[k] = sanitize(value[k]);
    }
    return out;
}

function cleanMessage(msg: Record<string, any>): Record<string, any> {
    const copy = sanitize(msg);
    if (copy && typeof copy === "object") {
        delete copy.editHistory;
        delete copy.deleted;
        delete copy.firstEditTimestamp;
        if (Array.isArray(copy.attachments)) {
            for (const att of copy.attachments) {
                if (att && typeof att === "object") delete att.deleted;
            }
        }
    }
    return copy;
}

function findRoleInGuild(guildId?: string, roleId?: string): any {
    const guild = guildId ? stores.guild(guildId) : undefined;
    if (!guild) return undefined;
    const roles: any[] = Array.isArray(guild.roles)
        ? guild.roles
        : guild.roles && typeof guild.roles === "object"
            ? Object.values(guild.roles)
            : [];
    if (roleId) {
        return roles.find(r => String(r?.id) === roleId);
    }
    return roles.length ? roles : undefined;
}

function handleViewRaw(kind: "message" | "guild" | "channel" | "role" | "user" | "profile", popoverButton?: "left" | "right") {
    return async (event: Equicord.UiClickEvent) => {
        let data: any;
        if (kind === "message") {
            data = await getContextMessage(event);
        } else if (kind === "guild") {
            data = event.guildId ? stores.guild(event.guildId) : undefined;
        } else if (kind === "channel") {
            data = event.channelId ? stores.channel(event.channelId) : undefined;
        } else if (kind === "role") {
            const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined);
            const roleId = typeof event.value === "string" && /^\d+$/.test(event.value) ? event.value : undefined;
            data = findRoleInGuild(guildId, roleId);
        } else if (kind === "profile") {
            if (event.userId) {
                try {
                    const res = await RestAPI.get({
                        url: `/users/${event.userId}/profile`,
                        query: event.guildId ? { guild_id: event.guildId } : undefined,
                    });
                    data = res.body;
                } catch {
                    data = stores.user(event.userId);
                }
            }
        } else {
            data = event.userId ? stores.user(event.userId) : undefined;
        }

        if (!data) {
            native.showToast?.(`ViewRaw: no ${kind} data in context`, "warning");
            return;
        }

        const wantsCopy = popoverButton
            ? (popoverButton === "left" && settings.store.clickMethod === "Right")
                || (popoverButton === "right" && settings.store.clickMethod === "Left")
            : false;
        if (kind === "message" && wantsCopy) {
            const content = data.message_snapshots?.[0]?.message?.content ?? data.content;
            if (typeof content !== "string" || !content) {
                native.showToast?.("Can't copy empty message.", "danger");
                return;
            }
            native.copyToClipboard?.(content);
            native.showToast?.("Copied raw message content", "success");
            return;
        }

        const cleaned = kind === "message" ? cleanMessage(data) : sanitize(data);
        const formatted = JSON.stringify(cleaned, null, 4);
        const rawContent = kind === "message"
            ? (data.message_snapshots?.[0]?.message?.content ?? data.content)
            : undefined;
        const typeLabel = kind.charAt(0).toUpperCase() + kind.slice(1);
        const jsonLines = formatted.split("\n").slice(0, 300).map(line => ({
            type: "text" as const,
            text: line || " ",
            size: 12,
            color: "text",
        }));

        const children: Equicord.UiNode[] = [];
        if (typeof rawContent === "string" && rawContent) {
            children.push(
                { type: "text", text: "Message Content", size: 12, weight: 600, color: "muted" },
                {
                    type: "card",
                    padding: 10,
                    gap: 4,
                    children: [{ type: "text", text: rawContent, size: 13, color: "text" }],
                },
                { type: "text", text: `${typeLabel} Data`, size: 12, weight: 600, color: "muted" },
            );
        }
        children.push({
            type: "scroll",
            id: "viewraw-json",
            height: typeof rawContent === "string" && rawContent ? 300 : 400,
            gap: 2,
            padding: 10,
            children: jsonLines,
        });

        const footer: Equicord.CustomModalFooterButton[] = [];
        if (typeof rawContent === "string" && rawContent) {
            footer.push({
                id: "viewraw-copy-content",
                label: "Copy Raw Content",
                variant: "secondary",
                action: "copy-content",
            });
        }
        footer.push({
            id: "viewraw-copy-json",
            label: `Copy ${typeLabel} Data`,
            variant: "primary",
            action: "copy-json",
        });

        ui.modals.open({
            title: `Raw ${typeLabel} Data`,
            size: "lg",
            body: { type: "stack", gap: 8, children },
            footer,
            onAction(action) {
                if (action === "copy-content" && typeof rawContent === "string") {
                    if (native.copyToClipboard?.(rawContent)) {
                        native.showToast?.("Raw content copied to clipboard!", "success");
                    }
                } else if (action === "copy-json") {
                    if (native.copyToClipboard?.(formatted)) {
                        native.showToast?.(`${typeLabel} data copied to clipboard!`, "success");
                    }
                }
            },
        });
    };
}

definePlugin({
    name: "ViewRaw",
    description: "Copy and view the raw content/data of any message, channel or guild",
    tags: ["Chat", "Developers"],
    authors: [
        { name: "King Fish", id: "499400512559382538" },
        { name: "V", id: "343383572805058560" },
        { name: "rad", id: "610945092504780823" },
        { name: "lillith <3", id: "799319081723232267" },
    ],
    settings,

    start() {
        running = true;
        cleanups.push(
            ui.messagePopover.add("view-raw", {
                icon: "icons/AngleBrackets.svg",
                tooltip: getPopoverTooltip(),
                label: "View Raw",
                clickMethod: settings.store.clickMethod,
                onClick: handleViewRaw("message", "left"),
                onContextMenu: handleViewRaw("message", "right"),
            }),
            ui.contextMenus.add("guild-context", { icon: "icons/AngleBrackets.svg", id: "vc-view-guild-raw", label: "View Raw", onClick: handleViewRaw("guild") }),
            ui.contextMenus.add("guild-settings-role-context", { icon: "icons/AngleBrackets.svg", id: "vc-view-role-raw", label: "View Raw", onClick: handleViewRaw("role") }),
            ui.contextMenus.add("dev-context", { icon: "icons/AngleBrackets.svg", id: "vc-view-role-raw", label: "View Raw", onClick: handleViewRaw("role") }),
            ui.contextMenus.add("channel-context", { icon: "icons/AngleBrackets.svg", id: "vc-view-channel-raw", label: "View Raw", onClick: handleViewRaw("channel") }),
            ui.contextMenus.add("thread-context", { icon: "icons/AngleBrackets.svg", id: "vc-view-thread-raw", label: "View Raw", onClick: handleViewRaw("channel") }),
            ui.contextMenus.add("gdm-context", { icon: "icons/AngleBrackets.svg", id: "vc-view-gdm-raw", label: "View Raw", onClick: handleViewRaw("channel") }),
            ui.contextMenus.add("user-context", { icon: "icons/AngleBrackets.svg", id: "vc-view-user-raw", label: "View Raw", onClick: handleViewRaw("user") }),
            ui.contextMenus.add("user-profile-overflow-menu", { icon: "icons/AngleBrackets.svg", id: "vc-view-profile-raw", label: "View Raw", onClick: handleViewRaw("profile") }),
        );
        syncMessageContextMenu();
    },

    stop() {
        running = false;
        removeMessageContext?.();
        removeMessageContext = null;
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "viewraw",
            description: "Copy raw JSON for a message, channel, guild, role, or user to clipboard",
            usage: "/viewraw <message|channel|guild|role|user> [id]",
            execute(ctx) {
                const kind = (ctx.args[0] || "channel").toLowerCase();
                const id = ctx.args[1]?.replace(/\D/g, "") || "";
                let data: any;
                if (kind === "message" || kind === "msg") {
                    data = id ? stores.message(ctx.channelId, id) : stores.messages(ctx.channelId, 1)[0];
                } else if (kind === "channel") {
                    data = stores.channel(id || ctx.channelId);
                } else if (kind === "guild" || kind === "server") {
                    const gid = id || stores.channel(ctx.channelId)?.guild_id;
                    data = gid ? stores.guild(gid) : undefined;
                } else if (kind === "role") {
                    const gid = stores.channel(ctx.channelId)?.guild_id;
                    data = findRoleInGuild(gid, id || undefined);
                } else if (kind === "user") {
                    data = id ? stores.user(id) : stores.me();
                }
                if (!data) {
                    messages.sendBotMessage(ctx.channelId, `ViewRaw: could not find ${kind} ${id || "(current)"}.`);
                    return { cancel: true };
                }
                const cleaned = kind === "message" || kind === "msg" ? cleanMessage(data) : sanitize(data);
                const formatted = JSON.stringify(cleaned, null, 4);
                native.copyToClipboard?.(formatted);
                messages.sendBotMessage(ctx.channelId, `ViewRaw: copied ${formatted.length} bytes of ${kind} JSON to clipboard.`);
                return { cancel: true };
            },
        },
    ],
});
