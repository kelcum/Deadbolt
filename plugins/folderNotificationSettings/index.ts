import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { RestAPI } from "@api/RestAPI";
import { GuildStore } from "@api/Stores";
import { getLegacyUserSetting, getUserSettingLazy } from "@api/UserSettings";
import { EquicordDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

interface FolderEntry {
    id?: { value: string; } | string | number;
    name?: { value: string; } | string;
    guildIds?: string[];
    guild_ids?: string[];
}

interface GuildNotifState {
    muted: boolean;
    message_notifications: number;
    suppress_everyone: boolean;
    suppress_roles: boolean;
}

const enum UserNotificationSetting {
    ALL_MESSAGES = 0,
    ONLY_MENTIONS = 1,
    NO_MESSAGES = 2,
}

const NOTIFICATION_LABELS: Record<number, string> = {
    [UserNotificationSetting.ALL_MESSAGES]: "All Messages",
    [UserNotificationSetting.ONLY_MENTIONS]: "Only @mentions",
    [UserNotificationSetting.NO_MESSAGES]: "Nothing",
};

const guildSettings = new Map<string, GuildNotifState>();

function getState(guildId: string): GuildNotifState {
    return guildSettings.get(guildId) ?? {
        muted: false,
        message_notifications: UserNotificationSetting.ONLY_MENTIONS,
        suppress_everyone: false,
        suppress_roles: false,
    };
}

function ingestEntry(entry: Record<string, any> | undefined): void {
    if (!entry || typeof entry !== "object" || !entry.guild_id) return;
    const id = String(entry.guild_id);
    const prev = getState(id);
    guildSettings.set(id, {
        muted: typeof entry.muted === "boolean" ? entry.muted : prev.muted,
        message_notifications: typeof entry.message_notifications === "number" ? entry.message_notifications : prev.message_notifications,
        suppress_everyone: typeof entry.suppress_everyone === "boolean" ? entry.suppress_everyone : prev.suppress_everyone,
        suppress_roles: typeof entry.suppress_roles === "boolean" ? entry.suppress_roles : prev.suppress_roles,
    });
}

function findFolderForGuild(guildId: string): { id: string; name: string; guildIds: string[]; } | null {
    const proto = getUserSettingLazy<FolderEntry[]>("guildFolders", "folders").getSetting();
    const folders = proto?.length ? proto : getLegacyUserSetting<FolderEntry[]>("guild_folders", []);
    if (!Array.isArray(folders)) return null;
    for (const folder of folders) {
        const ids = (folder?.guildIds ?? folder?.guild_ids ?? []).map(String);
        if (!ids.includes(guildId)) continue;
        const rawId = typeof folder?.id === "object" ? folder.id?.value : folder?.id;
        if (rawId == null || String(rawId) === "0") continue;
        const rawName = typeof folder?.name === "object" ? folder.name?.value : folder?.name;
        return {
            id: String(rawId),
            name: typeof rawName === "string" && rawName.trim() ? rawName.trim() : "1 folder",
            guildIds: ids,
        };
    }
    return null;
}

async function patchGuilds(guildIds: string[], patch: Record<string, any>, label: string): Promise<void> {
    let changed = 0;
    for (const guildId of guildIds) {
        try {
            await RestAPI.patch({ url: `/users/@me/guilds/${guildId}/settings`, body: patch });
            ingestEntry({ guild_id: guildId, ...patch });
            changed++;
        } catch {
            // Continue updating remaining guilds in the folder.
        }
        await new Promise(resolve => setTimeout(resolve, 250));
    }
    showToast?.(`${label} (${changed} ${changed === 1 ? "server" : "servers"}).`, changed > 0 ? "success" : "info");
}

const notificationSettingsContext: NavContextMenuPatchCallback = (children, { guildId }) => {
    if (!guildId) return;
    const folder = findFolderForGuild(guildId);
    if (!folder || folder.guildIds.length === 0) return;

    const states = folder.guildIds.map(id => ({ id, state: getState(id) }));
    const unmutedIds = states.filter(s => !s.state.muted).map(s => s.id);
    const mutedIds = states.filter(s => s.state.muted).map(s => s.id);

    const first = states[0].state;
    const notifSetting = states.every(s => s.state.message_notifications === first.message_notifications)
        ? first.message_notifications
        : undefined;
    const suppressEveryone = states.every(s => s.state.suppress_everyone === first.suppress_everyone)
        ? first.suppress_everyone
        : false;
    const suppressRoles = states.every(s => s.state.suppress_roles === first.suppress_roles)
        ? first.suppress_roles
        : false;

    const group: Equicord.ContextMenuRow[] = [];
    if (unmutedIds.length > 0) {
        group.push({
            id: "vc-folderNotifications-muteFolder",
            label: "Mute Folder",
            onClick() {
                void patchGuilds(unmutedIds, { muted: true }, `Muted ${folder.name}`);
            },
        });
    }
    if (mutedIds.length > 0) {
        group.push({
            id: "vc-folderNotifications-unmuteFolder",
            label: "Unmute Folder",
            onClick() {
                void patchGuilds(mutedIds, { muted: false }, `Unmuted ${folder.name}`);
            },
        });
    }

    const changeNotif = (target: UserNotificationSetting) => {
        const targets = states.filter(s => guildSettings.get(s.id)?.message_notifications !== target).map(s => s.id);
        void patchGuilds(targets, { message_notifications: target }, `Updated notifications for ${folder.name}`);
    };

    const toggleSuppression = (kind: "everyone" | "role") => {
        const current = kind === "everyone" ? suppressEveryone : suppressRoles;
        const targets = states
            .filter(s => (kind === "everyone" ? s.state.suppress_everyone : s.state.suppress_roles) === current)
            .map(s => s.id);
        const body = kind === "everyone"
            ? { suppress_everyone: !current }
            : { suppress_roles: !current };
        void patchGuilds(targets, body, `Updated suppression for ${folder.name}`);
    };

    group.push({
        id: "vc-folderNotifications-notificationSettings",
        label: `Folder Notifications (${notifSetting === undefined ? "Mixed" : NOTIFICATION_LABELS[notifSetting] ?? "Mixed"})`,
        children: [
            {
                id: "vc-folderNotifications-allMessages",
                label: NOTIFICATION_LABELS[UserNotificationSetting.ALL_MESSAGES],
                radio: true,
                checked: notifSetting === UserNotificationSetting.ALL_MESSAGES,
                onClick: () => changeNotif(UserNotificationSetting.ALL_MESSAGES),
            },
            {
                id: "vc-folderNotifications-onlyMentions",
                label: NOTIFICATION_LABELS[UserNotificationSetting.ONLY_MENTIONS],
                radio: true,
                checked: notifSetting === UserNotificationSetting.ONLY_MENTIONS,
                onClick: () => changeNotif(UserNotificationSetting.ONLY_MENTIONS),
            },
            {
                id: "vc-folderNotifications-nothing",
                label: NOTIFICATION_LABELS[UserNotificationSetting.NO_MESSAGES],
                radio: true,
                checked: notifSetting === UserNotificationSetting.NO_MESSAGES,
                onClick: () => changeNotif(UserNotificationSetting.NO_MESSAGES),
            },
            { type: "separator" },
            {
                id: "vc-folderNotifications-suppressEveryone",
                label: "Suppress @everyone and @here",
                checked: suppressEveryone,
                onClick: () => toggleSuppression("everyone"),
            },
            {
                id: "vc-folderNotifications-suppressRoleMentions",
                label: "Suppress @role mentions",
                checked: suppressRoles,
                onClick: () => toggleSuppression("role"),
            },
        ],
    });

    children.push(group);
};

definePlugin({
    name: "FolderNotificationSettings",
    description: "Adds notification settings to folders for bulk changes",
    tags: ["Servers", "Utility"],
    authors: [EquicordDevs.rusk],

    contextMenus: {
        "guild-context": notificationSettingsContext,
    },

    start() {
        GuildStore.getGuildSettings().forEach(ingestEntry);
    },

    gateway: {
        READY(data: Record<string, any>) {
            guildSettings.clear();
            const settings = data?.user_guild_settings;
            const entries = Array.isArray(settings) ? settings : settings?.entries;
            if (Array.isArray(entries)) {
                for (const entry of entries) ingestEntry(entry);
            }
        },
        USER_GUILD_SETTINGS_UPDATE(data: Record<string, any>) {
            ingestEntry(data);
        },
    },

    stop() {
        guildSettings.clear();
    },
});
