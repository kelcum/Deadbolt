const { definePlugin } = equicord;

definePlugin({
    name: "TalkInReverse",
    description: "Reverses the message content before sending it.",
    authors: [{ name: "✨Tolgchu✨", id: "329671025312923648" }],
    tags: ["Chat", "Fun"],
    onBeforeMessageSend(_, message) {
        message.content = message.content.split("").reverse().join("");
    },
});
