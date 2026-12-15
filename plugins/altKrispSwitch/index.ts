import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "AltKrispSwitch",
    description: "Makes the Noise Suppression Popout switch between None and Krisp instead of Krisp and Standard",
    tags: ["Customisation", "Voice"],
    authors: [Devs.newwares],
});
