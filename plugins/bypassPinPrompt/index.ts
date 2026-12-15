import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "BypassPinPrompt",
    description: "Bypass the pin prompt when using the pin functions",
    tags: ["Shortcuts"],
    authors: [Devs.thororen],
});
