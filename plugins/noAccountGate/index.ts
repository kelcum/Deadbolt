const { definePlugin } = equicord;

definePlugin({
    name: "NoAccountGate",
    description: "Skip the \"This app isn't available for your account\" screen.",
    authors: [{ name: "thororen", id: "848339671629299742" }],
    required: true,
    patches: [{ find: "This app isn't available for your account", skip: "load" }],
});
