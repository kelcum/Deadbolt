/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import { Paragraph } from "@components/Paragraph";
import { Devs, IS_MAC } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { openPrivateChannel } from "@utils/discord";
import definePlugin, { OptionType } from "@utils/types";
import { RenderModalProps } from "@vencord/discord-types";
import { ChannelStore, Clickable, IconUtils, Modal, moment, openModal, RelationshipStore, showToast, UserStore } from "@webpack/common";

const cl = classNameFactory("vc-reopen-");
const STORE_KEY = "ReopenClosed_history";
const MAX_HISTORY = 25;

interface Closed {
    userId: string;
    at: number;
}

interface ClosedChannel {
    id: string;
    type: number;
    recipients?: string[];
    rawRecipients?: { id: string; }[];
}

const settings = definePluginSettings({
    useKey: {
        type: OptionType.BOOLEAN,
        description: "Reopen the last closed DM with Ctrl+Shift+T.",
        default: true
    }
});

let history: Closed[] = [];

function save(next: Closed[]) {
    history = next.slice(0, MAX_HISTORY);
    void DataStore.set(STORE_KEY, history);
}

function nameOf(userId: string) {
    const user = UserStore.getUser(userId);
    return RelationshipStore.getNickname(userId) ?? user?.globalName ?? user?.username ?? "Unknown user";
}

function reopen(userId: string) {
    save(history.filter(c => c.userId !== userId));
    openPrivateChannel(userId);
}

function reopenLast() {
    const last = history.find(c => !ChannelStore.getDMFromUserId(c.userId));
    if (!last) {
        showToast({ text: "No recently closed DMs to reopen.", variant: "default" });
        return;
    }
    reopen(last.userId);
}

function ClosedModal({ modalProps }: { modalProps: RenderModalProps; }) {
    const rows = history.filter(c => !ChannelStore.getDMFromUserId(c.userId));

    return (
        <Modal
            {...modalProps}
            size="sm"
            title="Recently closed DMs"
            subtitle="Click someone to open your DM with them again."
            actions={[{ text: "Close", variant: "primary", onClick: modalProps.onClose }]}
        >
            {rows.length
                ? <div className={cl("list")}>{rows.map(({ userId, at }) => {
                    const user = UserStore.getUser(userId);
                    return (
                        <Clickable key={userId} className={cl("row")} onClick={() => { modalProps.onClose(); reopen(userId); }}>
                            <img className={cl("avatar")} src={user ? IconUtils.getUserAvatarURL(user, false, 64) : IconUtils.getDefaultAvatarURL(userId)} alt="" />
                            <span className={cl("name")}>{nameOf(userId)}</span>
                            <span className={cl("time")}>{moment(at).fromNow()}</span>
                        </Clickable>
                    );
                })}</div>
                : <Paragraph>No DMs closed recently.</Paragraph>}
        </Modal>
    );
}

function onKeyDown(e: KeyboardEvent) {
    if (!settings.store.useKey || e.repeat || e.altKey || !e.shiftKey || !(IS_MAC ? e.metaKey : e.ctrlKey) || e.code !== "KeyT") return;
    e.preventDefault();
    e.stopPropagation();
    reopenLast();
}

export default definePlugin({
    name: "ReopenClosed",
    description: "Press Ctrl+Shift+T to reopen the DM you closed last, or pick one from your recently closed DMs.",
    tags: ["Chat", "Shortcuts"],
    authors: [Devs.K3],
    settings,

    toolboxActions: {
        "Reopen last closed DM": reopenLast,
        "Recently closed DMs": () => openModal(props => <ClosedModal modalProps={props} />)
    },

    flux: {
        CHANNEL_DELETE({ channel }: { channel: ClosedChannel; }) {
            if (channel.type !== 1) return;
            const userId = channel.recipients?.[0] ?? channel.rawRecipients?.[0]?.id;
            if (!userId) return;
            save([{ userId, at: Date.now() }, ...history.filter(c => c.userId !== userId)]);
        }
    },

    async start() {
        history = await DataStore.get<Closed[]>(STORE_KEY) ?? [];
        document.addEventListener("keydown", onKeyDown, true);
    },

    stop() {
        document.removeEventListener("keydown", onKeyDown, true);
        history = [];
    }
});
