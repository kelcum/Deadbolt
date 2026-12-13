const { definePlugin } = equicord;

definePlugin({
    name: "DontRoundMyTimestamps",
    description: "Always rounds relative timestamps down, so 7.6y becomes 7y instead of 8y",
    tags: ["Appearance", "Utility"],
    authors: [{ name: "Lexi", id: "506101469787717658" }],
});
