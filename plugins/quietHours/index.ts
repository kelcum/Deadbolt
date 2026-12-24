import { definePluginSettings } from "@api/Settings";
import { RelationshipStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

import { isQuietNow } from "../shared/quietHours";

const TIME = /^([01]?\d|2[0-3]):[0-5]\d$/;
const SUPPRESS_NOTIFICATIONS = 1 << 12;
const FRIEND = 1;

const isTime = (value: string) => TIME.test(value) || "Use 24 hour time, like 23:00.";

const settings = definePluginSettings({
    start: {
        type: OptionType.STRING,
        description: "When quiet hours start, in 24 hour time.",
        default: "23:00",
        isValid: isTime,
    },
    end: {
        type: OptionType.STRING,
        description: "When quiet hours end, in 24 hour time.",
        default: "07:00",
        isValid: isTime,
    },
    allowFriends: {
        type: OptionType.BOOLEAN,
        description: "Let messages from all your friends through.",
        default: false,
    },
    allowedUsers: {
        type: OptionType.STRING,
        description: "User IDs that can still reach you, separated by commas. You can also right click someone to add them.",
        default: "",
    },
});

const allowedIds = () => settings.store.allowedUsers.split(/[\s,]+/).filter(Boolean);

definePlugin({
    name: "QuietHours",
    description: "Silences message notifications and their sounds on a daily schedule, while chosen people still get through.",
    tags: ["Notifications"],
    authors: [DeadboltDevs.K3],
    settings,

    contextMenus: {
        "user-context"(children, { userId }) {
            if (!userId) return;
            const ids = allowedIds();
            const allowed = ids.includes(userId);
            children.push([{
                id: "vc-quiet-hours-allow",
                label: "Allow During Quiet Hours",
                checked: allowed,
                onClick() {
                    settings.store.allowedUsers = (allowed ? ids.filter(id => id !== userId) : [...ids, userId]).join(", ");
                },
            }]);
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE(message: Record<string, any>) {
            const id: string | undefined = message.author?.id;
            if (!isQuietNow(settings.store.start, settings.store.end) || id === UserStore.getCurrentUser()?.id) return;
            if (id && (allowedIds().includes(id) || (settings.store.allowFriends && RelationshipStore.getRelationship(id)?.type === FRIEND))) return;
            return { ...message, flags: (message.flags ?? 0) | SUPPRESS_NOTIFICATIONS };
        },
    },
});
