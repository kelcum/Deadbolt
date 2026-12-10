const { definePlugin, ui, stores, messages, native } = equicord;

const cleanups: (() => void)[] = [];

function recipientIds(channel: Record<string, any>): string[] {
    if (Array.isArray(channel.recipient_ids)) return channel.recipient_ids.map(String);
    return Array.isArray(channel.recipients)
        ? channel.recipients
            .map(r => (typeof r === "string" ? r : r?.id))
            .filter(Boolean)
            .map(String)
        : [];
}

function snowflakeOrder(value: unknown): bigint {
    try {
        return BigInt(String(value ?? "0"));
    } catch {
        return 0n;
    }
}

function findMutualGroupDMs(userId: string): Record<string, any>[] {
    return stores.channels()
        .filter(channel => channel.type === 3 && recipientIds(channel).includes(userId))
        .sort((a, b) => {
            const bi = snowflakeOrder(b.last_message_id ?? b.id);
            const ai = snowflakeOrder(a.last_message_id ?? a.id);
            return bi > ai ? 1 : bi < ai ? -1 : 0;
        });
}

function formatGroupDMLines(gdms: Record<string, any>[]): string[] {
    const meId = stores.me()?.id ? String(stores.me()!.id) : "";
    return gdms.map(channel => {
        const ids = recipientIds(channel);
        const rawRecipients: Record<string, any>[] = Array.isArray(channel.recipients) ? channel.recipients : [];
        const names = ids
            .filter(id => id !== meId)
            .map(id => {
                const user = stores.user(id) ?? rawRecipients.find(r => typeof r === "object" && String(r?.id) === id);
                return stores.relationship(id)?.nickname || user?.global_name || user?.globalName || user?.username || id;
            });
        const totalMembers = new Set([...ids, ...(meId ? [meId] : [])]).size;
        return `${channel.name || names.join(", ")} · ${totalMembers} Members`;
    });
}

function showMutualGroups(event: Equicord.UiClickEvent): void {
    const userId = event.userId
        || (event.channelId && event.messageId
            ? String(stores.message(event.channelId, event.messageId)?.author?.id ?? "")
            : "");
    if (!userId) {
        native.showToast?.("MutualGroupDMs: no user selected.", "warning");
        return;
    }
    const user = stores.user(userId);
    if (user?.bot || userId === String(stores.me()?.id ?? "")) {
        native.showToast?.("Mutual Group DMs are not available for bots or your own profile.", "info");
        return;
    }
    const label = String(user?.global_name || user?.globalName || user?.username || userId);
    const gdms = findMutualGroupDMs(userId);
    if (!gdms.length) {
        native.showToast?.(`You don't have any group chats in common with ${label}.`, "info");
        return;
    }
    const lines = formatGroupDMLines(gdms);
    ui.modals.confirm({
        title: `${gdms.length} Mutual Group${gdms.length !== 1 ? "s" : ""} with ${label}`,
        body: lines.join("\n"),
        confirmText: "Open Most Recent Group",
        onConfirm() {
            native.openExternal?.(`discord://-/channels/@me/${gdms[0].id}`);
        },
    });
}

definePlugin({
    name: "MutualGroupDMs",
    description: "Shows mutual group dms in profiles",
    tags: ["Friends", "Appearance"],
    authors: [{ name: "amia", id: "142007603549962240" }],

    start() {
        cleanups.push(
            ui.profileSections.add("mutual-group-dms", {
                icon: "icons/Friends.svg",
                label: "Mutual Group DMs",
                tooltip: "View shared group conversations",
                color: "default",
                onClick: showMutualGroups,
            }),
            ui.contextMenus.add("user-context", {
                id: "vc-mutual-group-dms",
                icon: "icons/Friends.svg",
                label: "Mutual Group DMs",
                onClick: showMutualGroups,
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "mutualgdms",
            description: "List cached Group DMs shared with a user",
            usage: "/mutualgdms <userId>",
            execute(ctx) {
                const userId = ctx.args[0]?.replace(/\D/g, "") || "";
                if (!userId) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /mutualgdms <userId>");
                    return { cancel: true };
                }
                const lines = formatGroupDMLines(findMutualGroupDMs(userId));
                messages.sendBotMessage(
                    ctx.channelId,
                    lines.length
                        ? `Mutual Group DMs with ${userId} (${lines.length}):\n${lines.join("\n")}`
                        : `You don't have any group chats in common with ${userId}.`,
                );
                return { cancel: true };
            },
        },
    ],
});
