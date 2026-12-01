const { definePlugin } = equicord;

definePlugin({
    name: "NoAccountGate",
    description: "Skip the \"This app isn't available for your account\" screen.",
    authors: [{ name: "thororen", id: "848339671629299742" }],
    required: true,
    patches: [
        {
            find: "This app isn't available for your account",
            match: { windows: "74 06 48 83 C4 20 5E C3 48 8D 15 ?? ?? ?? ??" },
            replace: "90 90",
        },
    ],
});
