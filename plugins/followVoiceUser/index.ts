const { OptionType, definePlugin, definePluginSettings, gateway, stores, ui, native } = equicord;

interface FollowedUser {
    userId: string;
    lastChannelId: string | null;
}

let followed: FollowedUser | null = null;
let removeMenu: (() => void) | null = null;

const settings = definePluginSettings({
    onlyWhenInVoice: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Only follow the user when you are in a voice channel",
    },
    leaveWhenUserLeaves: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Leave the voice channel when the user leaves. (That can cause you to sometimes enter infinite leave/join loop)",
    },
});

function isFriend(userId: string): boolean {
    const rel = stores.relationship(userId);
    return rel?.type === 1;
}

function updateMenuLabel(): void {
    if (!removeMenu) return;
    if (!followed) {
        ui.contextMenus.update("user-context", "fvu-follow-user", { label: "Follow User" });
        return;
    }
    const u = stores.user(followed.userId);
    const label = u?.global_name || u?.username || followed.userId;
    ui.contextMenus.update("user-context", "fvu-follow-user", { label: `Following ${label} (Click to Toggle)` });
}

definePlugin({
    name: "FollowVoiceUser",
    description: "Follow a friend in voice chat.",
    tags: ["Voice"],
    authors: [{ name: "TheArmagan", id: "707309693449535599" }],
    settings,

    start() {
        removeMenu = ui.contextMenus.add("user-context", {
            icon: "icons/UserArrowDiagonalBottomRight.svg",
            id: "fvu-follow-user",
            label: "Follow User",
            onClick(event) {
                const userId = event.userId;
                if (!userId) {
                    native.showToast?.("Right-click a friend or use /follow <userId>.", "info");
                    return;
                }
                if (stores.me()?.id === userId) {
                    native.showToast?.("FollowVoiceUser: you cannot follow yourself", "warning");
                    return;
                }
                const user = stores.user(userId);
                const label = user?.global_name || user?.username || userId;
                if (followed?.userId === userId) {
                    followed = null;
                    updateMenuLabel();
                    native.showToast?.(`FollowVoiceUser: stopped following ${label}`, "info");
                    return;
                }
                if (!isFriend(userId)) {
                    native.showToast?.(`FollowVoiceUser: ${label} is not in your friends list`, "warning");
                    return;
                }
                followed = { userId, lastChannelId: null };
                updateMenuLabel();
                native.showToast?.(`Now following ${label} when they switch voice channels.`, "success");
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
        followed = null;
    },

    gateway: {
        VOICE_STATE_UPDATE(vs: { user_id?: string | number; channel_id?: string | null; guild_id?: string | null }) {
            const uid = vs?.user_id !== undefined ? String(vs.user_id) : "";
            if (!followed || uid !== followed.userId) return;
            if (!isFriend(followed.userId)) return;
            const me = stores.me();
            const myState = me?.id ? stores.voiceState(me.id) : undefined;
            if (settings.store.onlyWhenInVoice && !myState?.channel_id) return;

            if (vs.channel_id && vs.channel_id !== followed.lastChannelId) {
                followed.lastChannelId = vs.channel_id;
                if (vs.channel_id === myState?.channel_id) return;
                try {
                    gateway.send(4, {
                        guild_id: vs.guild_id ?? null,
                        channel_id: vs.channel_id,
                        self_mute: Boolean(myState?.self_mute),
                        self_deaf: Boolean(myState?.self_deaf),
                    });
                    native.showToast?.(`FollowVoiceUser: following into <#${vs.channel_id}>`);
                } catch {}
            } else if (!vs.channel_id) {
                followed.lastChannelId = null;
                if (!settings.store.leaveWhenUserLeaves || !myState?.channel_id) return;
                try {
                    gateway.send(4, {
                        guild_id: myState.guild_id ?? null,
                        channel_id: null,
                        self_mute: Boolean(myState.self_mute),
                        self_deaf: Boolean(myState.self_deaf),
                    });
                } catch {}
            }
        },
        RELATIONSHIP_REMOVE(data: { id?: string | number }) {
            const removedId = data?.id !== undefined ? String(data.id) : "";
            if (followed && removedId === followed.userId) {
                followed = null;
                updateMenuLabel();
            }
        },
    },

    commands: [
        {
            name: "follow",
            description: "Follow a friend across voice channels (usage: /follow <userId|username> or /follow stop)",
            usage: "/follow <userId|username|stop>",
            execute(ctx) {
                const raw = (ctx.args[0] ?? "").trim();
                const cleaned = raw.replace(/[<@!>]/g, "").trim();
                if (!cleaned || cleaned.toLowerCase() === "stop" || cleaned.toLowerCase() === "off") {
                    followed = null;
                    updateMenuLabel();
                    return { reply: "FollowVoiceUser: stopped following." };
                }
                let targetId = /^\d+$/.test(cleaned) ? cleaned : "";
                if (!targetId) {
                    const lower = cleaned.toLowerCase();
                    const friend = stores.friends().find(rel => {
                        const uid = String(rel?.id ?? "");
                        const u = uid ? stores.user(uid) : undefined;
                        return (
                            u?.username?.toLowerCase() === lower
                            || u?.global_name?.toLowerCase() === lower
                        );
                    });
                    if (friend?.id) targetId = String(friend.id);
                }
                if (!targetId) return { reply: "Usage: /follow <userId|@user|username|stop>" };
                if (stores.me()?.id === targetId) return { reply: "FollowVoiceUser: you cannot follow yourself." };
                if (!isFriend(targetId)) return { reply: "FollowVoiceUser: select a friend." };
                followed = { userId: targetId, lastChannelId: null };
                updateMenuLabel();
                const user = stores.user(targetId);
                const label = user?.global_name || user?.username || targetId;
                return { reply: `FollowVoiceUser: now following ${label} (${targetId}).` };
            },
        },
    ],
});
