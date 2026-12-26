import { ChannelStore, RelationshipStore, SelectedChannelStore, UserStore } from "@api/Stores";

interface Typist {
    id: string;
    name: string;
    avatar?: string | null;
    memberAvatar?: string | null;
    roles: string[];
    timer: ReturnType<typeof setTimeout>;
}

export function trackTyping(refresh: () => void) {
    const channels = new Map<string, Map<string, Typist>>();
    let current: string | undefined;

    function remove(channelId: string, userId?: string) {
        const users = channels.get(channelId);
        if (!users) return;
        if (userId) {
            const user = users.get(userId);
            if (!user) return;
            clearTimeout(user.timer);
            users.delete(userId);
        } else {
            for (const user of users.values()) clearTimeout(user.timer);
            users.clear();
        }
        if (!users.size) channels.delete(channelId);
        refresh();
    }

    function clear() {
        for (const users of channels.values()) {
            for (const user of users.values()) clearTimeout(user.timer);
        }
        channels.clear();
        current = undefined;
        refresh();
    }

    return {
        channels, clear,
        get current() { return current ?? SelectedChannelStore.getChannelId(); },
        gateway: {
            READY: clear,
            "equicord:channel-select"({ channelId }: { channelId: string; }) {
                current = channelId;
                refresh();
            },
            TYPING_START({ channel_id, user_id, member }: Record<string, any>) {
                if (!channel_id || !user_id || !ChannelStore.getChannel(channel_id)) return;
                const user = member?.user ?? UserStore.getUser(user_id);
                const users = channels.get(channel_id) ?? new Map<string, Typist>();
                const prior = users.get(user_id);
                if (prior) clearTimeout(prior.timer);
                users.set(user_id, {
                    id: user_id,
                    name: member?.nick || RelationshipStore.getRelationship(user_id)?.nickname || user?.global_name || user?.username || prior?.name || "Someone",
                    avatar: user?.avatar ?? prior?.avatar ?? null,
                    memberAvatar: member?.avatar ?? prior?.memberAvatar ?? null,
                    roles: member?.roles ?? prior?.roles ?? [],
                    timer: setTimeout(() => remove(channel_id, user_id), 10000),
                });
                channels.set(channel_id, users);
                refresh();
            },
            MESSAGE_CREATE({ channel_id, author }: Record<string, any>) {
                if (author?.id) remove(channel_id, author.id);
            },
            CHANNEL_DELETE({ id }: Record<string, any>) { remove(id); },
            THREAD_DELETE({ id }: Record<string, any>) { remove(id); },
            RELATIONSHIP_ADD: refresh,
            RELATIONSHIP_REMOVE: refresh,
            USER_GUILD_SETTINGS_UPDATE: refresh,
        },
    };
}
