import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "NoMiddleClickPaste",
    description: "Disable Linux middle-click paste - Linux only",
    tags: ["Accessibility"],
    authors: [Devs.Darxoon],
});
