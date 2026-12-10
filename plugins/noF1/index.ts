const { definePlugin, keybinds } = equicord;

definePlugin({
    name: "NoF1",
    description: "Disables F1 help bind.",
    authors: [{ name: "Cynosphere", id: "150745989836308480" }],
    tags: ["Utility"],
    start() {
        keybinds.add({ keys: "f1", preventDefault: true, onPress() {} });
    },
});
