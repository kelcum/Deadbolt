import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "QuickMention",
    description: "Adds a quick mention button to the message actions bar",
    tags: ["Chat", "Shortcuts"],
    authors: [Devs.kemo],
});
