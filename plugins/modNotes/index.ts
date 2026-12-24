import * as DataStore from "@api/DataStore";
import { refreshMessageDecorations } from "@api/MessageDecorations";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, PermissionStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const STORE_KEY = "ModNotes_notes";
const MAX_LENGTH = 2000;

let notes: Record<string, string> = {};
let editor: Equicord.CustomModalHandle | undefined;

const settings = definePluginSettings({
    showInChat: {
        type: OptionType.BOOLEAN,
        description: "Show an icon next to the names of members you wrote a mod note about.",
        default: true,
        onChange: () => { refreshMessageDecorations(); },
    },
});

const keyOf = (guildId: string, userId: string) => `${guildId}:${userId}`;

function isMod(guildId: string) {
    const guild = GuildStore.getGuild(guildId);
    return !!guild && [PermissionsBits.KICK_MEMBERS, PermissionsBits.BAN_MEMBERS, PermissionsBits.MODERATE_MEMBERS, PermissionsBits.MANAGE_MESSAGES].some(p => PermissionStore.can(p, guild));
}

function openNote(guildId: string, userId: string) {
    const key = keyOf(guildId, userId);
    let text = notes[key] ?? "";
    editor?.close();
    const modal = openModal({
        title: `Mod note for ${UserStore.getUser(userId)?.username ?? "this member"}`,
        size: "md",
        body: {
            type: "stack",
            gap: 8,
            children: [
                { type: "text", text: `Only you can see this note. It is kept for ${GuildStore.getGuild(guildId)?.name ?? "this server"} only.`, size: 14, color: "muted" },
                { type: "input", id: "mod-note", value: text, placeholder: "Warnings given, past behavior, anything worth remembering", multiline: true, action: "text" },
            ],
        },
        footer: [
            ...(text ? [{ label: "Delete", action: "delete", variant: "danger" as const }] : []),
            { label: "Cancel", action: "cancel", variant: "secondary" },
            { label: "Save", action: "save", variant: "primary" },
        ],
        onAction(action, value) {
            if (action === "text") {
                text = value ?? "";
                return;
            }
            modal.close();
            if (action === "cancel") return;
            const note = action === "save" ? text.trim().slice(0, MAX_LENGTH) : "";
            if (note) notes[key] = note;
            else delete notes[key];
            DataStore.set(STORE_KEY, notes);
            refreshMessageDecorations(userId);
            showToast?.(note ? "Mod note saved." : "Mod note deleted.", "success");
        },
    });
    editor = modal;
}

definePlugin({
    name: "ModNotes",
    description: "Keep private notes about members of servers you moderate, separate for each server. Right click a member to write one.",
    tags: ["Servers", "Utility"],
    authors: [DeadboltDevs.K3],
    settings,

    contextMenus: {
        "user-context"(children, { userId, guildId }) {
            if (!userId || !guildId || !isMod(guildId)) return;
            children.push({ id: "vc-modnotes-edit", label: notes[keyOf(guildId, userId)] ? "Edit Mod Note" : "Add Mod Note", onClick: () => openNote(guildId, userId) });
        },
    },

    renderProfileSection: {
        render({ userId }) {
            const channelId = SelectedChannelStore.getChannelId();
            const guildId = channelId && ChannelStore.getChannel(channelId)?.guild_id;
            const note = guildId && notes[keyOf(guildId, userId)];
            return note ? {
                type: "stack",
                gap: 4,
                children: [{ type: "text", text: "Mod Note", size: 12, weight: 600 }, { type: "text", text: note, size: 14 }],
            } : null;
        },
        priority: 0,
    },

    renderMessageDecoration({ message, channel }) {
        const note = settings.store.showInChat && channel?.guild_id && notes[keyOf(channel.guild_id, message.author?.id)];
        return note ? { type: "icon", icon: "icons/Shield.svg", size: 16, tooltip: note } : null;
    },

    async start() {
        notes = (await DataStore.get<typeof notes>(STORE_KEY)) ?? {};
        refreshMessageDecorations();
    },

    stop() {
        editor?.close();
        editor = undefined;
    },
});
