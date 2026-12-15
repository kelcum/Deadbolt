import { Devs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "StreamerModeOn",
    description: "Automatically enables streamer mode when you start streaming in Discord",
    authors: [Devs.IcedMarina],
    tags: ["Privacy", "Utility"],
});
