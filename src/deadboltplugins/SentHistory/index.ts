/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { Devs } from "@utils/constants";
import { insertTextIntoChatInputBox } from "@utils/discord";
import definePlugin from "@utils/types";
import { ComponentDispatch, DraftStore, DraftType, EditMessageStore, MessageStore, SelectedChannelStore, UserStore } from "@webpack/common";

const cycles = new Map<string, { index: number; draft: string; }>();

function sentHere(channelId: string) {
    const me = UserStore.getCurrentUser().id;
    const texts: string[] = [];
    MessageStore.getMessages(channelId).forEach(message => {
        const text = message.content.trim();
        if (message.author.id === me && text && texts[0] !== text) texts.unshift(text);
    });
    return texts;
}

function setText(text: string) {
    ComponentDispatch.dispatchToLastSubscribed("CLEAR_TEXT");
    if (text) requestAnimationFrame(() => insertTextIntoChatInputBox(text));
}

function onKeyDown(e: KeyboardEvent) {
    if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey || (e.key !== "ArrowUp" && e.key !== "ArrowDown")) return;
    if (!(e.target instanceof HTMLElement) || !e.target.matches('[data-slate-editor="true"][role="textbox"]')) return;
    const channelId = SelectedChannelStore.getChannelId();
    if (!channelId || EditMessageStore.getEditingMessage(channelId)) return;

    const sent = sentHere(channelId);
    const cycle = cycles.get(channelId) ?? { index: -1, draft: DraftStore.getDraft(channelId, DraftType.ChannelMessage) };
    if (!sent.length || (e.key === "ArrowDown" && cycle.index < 0)) return;

    e.preventDefault();
    e.stopPropagation();
    cycle.index = e.key === "ArrowUp" ? Math.min(cycle.index + 1, sent.length - 1) : cycle.index - 1;

    if (cycle.index < 0) {
        cycles.delete(channelId);
        setText(cycle.draft);
    } else {
        cycles.set(channelId, cycle);
        setText(sent[cycle.index]);
    }
}

export default definePlugin({
    name: "SentHistory",
    description: "Press Alt+Up and Alt+Down in the message box to cycle through what you sent in this chat. Alt+Down past the newest brings your draft back.",
    tags: ["Chat", "Shortcuts"],
    authors: [Devs.K3],

    flux: {
        MESSAGE_CREATE({ channelId, message }: { channelId: string; message: { author: { id: string; }; }; }) {
            if (message.author.id === UserStore.getCurrentUser().id) cycles.delete(channelId);
        },
        CHANNEL_SELECT() {
            cycles.clear();
        }
    },

    start() {
        document.addEventListener("keydown", onKeyDown, true);
    },

    stop() {
        document.removeEventListener("keydown", onKeyDown, true);
        cycles.clear();
    }
});
