import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "BetterGifPicker",
    description: "Makes the gif picker open the favorite category by default",
    tags: ["Emotes", "Customisation"],
    authors: [Devs.Samwich],
});
