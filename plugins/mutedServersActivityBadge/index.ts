import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "MutedServersActivityBadge",
    description: "Keeps the servers activity badge visible even when server is muted.",
    tags: ["Servers", "Appearance", "Activity", "Voice"],
    authors: [Devs.NiNoX],
});
