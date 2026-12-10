const { OptionType, definePlugin, definePluginSettings, native, stores, ui, messages } = equicord;

const ACTIVE_CALL_BTN_ID = "vc-ignore-calls-active";

const settings = definePluginSettings({
    permanentlyIgnoredUsers: {
        type: OptionType.STRING,
        description: "User or DM channel IDs (comma + space) who should be permanently ignored",
        default: "",
    },
});

type Call = { channel_id: string; ringing?: string[]; ongoing_rings?: string[]; };
const temporary = new Set<string>();
const removers: (() => void)[] = [];
let removeCallButton: (() => void) | null = null;
let activeRingingChannelId: string | null = null;
let self: string | undefined;

function permanent(): Set<string> {
    return new Set(settings.store.permanentlyIgnoredUsers.split(",").map(id => id.trim()).filter(Boolean));
}

function isChannelIgnored(channelId: string): boolean {
    const perm = permanent();
    if (temporary.has(channelId) || perm.has(channelId)) return true;

    const ch = stores.channel(channelId);
    if (ch?.type === 1) {
        const recipientIds: string[] = [];
        if (Array.isArray(ch.recipient_ids)) {
            for (const id of ch.recipient_ids) recipientIds.push(String(id));
        }
        if (Array.isArray(ch.recipients)) {
            for (const u of ch.recipients) {
                if (u?.id) recipientIds.push(String(u.id));
            }
        }
        for (const uid of recipientIds) {
            if (temporary.has(uid) || perm.has(uid)) return true;
        }
    }
    return false;
}

function clearActiveCallButton() {
    removeCallButton?.();
    removeCallButton = null;
    activeRingingChannelId = null;
}

function showActiveCallButton(channelId: string) {
    if (activeRingingChannelId === channelId && removeCallButton) return;
    clearActiveCallButton();
    activeRingingChannelId = channelId;
    removeCallButton = ui.headerBar.add(ACTIVE_CALL_BTN_ID, {
        icon: "icons/HeadphonesSlash.svg",
        tooltip: "Ignore Incoming Call",
        color: "danger",
        onClick() {
            temporary.add(channelId);
            clearActiveCallButton();
            native.showToast?.("Ignored incoming call for this channel until restart.", "info");
        },
    });
}

function intercept(call: Call) {
    const selfId = self || (stores.me()?.id ? String(stores.me()?.id) : undefined);
    const id = call?.channel_id ? String(call.channel_id) : "";
    if (!selfId || !id) return;

    const inRinging = Array.isArray(call.ringing) && call.ringing.includes(selfId);
    const inOngoing = Array.isArray(call.ongoing_rings) && call.ongoing_rings.includes(selfId);
    if (!inRinging && !inOngoing) return;
    if (!isChannelIgnored(id)) return;

    return {
        ...call,
        ...(Array.isArray(call.ringing) ? { ringing: call.ringing.filter(uid => uid !== selfId) } : {}),
        ...(Array.isArray(call.ongoing_rings) ? { ongoing_rings: call.ongoing_rings.filter(uid => uid !== selfId) } : {}),
    };
}

function isUserDmChannel(channel: Record<string, any> | undefined, userId: string): boolean {
    return Boolean(
        channel?.type === 1 && (
            channel.recipient_ids?.includes(userId)
            || channel.recipients?.some((user: { id: string; }) => String(user.id) === userId)
        ),
    );
}

function dmChannelOrUser(event: Equicord.UiClickEvent, navId?: "user-context" | "gdm-context"): string | undefined {
    const isUserContext = navId === "user-context" || event.target === "user-context";
    if (isUserContext) {
        if (!event.userId) return undefined;
        if (event.channelId) {
            const channel = stores.channel(event.channelId);
            if (isUserDmChannel(channel, event.userId)) return event.channelId;
        }
        const direct = stores.channels().find(channel => isUserDmChannel(channel, event.userId!));
        if (direct?.id) return String(direct.id);
        return String(event.userId);
    }
    if (event.channelId) {
        const channel = stores.channel(event.channelId);
        if (channel?.type === 1 || channel?.type === 3) return event.channelId;
    }
    if (event.userId) {
        const direct = stores.channels().find(channel => isUserDmChannel(channel, event.userId!));
        if (direct?.id) return String(direct.id);
        return String(event.userId);
    }
    return undefined;
}

