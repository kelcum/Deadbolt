const { definePlugin } = equicord;

definePlugin({
    name: "NoDevtoolsWarning",
    description: "Disables the 'HOLD UP' banner in the console. As a side effect, also prevents Discord from hiding your token, which prevents random logouts.",
    tags: ["Developers", "Console"],
    authors: [{ name: "V", id: "343383572805058560" }],
});
