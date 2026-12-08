const { definePlugin } = equicord;

definePlugin({
    name: "NoAccountGate",
    description: "Skip the \"No Access\" screen that says this client is only for select users.",
    authors: [{ name: "thororen", id: "848339671629299742" }],
    required: true,
    patches: [{ find: "This client is only available for select users", skip: "load" }],
});
