import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "FrequentQuickSwitcher",
    description: "Rewrites and filters the quick switcher results to be your most frequent channels",
    tags: ["Shortcuts", "Servers"],
    authors: [Devs.Samwich],
});
