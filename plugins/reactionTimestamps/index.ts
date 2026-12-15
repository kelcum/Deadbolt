import { EquicordDevs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "ReactionTimestamps",
    description: "Shows each reaction time in the reaction popout.",
    authors: [EquicordDevs.Kurt],
    tags: ["Reactions", "Chat"],
});
