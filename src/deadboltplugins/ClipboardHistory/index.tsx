/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { findGroupChildrenByChildId, NavContextMenuPatchCallback } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { Button } from "@components/Button";
import { Paragraph } from "@components/Paragraph";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { copyWithToast, insertTextIntoChatInputBox } from "@utils/discord";
import definePlugin, { OptionType } from "@utils/types";
import type { RenderModalProps } from "@vencord/discord-types";
import { Menu, Modal, moment, openModal } from "@webpack/common";

const cl = classNameFactory("vc-cliphistory-");

const settings = definePluginSettings({
    size: {
        type: OptionType.SLIDER,
        description: "How many copies to remember. They're kept in memory only and forgotten when Discord closes.",
        markers: [10, 25, 50, 100],
        default: 25
    }
});

interface Copied {
    text: string;
    at: number;
}

let history: Copied[] = [];

function preview(text: string, length = 60) {
    const flat = text.replace(/\s+/g, " ").trim();
    return flat.length > length ? `${flat.slice(0, length)}…` : flat;
}

function onCopy() {
    const text = window.getSelection()?.toString();
    if (!text?.trim()) return;
    history = [{ text, at: Date.now() }, ...history.filter(c => c.text !== text)].slice(0, settings.store.size);
}

function HistoryModal({ modalProps }: { modalProps: RenderModalProps; }) {
    return (
        <Modal
            {...modalProps}
            size="md"
            title="Clipboard history"
            subtitle="Text you copied in Discord since it started. Nothing is saved to disk."
            actions={[
                { text: "Clear", variant: "secondary", disabled: !history.length, onClick: () => { history = []; modalProps.onClose(); } },
                { text: "Close", variant: "primary", onClick: modalProps.onClose }
            ]}
        >
            {history.length
                ? <div className={cl("list")}>{history.map(c => (
                    <div key={c.at} className={cl("row")}>
                        <div className={cl("main")}>
                            <div className={cl("title")}>{preview(c.text, 120)}</div>
                            <div className={cl("sub")}>{moment(c.at).fromNow()} · {c.text.length} characters</div>
                        </div>
                        <Button size="small" variant="secondary" onClick={() => copyWithToast(c.text)}>Copy</Button>
                    </div>
                ))}</div>
                : <Paragraph>Nothing copied yet. Select some text in Discord and copy it.</Paragraph>}
        </Modal>
    );
}

const textAreaMenu: NavContextMenuPatchCallback = children => {
    if (!history.length) return;
    const item = (
        <Menu.MenuItem id="vc-cliphistory" label="Paste From History">
            {history.slice(0, 10).map(c => (
                <Menu.MenuItem key={c.at} id={`vc-cliphistory-${c.at}`} label={preview(c.text, 40)} action={() => insertTextIntoChatInputBox(c.text)} />
            ))}
        </Menu.MenuItem>
    );
    const group = findGroupChildrenByChildId("paste", children);
    if (group) group.splice(group.findIndex(c => c?.props?.id === "paste") + 1, 0, item);
    else children.push(<Menu.MenuGroup>{item}</Menu.MenuGroup>);
};

export default definePlugin({
    name: "ClipboardHistory",
    description: "Remembers the text you copy in Discord, so you can paste an older copy from the message box's right click menu.",
    tags: ["Utility", "Chat"],
    authors: [Devs.K3],
    settings,

    contextMenus: {
        "textarea-context": textAreaMenu
    },

    toolboxActions: {
        "Clipboard history": () => openModal(props => <HistoryModal modalProps={props} />)
    },

    start() {
        document.addEventListener("copy", onCopy);
    },

    stop() {
        document.removeEventListener("copy", onCopy);
        history = [];
    }
});
