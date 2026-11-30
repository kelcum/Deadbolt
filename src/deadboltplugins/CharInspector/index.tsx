/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { Paragraph } from "@components/Paragraph";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { copyWithToast } from "@utils/discord";
import definePlugin from "@utils/types";
import type { Message, RenderModalProps } from "@vencord/discord-types";
import { Clickable, Menu, Modal, openModal } from "@webpack/common";

const cl = classNameFactory("vc-charinspector-");

const NAMES: Record<number, string> = {
    0x09: "Tab", 0x0a: "New line", 0x20: "Space", 0xa0: "No-break space", 0xad: "Soft hyphen", 0x34f: "Combining grapheme joiner",
    0x61c: "Arabic letter mark", 0x115f: "Hangul choseong filler", 0x1160: "Hangul jungseong filler", 0x180e: "Mongolian vowel separator",
    0x2000: "En quad", 0x2001: "Em quad", 0x2002: "En space", 0x2003: "Em space", 0x2004: "Three-per-em space", 0x2005: "Four-per-em space",
    0x2006: "Six-per-em space", 0x2007: "Figure space", 0x2008: "Punctuation space", 0x2009: "Thin space", 0x200a: "Hair space",
    0x200b: "Zero width space", 0x200c: "Zero width non-joiner", 0x200d: "Zero width joiner", 0x200e: "Left-to-right mark",
    0x200f: "Right-to-left mark", 0x202a: "Left-to-right embedding", 0x202b: "Right-to-left embedding", 0x202c: "Pop directional formatting",
    0x202d: "Left-to-right override", 0x202e: "Right-to-left override", 0x202f: "Narrow no-break space", 0x205f: "Medium math space",
    0x2060: "Word joiner", 0x2061: "Function application", 0x2062: "Invisible times", 0x2063: "Invisible separator", 0x2064: "Invisible plus",
    0x2066: "Left-to-right isolate", 0x2067: "Right-to-left isolate", 0x2068: "First strong isolate", 0x2069: "Pop directional isolate",
    0x3000: "Ideographic space", 0x3164: "Hangul filler", 0xfe0f: "Emoji presentation selector", 0xfeff: "Zero width no-break space", 0xffa0: "Halfwidth hangul filler"
};

const HIDDEN_CODES = new Set([0xad, 0x34f, 0x61c, 0x115f, 0x1160, 0x180e, 0x3164, 0xfeff, 0xffa0]);

function isHidden(char: string) {
    const n = char.codePointAt(0) ?? 0;
    return HIDDEN_CODES.has(n) || n >= 0x200b && n <= 0x200f || n >= 0x202a && n <= 0x202e || n >= 0x2060 && n <= 0x2064 || n >= 0x2066 && n <= 0x2069 || n >= 0xe0000 && n <= 0xe007f;
}

function describe(char: string) {
    const code = char.codePointAt(0) ?? 0;
    if (NAMES[code]) return NAMES[code];
    if (code >= 0xe0000 && code <= 0xe007f) return "Tag character";
    if (/\p{Lu}/u.test(char)) return "Capital letter";
    if (/\p{Ll}/u.test(char)) return "Small letter";
    if (/\p{L}/u.test(char)) return "Letter";
    if (/\p{N}/u.test(char)) return "Number";
    if (/\p{M}/u.test(char)) return "Combining mark";
    if (/\p{Extended_Pictographic}/u.test(char)) return "Emoji";
    if (/\p{P}/u.test(char)) return "Punctuation";
    if (/\p{S}/u.test(char)) return "Symbol";
    if (/\p{Z}/u.test(char)) return "Space";
    if (/\p{C}/u.test(char)) return "Control or format character";
    return "Character";
}

const hex = (char: string) => `U+${(char.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, "0")}`;

function InspectModal({ modalProps, text }: { modalProps: RenderModalProps; text: string; }) {
    const chars = [...text].slice(0, 500);
    const hidden = chars.filter(c => isHidden(c)).length;
    const cleaned = [...text].filter(c => !isHidden(c)).join("");

    return (
        <Modal
            {...modalProps}
            size="md"
            title="Characters"
            subtitle={`${[...text].length} characters${hidden ? `, ${hidden} of them hidden` : ", none hidden"}.`}
            actions={[
                ...hidden ? [{ text: "Copy without hidden ones", variant: "secondary" as const, onClick: () => copyWithToast(cleaned) }] : [],
                { text: "Close", variant: "primary", onClick: modalProps.onClose }
            ]}
        >
            {chars.length < [...text].length && <Paragraph>Showing the first 500.</Paragraph>}
            <div className={cl("list")}>
                {chars.map((c, i) => (
                    <Clickable key={i} className={cl("row")} onClick={() => copyWithToast(hex(c))}>
                        <span className={cl("icon", "glyph", { hidden: isHidden(c) })}>{isHidden(c) || /\s/.test(c) ? "·" : c}</span>
                        <div className={cl("main")}>
                            <div className={cl("title")}>{describe(c)}</div>
                            <div className={cl("sub")}>{hex(c)}</div>
                        </div>
                    </Clickable>
                ))}
            </div>
        </Modal>
    );
}

const messageMenu: NavContextMenuPatchCallback = (children, { message }: { message?: Message; }) => {
    const selected = window.getSelection()?.toString();
    const text = selected || message?.content;
    if (!text) return;
    children.push(
        <Menu.MenuItem
            id="vc-charinspector"
            label={selected ? "Inspect Selected Characters" : "Inspect Characters"}
            action={() => openModal(props => <InspectModal modalProps={props} text={text} />)}
        />
    );
};

export default definePlugin({
    name: "CharInspector",
    description: "Right click a message to see every character in it, with code points, and spot hidden ones like zero width spaces.",
    tags: ["Developers", "Utility"],
    authors: [Devs.K3],

    contextMenus: {
        "message": messageMenu
    }
});
