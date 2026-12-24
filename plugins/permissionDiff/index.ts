import { ChannelStore, GuildStore, UserStore } from "@api/Stores";
import { DeadboltDevs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin from "@utils/types";

interface Overwrite {
    id: string;
    type: number;
    allow: string;
    deny: string;
}

const THREADS = [10, 11, 12];
const LABELS = { allow: "Allowed", deny: "Denied", neutral: "Default" };

function stateOf(overwrite: Overwrite | undefined, bit: bigint): keyof typeof LABELS {
    if (!overwrite) return "neutral";
    if (BigInt(overwrite.allow) & bit) return "allow";
    return BigInt(overwrite.deny) & bit ? "deny" : "neutral";
}

const title = (name: string) => name.toLowerCase().split("_").map(word => word[0].toUpperCase() + word.slice(1)).join(" ");

function targetName(guildId: string, { id, type }: Overwrite) {
    if (type === 1) return `@${UserStore.getUser(id)?.username ?? id}`;
    if (id === guildId) return "@everyone";
    return `@${GuildStore.getGuild(guildId)?.roles?.find((role: { id: string; }) => role.id === id)?.name ?? id}`;
}

function diff(channel: Record<string, any>, parent: Record<string, any>) {
    const here: Overwrite[] = channel.permission_overwrites ?? [];
    const there: Overwrite[] = parent.permission_overwrites ?? [];
    const targets = new Map([...there, ...here].map(overwrite => [overwrite.id, overwrite]));
    return [...targets.values()].flatMap(target => {
        const a = here.find(o => o.id === target.id);
        const b = there.find(o => o.id === target.id);
        const changes = Object.entries(PermissionsBits).flatMap(([name, bit]) => {
            const mine = stateOf(a, bit);
            const theirs = stateOf(b, bit);
            return mine === theirs ? [] : [`${title(name)}: ${LABELS[mine]} here, ${LABELS[theirs]} in category`];
        });
        return changes.length ? [{ label: targetName(channel.guild_id, target), changes }] : [];
    });
}

function openDiff(channel: Record<string, any>, parent: Record<string, any>) {
    const targets = diff(channel, parent);
    const modal = openModal({
        title: `#${channel.name} compared with ${parent.name}`,
        size: "md",
        body: targets.length
            ? {
                type: "scroll",
                maxHeight: 420,
                gap: 12,
                children: targets.map(({ label, changes }) => ({
                    type: "stack",
                    gap: 4,
                    children: [
                        { type: "text", text: label, weight: 600 },
                        ...changes.map(text => ({ type: "text" as const, text, size: 14 })),
                    ],
                })),
            }
            : { type: "text", text: "This channel has the same permissions as its category." },
        footer: [{ label: "Close", action: "close", variant: "primary" }],
        onAction: () => { modal.close(); },
    });
}

definePlugin({
    name: "PermissionDiff",
    description: "Right click a channel to see exactly which permissions differ from its category.",
    tags: ["Servers", "Utility"],
    authors: [DeadboltDevs.K3],

    contextMenus: {
        "channel-context"(children, { channelId }) {
            const channel = channelId ? ChannelStore.getChannel(channelId) : undefined;
            const parent = channel?.parent_id ? ChannelStore.getChannel(channel.parent_id) : undefined;
            if (!channel || !parent || THREADS.includes(channel.type)) return;
            children.push({ id: "vc-permissiondiff", label: "Compare Permissions With Category", onClick: () => openDiff(channel, parent) });
        },
    },
});
