import { EquicordDevs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "DraftNavigator",
    description: "Search unsent drafts, preview their text, and jump to the channel.",
    tags: ["Chat", "Utility"],
    authors: [EquicordDevs.rot],
});
