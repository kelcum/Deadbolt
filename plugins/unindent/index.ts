const { definePlugin } = equicord;

function unindent(message: { content: string; }) {
    message.content = message.content.replace(/```(.|\n)*?```/g, block => {
        const lines = block.split("\n");
        if (lines.length < 2) return block;
        const suffix = lines[lines.length - 1] === "```" ? lines.pop()! : "";
        const code = lines.slice(1).join("\n").replace(/\t/g, "    ");
        const indent = code.match(/^ *(?=\S)/gm)?.reduce((min, spaces) => Math.min(min, spaces.length), Infinity) ?? 0;
        return `${lines[0]}\n${indent ? code.replace(new RegExp(`^ {${indent}}`, "gm"), "") : code}\n${suffix}`;
    });
}

definePlugin({
    name: "Unindent",
    description: "Trims leading indentation from codeblocks",
    authors: [{ name: "V", id: "343383572805058560" }],
    tags: ["Chat", "Utility"],
    onBeforeMessageSend(_, message) {
        unindent(message);
    },
    onBeforeMessageEdit(_, __, message) {
        unindent(message);
    },
});
