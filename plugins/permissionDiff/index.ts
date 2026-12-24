import { ChannelStore, GuildStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin from "@utils/types";

interface Overwrite {
    id: string;
    type: number;
    allow: string;
    deny: string;
}

const THREADS = [10, 11, 12];
const PERMISSIONS: [number, string][] = [[0, "CREATE_INSTANT_INVITE"], [1, "KICK_MEMBERS"], [2, "BAN_MEMBERS"], [3, "ADMINISTRATOR"], [4, "MANAGE_CHANNELS"], [5, "MANAGE_GUILD"], [6, "ADD_REACTIONS"], [7, "VIEW_AUDIT_LOG"], [8, "PRIORITY_SPEAKER"], [9, "STREAM"], [10, "VIEW_CHANNEL"], [11, "SEND_MESSAGES"], [12, "SEND_TTS_MESSAGES"], [13, "MANAGE_MESSAGES"], [14, "EMBED_LINKS"], [15, "ATTACH_FILES"], [16, "READ_MESSAGE_HISTORY"], [17, "MENTION_EVERYONE"], [18, "USE_EXTERNAL_EMOJIS"], [19, "VIEW_GUILD_ANALYTICS"], [20, "CONNECT"], [21, "SPEAK"], [22, "MUTE_MEMBERS"], [23, "DEAFEN_MEMBERS"], [24, "MOVE_MEMBERS"], [25, "USE_VAD"], [26, "CHANGE_NICKNAME"], [27, "MANAGE_NICKNAMES"], [28, "MANAGE_ROLES"], [29, "MANAGE_WEBHOOKS"], [30, "MANAGE_GUILD_EXPRESSIONS"], [31, "USE_APPLICATION_COMMANDS"], [32, "REQUEST_TO_SPEAK"], [33, "MANAGE_EVENTS"], [34, "MANAGE_THREADS"], [35, "CREATE_PUBLIC_THREADS"], [36, "CREATE_PRIVATE_THREADS"], [37, "USE_EXTERNAL_STICKERS"], [38, "SEND_MESSAGES_IN_THREADS"], [39, "USE_EMBEDDED_ACTIVITIES"], [40, "MODERATE_MEMBERS"], [41, "VIEW_CREATOR_MONETIZATION_ANALYTICS"], [42, "USE_SOUNDBOARD"], [43, "CREATE_GUILD_EXPRESSIONS"], [44, "CREATE_EVENTS"], [45, "USE_EXTERNAL_SOUNDS"], [46, "SEND_VOICE_MESSAGES"], [48, "SET_VOICE_CHANNEL_STATUS"], [49, "SEND_POLLS"], [50, "USE_EXTERNAL_APPS"], [51, "PIN_MESSAGES"], [52, "BYPASS_SLOWMODE"]];
const LABELS = { allow: "Allowed", deny: "Denied", neutral: "Default" };
const COLORS = { allow: "positive", deny: "danger", neutral: "muted" };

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
        const changes = PERMISSIONS.flatMap(([position, name]) => {
            const bit = 1n << BigInt(position);
            const mine = stateOf(a, bit);
            const theirs = stateOf(b, bit);
            return mine === theirs ? [] : [{ name: title(name), mine, theirs }];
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
                        ...changes.map(({ name, mine, theirs }): Equicord.UiNode => ({
                            type: "row",
                            gap: 4,
                            wrap: true,
                            children: [
                                { type: "text", text: name, size: 14, flexGrow: 1 },
                                { type: "text", text: `${LABELS[mine]} here,`, size: 14, color: COLORS[mine] },
                                { type: "text", text: `${LABELS[theirs]} in category`, size: 14, color: COLORS[theirs] },
                            ],
                        })),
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
