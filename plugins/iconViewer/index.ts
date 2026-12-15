import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "IconViewer",
    description: "Adds a new tab to settings to preview all icons.",
    tags: ["Developers"],
    authors: [Devs.iamme],
});
