const { definePlugin } = equicord;

definePlugin({
    name: "NoAccountGate",
    description: "Skip the \"No Access\" screen that says this client isn't available for your account or is only for select users.",
    authors: [{ name: "thororen", id: "848339671629299742" }],
    tags: ["Utility"],
    required: true,
    patches: [
        { find: "This app isn't available for your account", skip: "load" },
        { find: "This client is only available for select users", skip: "load" },
    ],
});
