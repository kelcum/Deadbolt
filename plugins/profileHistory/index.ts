import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { fromNow } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

import { Change, Changes, PROFILE_HISTORY_KEY } from "../shared/profileHistory";

const settings = definePluginSettings({
    trackAvatars: {
        type: OptionType.BOOLEAN,
        description: "Also keep the avatars people had before.",
        default: true,
    },
    maxPerUser: {
        type: OptionType.NUMBER,
        description: "How many changes to keep for each person.",
        default: 20,
        isValid: (value: number) => value >= 1 || "Keep at least one change.",
    },
});

interface RawUser {
    id: string;
    username?: string;
    global_name?: string | null;
    avatar?: string | null;
}

let changes: Changes = {};
let loaded = false;

function detect(user: Record<string, any>, raw: RawUser) {
    const found: Change[] = [];
    const at = Date.now();
    if (raw.username !== undefined && raw.username !== user.username)
        found.push({ field: "username", from: user.username, to: raw.username, at });
    if (raw.global_name !== undefined && raw.global_name !== (user.global_name ?? null))
        found.push({ field: "globalName", from: user.global_name ?? null, to: raw.global_name, at });
    if (settings.store.trackAvatars && raw.avatar !== undefined && raw.avatar !== (user.avatar ?? null))
        found.push({ field: "avatar", from: user.avatar ? `https://cdn.discordapp.com/avatars/${user.id}/${user.avatar}.webp?size=512` : null, to: raw.avatar, at });
    return found;
}

function check(raw: RawUser | undefined) {
    const user = raw?.id ? UserStore.getUser(raw.id) : undefined;
    if (!loaded || !raw || !user) return;
    const list = changes[raw.id] ?? [];
    const fresh = detect(user, raw).filter(change => list.find(c => c.field === change.field)?.to !== change.to);
    if (!fresh.length) return;
    changes[raw.id] = [...fresh, ...list].slice(0, settings.store.maxPerUser);
    DataStore.set(PROFILE_HISTORY_KEY, changes);
}

const checkAuthor = (message: { author?: RawUser; webhook_id?: string; }) => { if (!message.webhook_id) check(message.author); };
const checkUser = ({ user }: { user?: RawUser; }) => { check(user); };

function describe({ field, from }: Change) {
    if (from === null) return "Had no display name";
    return field === "username" ? `Username was @${from}` : `Display name was ${from}`;
}

definePlugin({
    name: "ProfileHistory",
    description: "Remembers the usernames, display names and avatars people had before, as your client sees them change, and lists them in their profile.",
    tags: ["Utility", "Friends"],
    authors: [DeadboltDevs.K3],
    settings,

    renderProfileSection: {
        render({ userId }) {
            const list = changes[userId];
            if (!list) return null;
            const avatars = list.flatMap(c => c.field === "avatar" && c.from ? [c.from] : []);
            return {
                type: "stack",
                gap: 4,
                children: [
                    { type: "text", text: "Profile History", size: 12, weight: 600 },
                    ...list.filter(c => c.field !== "avatar").map(c => ({ type: "text" as const, text: `${describe(c)}, ${fromNow(c.at)}`, size: 14 })),
                    ...(avatars.length ? [{ type: "row" as const, gap: 6, wrap: true, children: avatars.map(src => ({ type: "image" as const, src, size: 40, radius: 20 })) }] : []),
                ],
            };
        },
        priority: 0,
    },

    contextMenus: {
        "user-context"(children, { userId }) {
            if (!userId || !changes[userId]) return;
            children.push({
                id: "vc-profile-history-clear",
                label: "Clear Profile History",
                onClick() {
                    delete changes[userId];
                    DataStore.set(PROFILE_HISTORY_KEY, changes);
                },
            });
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE: checkAuthor,
        MESSAGE_UPDATE: checkAuthor,
        PRESENCE_UPDATE: checkUser,
        GUILD_MEMBER_ADD: checkUser,
        GUILD_MEMBER_UPDATE: checkUser,
        RELATIONSHIP_ADD: checkUser,
        USER_UPDATE: check,
        GUILD_MEMBERS_CHUNK({ members }: { members: { user?: RawUser; }[]; }) {
            members.forEach(checkUser);
        },
    },

    async start() {
        changes = (await DataStore.get<Changes>(PROFILE_HISTORY_KEY)) ?? {};
        loaded = true;
    },

    stop() {
        loaded = false;
    },
});
