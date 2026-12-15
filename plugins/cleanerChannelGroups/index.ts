import { EquicordDevs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "CleanerChannelGroups",
    description: "Hides all channels in collapsed categories, even if they have unread messages.",
    tags: ["Appearance", "Customisation", "Chat", "Organisation", "Servers"],
    authors: [EquicordDevs.justjxke],
});
