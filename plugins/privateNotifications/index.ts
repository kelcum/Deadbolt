import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const UNAVAILABLE = "PrivateNotifications could not hook desktop notifications, so they still show the message.";

const settings = definePluginSettings({
    text: { type: OptionType.STRING, description: "What desktop notifications say instead of the message.", default: "Sent you a message" },
});

definePlugin({
    name: "PrivateNotifications",
    description: "Desktop notifications still show who wrote and where, but never what they wrote, so nobody can read your messages over your shoulder.",
    tags: ["Privacy", "Notifications"],
    authors: [DeadboltDevs.K3],
    settings,

    settingsAboutComponent: () => equicord.native.privateNotificationsReady?.() ? null : { type: "notice", color: "warn", text: UNAVAILABLE },

    start() {
        if (!equicord.native.privateNotificationsReady?.()) showToast?.(UNAVAILABLE, "warning");
    },
});
