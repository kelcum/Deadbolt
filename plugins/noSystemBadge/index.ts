import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "NoSystemBadge",
    description: "Disables the taskbar and system tray unread count badge.",
    tags: ["Notifications", "Appearance"],
    authors: [Devs.rushii],
});