definePlugin({
    name: "IgnoreCalls",
    description: "Allows you to ignore calls from specific users or dm groups.",
    authors: [
        { name: "TheArmagan", id: "707309693449535599" },
        { name: "thororen", id: "848339671629299742" },
    ],
    tags: ["Voice"],
    settings,

    start() {
        const me = stores.me();
        if (me?.id) self = String(me.id);
        for (const navId of ["user-context", "gdm-context"] as const) {
            for (const item of [
                { duration: "temporary" as const, id: "vc-ignore-calls-temp", label: "Temporarily Ignore Calls" },
                { duration: "permanent" as const, id: "vc-ignore-calls-perm", label: "Permanently Ignore Calls" },
            ]) {
                removers.push(ui.contextMenus.add(navId, {
                    id: item.id,
                    label: item.label,
                    icon: "icons/HeadphonesSlash.svg",
                    onClick(event) {
                        const id = dmChannelOrUser(event, navId);
                        if (!id) {
                            native.showToast?.("No DM or group DM channel found.", "warning");
                            return;
                        }
                        const list = item.duration === "permanent" ? permanent() : temporary;
                        const ignored = !list.delete(id);
                        if (ignored) list.add(id);
                        if (item.duration === "permanent") {
                            settings.store.permanentlyIgnoredUsers = [...list].join(", ");
                        }
                        if (ignored && activeRingingChannelId === id) {
                            clearActiveCallButton();
                        }
                        native.showToast?.(
                            ignored
                                ? `${item.duration === "permanent" ? "Permanently" : "Temporarily"} ignoring calls for this channel.`
                                : "Stopped ignoring calls for this channel.",
                            "info",
                        );
                    },
                }));
            }
        }
    },

    stop() {
        clearActiveCallButton();
        for (const remove of removers.splice(0)) remove();
        temporary.clear();
        self = undefined;
    },

    gateway: {
        READY(data: { user?: { id?: string; }; }) {
            if (data?.user?.id) self = String(data.user.id);
            clearActiveCallButton();
        },
        CALL_CREATE(call: Call) {
            const selfId = self || (stores.me()?.id ? String(stores.me()?.id) : undefined);
            const id = call?.channel_id ? String(call.channel_id) : "";
            if (selfId && id && Array.isArray(call.ringing) && call.ringing.includes(selfId) && !isChannelIgnored(id)) {
                showActiveCallButton(id);
            }
        },
        CALL_UPDATE(call: Call) {
            const selfId = self || (stores.me()?.id ? String(stores.me()?.id) : undefined);
            const id = call?.channel_id ? String(call.channel_id) : "";
            if (!id) return;
            const ringingMe = Boolean(selfId && Array.isArray(call.ringing) && call.ringing.includes(selfId));
            if (ringingMe && !isChannelIgnored(id)) {
                showActiveCallButton(id);
            } else if (activeRingingChannelId === id) {
                clearActiveCallButton();
            }
        },
        CALL_DELETE(call: { channel_id?: string; }) {
            const id = call?.channel_id ? String(call.channel_id) : "";
            if (id && activeRingingChannelId === id) clearActiveCallButton();
        },
    },

    gatewayBefore: {
        CALL_CREATE: intercept,
        CALL_UPDATE: intercept,
    },

    commands: [
        {
            name: "ignorecalls",
            description: "Manage temporarily or permanently ignored call channels/users",
            usage: "/ignorecalls [temp|perm|list|clear] [channelOrUserId]",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").trim().toLowerCase();
                if (sub === "list") {
                    const perm = [...permanent()];
                    const temp = [...temporary];
                    messages.sendBotMessage(
                        ctx.channelId,
                        `IgnoreCalls — permanent (${perm.length}): ${perm.join(", ") || "none"} | temporary (${temp.length}): ${temp.join(", ") || "none"}`,
                    );
                    return { cancel: true };
                }
                if (sub === "clear") {
                    temporary.clear();
                    messages.sendBotMessage(ctx.channelId, "Cleared all temporarily ignored call channels.");
                    return { cancel: true };
                }
                if (sub === "temp" || sub === "perm") {
                    const target = (ctx.args[1] || ctx.channelId).trim().replace(/\D/g, "");
                    if (!target) {
                        messages.sendBotMessage(ctx.channelId, `Usage: /ignorecalls ${sub} <channelOrUserId>`);
                        return { cancel: true };
                    }
                    const list = sub === "perm" ? permanent() : temporary;
                    const ignored = !list.delete(target);
                    if (ignored) list.add(target);
                    if (sub === "perm") settings.store.permanentlyIgnoredUsers = [...list].join(", ");
                    messages.sendBotMessage(
                        ctx.channelId,
                        ignored
                            ? `${sub === "perm" ? "Permanently" : "Temporarily"} ignoring calls for ${target}.`
                            : `Stopped ignoring calls for ${target}.`,
                    );
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, "Usage: /ignorecalls [temp|perm|list|clear] [channelOrUserId]");
                return { cancel: true };
            },
        },
    ],
});
