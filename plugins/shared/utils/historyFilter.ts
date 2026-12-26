import { updateMessage } from "@api/MessageUpdater";
import { MessageStore, SelectedChannelStore } from "@api/Stores";

type Reason = "__equicordKeywordHidden" | "__equicordBlockedHidden" | "__equicordLocalHidden";

// Each plugin owns only its own visibility flag. Never overwrite message content or manual hides.
export function historyFilter(reason: Reason, matches: (message: Record<string, any>) => boolean, collapse?: () => boolean) {
    let active = false;
    const hidden = new Map<string, string>();

    function patch(hide: boolean) {
        if (!collapse) return { [reason]: hide };
        const collapsed = hide && collapse();
        return { [reason]: hide && !collapsed, __equicordKeywordCollapsed: collapsed };
    }

    function apply(channelId: string, message: Record<string, any>, reapply = false) {
        const id = message.id;
        if (typeof id !== "string" || !id) return;
        const hide = matches(message);
        // updateMessage emits MESSAGE_UPDATE. Only history scans can reapply an existing hide.
        if (hide === hidden.has(id) && !(hide && reapply)) return;
        // Native row overrides can be evicted independently. Reapply when a page returns.
        if (hide && !hidden.has(id) && hidden.size >= 4096) {
            const oldest = hidden.keys().next().value;
            if (oldest) {
                updateMessage(hidden.get(oldest)!, oldest, patch(false));
                hidden.delete(oldest);
            }
        }
        updateMessage(channelId, id, patch(hide));
        if (hide) hidden.set(id, channelId);
        else hidden.delete(id);
    }

    function scan(channelId = SelectedChannelStore.getChannelId()) {
        if (!active || !channelId) return;
        for (const message of MessageStore.getMessages(channelId, 256)) apply(channelId, message, true);
    }

    function clear() {
        for (const [id, channelId] of hidden) updateMessage(channelId, id, patch(false));
        hidden.clear();
    }

    function refresh() {
        if (!active) return;
        const selected = SelectedChannelStore.getChannelId();
        for (const [id, channelId] of hidden) {
            if (channelId === selected) continue;
            const message = MessageStore.getMessage(channelId, id);
            if (message) apply(channelId, message);
        }
        scan(selected);
    }

    return {
        scan, clear, refresh, apply,
        start() {
            active = true;
            scan();
        },
        stop() {
            active = false;
            clear();
        },
        events: {
            "equicord:messages-loaded"({ channelId }: { channelId: string }) {
                scan(channelId);
            },
            MESSAGE_UPDATE({ id, channel_id }: { id: string; channel_id: string }) {
                if (!hidden.has(id)) return;
                const message = MessageStore.getMessage(channel_id, id);
                if (message) apply(channel_id, message);
            },
        },
    };
}
