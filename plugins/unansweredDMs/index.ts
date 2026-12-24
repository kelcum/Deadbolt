import * as DataStore from "@api/DataStore";
import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, MessageStore, RelationshipStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import { fromNow } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

import { timestampFromSnowflake } from "../shared/snowflake";

const STORE_KEY = "UnansweredDMs_pending";
const DM = 1;
const GROUP_DM = 3;
const BLOCKED = 2;

interface Waiting {
    messageId: string;
    authorId: string;
    dismissed?: true;
}

const settings = definePluginSettings({
    includeGroups: {
        type: OptionType.BOOLEAN,
        description: "Also list group DMs where someone else spoke last.",
        default: false,
    },
    includeMuted: {
        type: OptionType.BOOLEAN,
        description: "Also list DMs you have muted.",
        default: false,
    },
    remindAfterHours: {
        type: OptionType.SLIDER,
        description: "Send a reminder once a DM has waited this many hours for your reply. 0 turns reminders off.",
        markers: [0, 1, 4, 12, 24, 48],
        default: 0,
    },
});

let pending: Record<string, Waiting> = {};
let reminderTimer: ReturnType<typeof setInterval> | undefined;
let modal: Equicord.CustomModalHandle | undefined;
const reminded = new Set<string>();
let muted = new Map<string, number>();

function readMutes(entry: Record<string, any>) {
    if (entry.guild_id) return;
    const overrides: Record<string, any>[] = Object.values(entry.channel_overrides ?? {});
    muted = new Map(overrides.filter(o => o.muted).map(o => [o.channel_id, Date.parse(o.mute_config?.end_time) || Infinity]));
    modal?.update({ body: buildBody() });
}

function save() {
    DataStore.set(STORE_KEY, pending);
    modal?.update({ body: buildBody() });
}

function forget(channelId: string) {
    if (!pending[channelId]) return;
    delete pending[channelId];
    reminded.delete(channelId);
    save();
}

function record(channelId: string, { id, type, author }: Record<string, any>) {
    if (!author) return;
    if (author.id === UserStore.getCurrentUser()?.id) {
        forget(channelId);
        return;
    }
    if (author.bot || (type !== 0 && type !== 19) || pending[channelId]?.messageId === id) return;
    pending[channelId] = { messageId: id, authorId: author.id };
    save();
}

function counts(channelId: string, authorId: string) {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel || channel.is_message_request || channel.is_spam || (!settings.store.includeMuted && (muted.get(channelId) ?? 0) > Date.now())) return false;
    if (channel.type === GROUP_DM) return settings.store.includeGroups;
    return channel.type === DM && RelationshipStore.getRelationship(authorId)?.type !== BLOCKED;
}

function visible() {
    return Object.entries(pending)
        .filter(([channelId, waiting]) => !waiting.dismissed && counts(channelId, waiting.authorId))
        .sort(([, a], [, b]) => timestampFromSnowflake(a.messageId) - timestampFromSnowflake(b.messageId));
}

function nameOf(channelId: string, authorId: string) {
    const channel = ChannelStore.getChannel(channelId);
    const user = UserStore.getUser(authorId);
    const author = user?.global_name ?? user?.username ?? "Someone";
    return channel?.type === GROUP_DM ? `${author} in ${channel.name || "a group DM"}` : author;
}

function buildBody(): Equicord.UiNode {
    const rows = visible();
    const intro: Equicord.UiNode = { type: "text", text: "DMs where the other person spoke last and you haven't replied yet, oldest first. Replying removes them, and dismissed ones come back if they message again.", size: 12, color: "muted" };
    const list: Equicord.UiNode = !rows.length ? { type: "text", text: "You're all caught up. DMs show up here when someone messages you and you haven't replied." } : {
        type: "scroll",
        maxHeight: 420,
        gap: 12,
        children: rows.map(([channelId, { authorId, messageId }]) => {
            const text = MessageStore.getMessage(channelId, messageId)?.content;
            return {
                type: "row",
                gap: 12,
                align: "center",
                children: [
                    { type: "avatar", userId: authorId, size: 32 },
                    {
                        type: "stack",
                        gap: 4,
                        flexGrow: 1,
                        children: [
                            { type: "text", text: `${nameOf(channelId, authorId)}, ${fromNow(timestampFromSnowflake(messageId))}`, weight: 600 },
                            ...(text ? [{ type: "text" as const, text: text.length > 200 ? `${text.slice(0, 200)}…` : text, size: 14 }] : []),
                        ],
                    },
                    { type: "button", id: `unanswered-open-${channelId}`, label: "Open", action: `open:${channelId}` },
                    { type: "button", id: `unanswered-dismiss-${channelId}`, label: "Dismiss", action: `dismiss:${channelId}` },
                ],
            };
        }),
    };
    return { type: "stack", gap: 12, children: [intro, list] };
}

