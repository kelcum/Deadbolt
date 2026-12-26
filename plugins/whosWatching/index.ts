import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { addUserAreaButton, updateUserAreaButton } from "@api/UserArea";
import { Devs, EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    showPanel: {
        description: "Show the spectator count in the user area alongside the viewer list shortcut.",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: refresh,
    },
});

interface Stream {
    stream_key: string;
    viewer_ids?: string[];
}

const button = "stream-viewers";
let removeButton: (() => void) | undefined;
let panel: Equicord.CustomModalHandle | undefined;
let streamKey = "";
let viewers: string[] = [];

function nameOf(id: string) {
    const user = UserStore.getUser(id);
    return user?.global_name || user?.username || id;
}

function render(): Equicord.UiNode {
    if (!viewers.length) return { type: "text", text: "No spectators", color: "muted" };
    return {
        type: "scroll", id: button, maxHeight: 360, gap: 6,
        children: viewers.map(id => {
            const name = nameOf(id);
            return {
                type: "row", gap: 8, children: [
                    { type: "avatar", userId: id, name, size: 28 },
                    { type: "user_mention", userId: id, name },
                ],
            };
        }),
    };
}

function openViewers() {
    if (panel || !streamKey) return;
    const modal = openModal({
        title: "Stream Spectators",
        body: render(),
        onClose() {
            if (panel === modal) panel = undefined;
        },
    });
    if (modal.native) panel = modal;
}

function refresh() {
    if (!streamKey) return;
    const names = viewers.slice(0, 8).map(nameOf).join(", ");
    const extra = viewers.length > 8 ? " +" + (viewers.length - 8) : "";
    const meta = {
        label: String(viewers.length), showLabel: settings.store.showPanel,
        icon: "icons/Eye.svg", tooltip: names ? "Watching: " + names + extra : "No spectators",
        onClick: openViewers,
    };
    if (removeButton) updateUserAreaButton(button, meta);
    else removeButton = addUserAreaButton(button, meta);
    panel?.update({ body: render() });
}

function clear() {
    streamKey = "";
    viewers = [];
    removeButton?.();
    removeButton = undefined;
    panel?.close();
    panel = undefined;
}

function update({ stream_key, viewer_ids }: Stream) {
    const self = UserStore.getCurrentUser()?.id;
    if (!self || typeof stream_key !== "string" || stream_key.split(":").at(-1) !== self) return;
    if (streamKey !== stream_key) {
        clear();
        streamKey = stream_key;
    }
    if (Array.isArray(viewer_ids)) viewers = [...new Set(viewer_ids.filter(id => /^\d+$/.test(id) && id !== self))];
    refresh();
}

definePlugin({
    name: "WhosWatching",
    description: "See who is watching your screen share from the user area.",
    tags: ["Activity"],
    authors: [EquicordDevs.Fres, Devs.thororen],
    settings,
    gateway: {
        READY: clear,
        STREAM_CREATE: update,
        STREAM_UPDATE: update,
        STREAM_DELETE({ stream_key }: Stream) {
            if (stream_key === streamKey) clear();
        },
        VOICE_STATE_UPDATE({ user_id, channel_id, self_stream }) {
            if (user_id === UserStore.getCurrentUser()?.id && (!channel_id || self_stream === false)) clear();
        },
    },
    stop: clear,
});
