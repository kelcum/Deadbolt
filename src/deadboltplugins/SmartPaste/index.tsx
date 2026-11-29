/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { findGroupChildrenByChildId, NavContextMenuPatchCallback } from "@api/ContextMenu";
import { readClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { insertTextIntoChatInputBox } from "@utils/discord";
import { Logger } from "@utils/Logger";
import { ZWSP } from "@utils/text";
import definePlugin from "@utils/types";
import { Menu, showToast } from "@webpack/common";

const logger = new Logger("SmartPaste");

const FORMATS = {
    plain: { label: "Plain Text", wrap: (t: string) => t.replace(/([\\*_~`|>#[\]()<:-])/g, "\\$1") },
    quote: { label: "Quote", wrap: (t: string) => t.split("\n").map(l => `> ${l}`).join("\n") },
    code: { label: "Code Block", wrap: (t: string) => `\`\`\`\n${t.replace(/```/g, `\`${ZWSP}\`\``)}\n\`\`\`` },
    inline: { label: "Inline Code", wrap: (t: string) => `\`\`${t.replace(/\n+/g, " ")}\`\`` },
    spoiler: { label: "Spoiler", wrap: (t: string) => `||${t.replace(/\|\|/g, `|${ZWSP}|`)}||` }
} as const;

async function pasteAs(format: keyof typeof FORMATS) {
    try {
        const text = (await readClipboard()).replace(/\r\n/g, "\n").replace(/\n+$/, "");
        if (!text) return showToast({ text: "Your clipboard has no text to paste.", variant: "default" });
        insertTextIntoChatInputBox(FORMATS[format].wrap(text));
    } catch (e) {
        logger.error("Could not read the clipboard.", e);
        showToast({ text: "Couldn't read your clipboard.", variant: "critical" });
    }
}

const patchTextArea: NavContextMenuPatchCallback = children => {
    const item = (
        <Menu.MenuItem id="vc-smartpaste" label="Paste As">
            {Object.entries(FORMATS).map(([id, { label }]) => (
                <Menu.MenuItem key={id} id={`vc-smartpaste-${id}`} label={label} action={() => pasteAs(id as keyof typeof FORMATS)} />
            ))}
        </Menu.MenuItem>
    );
    const group = findGroupChildrenByChildId("paste", children);
    if (group) group.splice(group.findIndex(c => c?.props?.id === "paste") + 1, 0, item);
    else children.push(<Menu.MenuGroup>{item}</Menu.MenuGroup>);
};

export default definePlugin({
    name: "SmartPaste",
    description: "Right click the message box to paste your clipboard as plain text, a quote, a code block or a spoiler.",
    tags: ["Chat", "Utility"],
    authors: [Devs.K3],

    contextMenus: {
        "textarea-context": patchTextArea
    }
});
