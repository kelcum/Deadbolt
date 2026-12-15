import { EquicordDevs } from "../shared/constants";

const { definePlugin } = equicord;

definePlugin({
    name: "NeverPausePreviews",
    description: "Prevents in-call/PiP previews (screenshare, streams, etc) from pausing even if the client loses focus",
    tags: ["Media"],
    authors: [EquicordDevs.vappstar],
});
