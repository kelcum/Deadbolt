import { EquicordDevs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "DragFavoriteEmotes",
    description: "Adds the ability to change the order of your favorite emotes",
    tags: ["Customisation", "Chat", "Emotes"],
    authors: [EquicordDevs.PWall],
});
