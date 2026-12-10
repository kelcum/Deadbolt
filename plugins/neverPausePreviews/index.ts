const { definePlugin } = equicord;

definePlugin({
    name: "NeverPausePreviews",
    description: "Prevents in-call/PiP previews (screenshare, streams, etc) from pausing even if the client loses focus",
    tags: ["Media"],
    authors: [{ name: "vappstar", id: "747192967311261748" }],
});
