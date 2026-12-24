import { readClipboard } from "@utils/clipboard";
import { DeadboltDevs } from "@utils/constants";
import { insertTextIntoChatInputBox } from "@utils/discord";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

const ZWSP = "\u200b";

const FORMATS: [string, string, (text: string) => string][] = [
    ["plain", "Plain Text", t => t.replace(/([\\*_~`|>#[\]()<:-])/g, "\\$1")],
    ["quote", "Quote", t => t.split("\n").map(line => `> ${line}`).join("\n")],
    ["code", "Code Block", t => `\`\`\`\n${t.replace(/```/g, `\`${ZWSP}\`\``)}\n\`\`\``],
    ["inline", "Inline Code", t => `\`\`${t.replace(/\n+/g, " ")}\`\``],
    ["spoiler", "Spoiler", t => `||${t.replace(/\|\|/g, `|${ZWSP}|`)}||`],
];

function pasteAs(wrap: (text: string) => string) {
    const text = readClipboard?.()?.replace(/\r\n/g, "\n").replace(/\n+$/, "");
    if (text) insertTextIntoChatInputBox(wrap(text));
    else showToast?.("Your clipboard has no text to paste.");
}

definePlugin({
    name: "SmartPaste",
    description: "Right click the message box to paste your clipboard as plain text, a quote, a code block or a spoiler.",
    tags: ["Chat", "Utility"],
    authors: [DeadboltDevs.K3],

    contextMenus: {
        "textarea-context"(children) {
            children.push({
                id: "vc-smartpaste",
                label: "Paste As",
                children: FORMATS.map(([id, label, wrap]) => ({ id: `vc-smartpaste-${id}`, label, onClick: () => pasteAs(wrap) })),
            });
        },
    },
});