function openPending() {
    modal?.close();
    modal = openModal({
        title: "Unanswered DMs",
        size: "md",
        body: buildBody(),
        footer: [
            { label: "Dismiss all", action: "dismiss", variant: "secondary" },
            { label: "Close", action: "close", variant: "primary" },
        ],
        onAction(action) {
            const [kind, channelId] = action.split(":");
            if (kind === "dismiss") {
                for (const id of channelId ? [channelId] : visible().map(([key]) => key)) pending[id].dismissed = true;
                save();
                return;
            }
            modal?.close();
            if (kind === "open") openChannel?.(channelId, null, pending[channelId]?.messageId);
        },
        onClose() {
            modal = undefined;
        },
    });
}

function remind() {
    const hours = settings.store.remindAfterHours;
    if (!hours) return;
    const cutoff = Date.now() - hours * 3_600_000;
    for (const [channelId, { authorId, messageId }] of visible()) {
        const at = timestampFromSnowflake(messageId);
        if (reminded.has(channelId) || at > cutoff) continue;
        reminded.add(channelId);
        showNotification({
            title: "Still waiting on your reply",
            body: `${nameOf(channelId, authorId)} messaged you ${fromNow(at)}.`,
            onClick: () => { openChannel?.(channelId, null, messageId); },
        });
    }
}

definePlugin({
    name: "UnansweredDMs",
    description: "Keeps track of DMs where someone is still waiting on your reply, with an optional reminder.",
    tags: ["Chat", "Friends", "Utility"],
    authors: [DeadboltDevs.K3],
    settings,

    headerBarButton: {
        icon: "icons/Chat.svg",
        render() {
            const count = visible().length;
            return { icon: "icons/Chat.svg", label: "Unanswered DMs", tooltip: count ? `Unanswered DMs (${count})` : "Unanswered DMs", active: count > 0, onClick: openPending };
        },
    },

    gateway: {
        READY({ user_guild_settings }: Record<string, any>) {
            muted.clear();
            for (const entry of user_guild_settings?.entries ?? user_guild_settings ?? []) readMutes(entry);
        },
        USER_GUILD_SETTINGS_UPDATE: readMutes,
        MESSAGE_CREATE(message: Record<string, any>) {
            if (!message.guild_id && [DM, GROUP_DM].includes(ChannelStore.getChannel(message.channel_id)?.type)) record(message.channel_id, message);
        },
        MESSAGE_DELETE({ channel_id, id }: { channel_id: string; id: string; }) {
            if (pending[channel_id]?.messageId === id) forget(channel_id);
        },
        "equicord:messages-loaded"({ channelId }: { channelId: string; }) {
            const channel = ChannelStore.getChannel(channelId);
            if (!channel || ![DM, GROUP_DM].includes(channel.type)) return;
            const newest = MessageStore.getMessage(channelId, channel.last_message_id);
            if (newest) record(channelId, newest);
        },
        CHANNEL_DELETE({ id }: { id: string; }) {
            forget(id);
        },
    },

    async start() {
        pending = { ...await DataStore.get<typeof pending>(STORE_KEY), ...pending };
        reminderTimer = setInterval(remind, 60_000);
    },

    stop() {
        clearInterval(reminderTimer);
        modal?.close();
        reminded.clear();
        muted.clear();
        pending = {};
    },
});
