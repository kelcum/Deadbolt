import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "CopyStatusUrls",
    description: "Copy the users status url when you right-click it",
    tags: ["Activity", "Utility"],
    authors: [Devs.sadan],
});
