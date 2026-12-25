import { ChannelStore, RelationshipStore, UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import definePlugin from "@utils/types";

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
    return ChannelStore.getChannels()
        .filter(channel => channel.type === 3 && recipientIds(channel).includes(userId))
        .sort((a, b) => {
            const bi = snowflakeOrder(b.last_message_id ?? b.id);
            const ai = snowflakeOrder(a.last_message_id ?? a.id);
            return bi > ai ? 1 : bi < ai ? -1 : 0;
        });
}

function getGroupDMName(channel: Record<string, any>): string {
    if (channel.name) return channel.name;
    const rawRecipients: Record<string, any>[] = Array.isArray(channel.recipients) ? channel.recipients : [];
    return recipientIds(channel)
        .map(id => {
            const user = UserStore.getUser(id) ?? rawRecipients.find(r => typeof r === "object" && String(r?.id) === id);
            return RelationshipStore.getRelationship(id)?.nickname || user?.global_name || user?.globalName || user?.username || id;
        })
        .join(", ");
}

function groupCountLabel(count: number) {
    return `${count || "No"} Mutual Group${count === 1 ? "" : "s"}`;
}

function groupIcon(channel: Record<string, any>) {
    return channel.icon ? `https://cdn.discordapp.com/channel-icons/${channel.id}/${channel.icon}.png?size=64` : undefined;
}

function groupRows(groups: Record<string, any>[]): Equicord.UiNode[] {
    return groups.map(channel => {
        const name = getGroupDMName(channel);
        return {
            type: "row", align: "center", action: channel.id, hover: true, gap: 10, padding: 6,
            children: [
                { type: "avatar", size: 32, name, src: groupIcon(channel) },
                { type: "stack", gap: 2, children: [
                    { type: "text", text: name, weight: 600 },
                    { type: "text", text: `${recipientIds(channel).length + 1} Members`, size: 12, color: "muted" },
                ] },
            ],
        };
    });
}

let groupsModal: Equicord.CustomModalHandle | undefined;

definePlugin({
    name: "MutualGroupDMs",
    description: "Shows mutual group dms in profiles",
    tags: ["Friends", "Appearance"],
    authors: [Devs.amia],
    isVencord: true,

    renderProfileTab: {
        label: "Mutual Groups",
        render({ user }) {
            if (user.bot || user.id === UserStore.getCurrentUser()?.id) return null;
            const groups = findMutualGroupDMs(user.id);
            const rows = groupRows(groups.length > 64 ? groups.slice(0, 63) : groups);
            if (!rows.length) rows.push({ type: "text", text: "You don't have any group chats in common.", color: "muted" });
            if (groups.length > rows.length) rows.push({ type: "button", id: "all", label: "View All Groups", action: "all" });
            return { label: groupCountLabel(groups.length), content: rows };
        },
    },

    renderProfileCollection: {
        render({ user }) {
            if (user.bot || user.id === UserStore.getCurrentUser()?.id) return null;
            const groups = findMutualGroupDMs(user.id);
            const count = groups.length;
            return {
                type: "profile_collection",
                label: groupCountLabel(count),
                count, action: user.id,
                previews: groups.slice(0, count === 4 ? 4 : 3).map(channel => ({
                    src: groupIcon(channel),
                    text: getGroupDMName(channel).split(/\s+/).slice(0, 2).map(word => Array.from(word)[0]).join("").toUpperCase(),
                })),
            };
        },
    },

    gateway: {
        "equicord:extension-click"({ slot, owner, action, userId: profileId }: Equicord.UiClickEvent) {
            if (owner !== "MutualGroupDMs" || !action || (slot !== "profile_collection" && slot !== "profile_tab")) return;
            const userId = slot === "profile_tab" ? profileId : action;
            if (!userId) return;
            if (slot === "profile_tab" && action !== "all") {
                const channel = ChannelStore.getChannel(action);
                if (channel?.type === 3 && recipientIds(channel).includes(userId)) openChannel?.(action);
                return;
            }
            const groups = findMutualGroupDMs(userId);
            groupsModal?.close();
            const modal = groupsModal = openModal({
                title: "Mutual Groups",
                body: groups.length ? {
                    type: "scroll", height: Math.min(groups.length * 54, 378), gap: 4,
                    children: groupRows(groups),
                } : { type: "text", text: "You don't have any group chats in common.", color: "muted" },
                onAction(channelId) {
                    const channel = ChannelStore.getChannel(channelId);
                    if (groupsModal !== modal || channel?.type !== 3 || !recipientIds(channel).includes(userId)) return;
                    modal.close();
                    openChannel?.(channelId);
                },
                onClose() { if (groupsModal === modal) groupsModal = undefined; },
            });
        },
    },

    stop() {
        groupsModal?.close();
        groupsModal = undefined;
    },
});
