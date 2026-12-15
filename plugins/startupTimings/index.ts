import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "StartupTimings",
    description: "Adds Startup Timings to the Settings menu",
    tags: ["Developers"],
    authors: [Devs.Megu],
});
