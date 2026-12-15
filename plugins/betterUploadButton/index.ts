import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "BetterUploadButton",
    description: "Upload with a single click, open menu with right click",
    tags: ["Utility", "Shortcuts"],
    authors: [Devs.fawn, Devs.Ven],
});
