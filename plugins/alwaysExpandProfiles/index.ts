import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "AlwaysExpandProfiles",
    description: "Always expands profile popouts to the full modal",
    tags: ["Appearance", "Utility"],
    authors: [Devs.thororen],
});
