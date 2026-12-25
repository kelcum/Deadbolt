import { addChannelToolbarButton, updateHeaderBarButton } from "@api/HeaderBar";
import { definePluginSettings } from "@api/Settings";
import { RelationshipStore, UserStore } from "@api/Stores";
import { openUserProfile } from "@utils/native";
import { Devs, EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    showPanel: {
        description: "Show a spectator panel when clicking the toolbar button.",
        type: OptionType.BOOLEAN,
        default: true,
        onChange() {
            expanded = false;
            render();
        },
    },
});

const button = "WhosWatching";
let remove: (() => void) | undefined;
let stream = "";
let viewers: string[] = [];
let expanded = false;

function reset() {
    remove?.();
    remove = undefined;
    stream = "";
    viewers = [];
    expanded = false;
}

function render() {
    if (!stream) return;
    const names: string[] = [];
    const rows: Equicord.UiNode[] = [];
    for (const id of viewers) {
        const user = UserStore.getUser(id);
        if (!user) continue;
        const name = RelationshipStore.getRelationship(id)?.nickname || user.global_name || user.username;
        names.push(name);
        if (rows.length < 12) rows.push({
            type: "row", gap: 6, action: id,
            children: [
                { type: "avatar", userId: id, name, size: 24 },
                { type: "text", text: name },
            ],
        });
    }
    const title = viewers.length ? `Spectators (${viewers.length})` : "No spectators";
    if (viewers.length > names.length) names.push(`+${viewers.length - names.length}`);
    if (viewers.length > rows.length) rows.push({ type: "text", text: `+${viewers.length - rows.length}` });
    remove ??= addChannelToolbarButton(button, {
        icon: "icons/Eye.svg",
        onClick({ action }) {
            if (action && viewers.includes(action)) return openUserProfile?.(action);
            if (!settings.store.showPanel) return;
            expanded = !expanded;
            render();
        },
    }, 31);
    updateHeaderBarButton(button, {
        icon: "icons/Eye.svg", active: expanded, tooltip: [title, ...names].join("\n"),
        popout: expanded ? { type: "stack", gap: 6, children: [{ type: "text", text: title }, ...rows] } : null,
    });
}

function update(data: { stream_key?: string; viewer_ids?: string[] }) {
    const me = UserStore.getCurrentUser()?.id;
    if (!me || !data.stream_key?.endsWith(`:${me}`)) return;
    if (stream !== data.stream_key) reset();
    stream = data.stream_key;
    if (Array.isArray(data.viewer_ids)) viewers = [...new Set(data.viewer_ids.filter(id => typeof id === "string" && id !== me))];
    render();
}

definePlugin({
    name: "WhosWatching",
    description: "Shows who is watching your stream in the channel toolbar.",
    tags: ["Activity"],
    authors: [EquicordDevs.Fres, Devs.thororen],
    settings,

    stop: reset,

    gateway: {
        READY: reset,
        STREAM_CREATE: update,
        STREAM_UPDATE: update,
        STREAM_DELETE(data: { stream_key?: string }) {
            if (stream === data.stream_key) reset();
        },
        USER_UPDATE(data: { id?: string }) {
            if (data.id && viewers.includes(data.id)) render();
        },
    },
});
