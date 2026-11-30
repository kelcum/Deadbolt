/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import * as DataStore from "@api/DataStore";
import { Button } from "@components/Button";
import { Paragraph } from "@components/Paragraph";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import definePlugin from "@utils/types";
import type { RenderModalProps } from "@vencord/discord-types";
import { ChannelStore, GuildStore, IconUtils, MessageStore, Modal, moment, NavigationRouter, openModal, UserStore } from "@webpack/common";

const cl = classNameFactory("vc-reactionhistory-");
const STORE_KEY = "ReactionHistory_reactions";
const MAX = 150;

interface Reacted {
    channelId: string;
    messageId: string;
    emoji: { id: string | null; name: string; animated?: boolean; };
    at: number;
}

let reactions: Reacted[] = [];

const keyOf = (r: Pick<Reacted, "messageId" | "emoji">) => `${r.messageId}:${r.emoji.id ?? r.emoji.name}`;

function place(channelId: string) {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel) return "A chat you can't see anymore";
    if (channel.isDM()) {
        const user = UserStore.getUser(channel.getRecipientId() ?? "");
        return user ? `DM with ${user.globalName ?? user.username}` : "DM";
    }
    const guild = channel.guild_id ? GuildStore.getGuild(channel.guild_id) : null;
    return guild ? `#${channel.name} in ${guild.name}` : channel.name || "Group DM";
}

function Emoji({ emoji }: { emoji: Reacted["emoji"]; }) {
    return emoji.id
        ? <img className={cl("icon")} src={IconUtils.getEmojiURL({ id: emoji.id, animated: !!emoji.animated, size: 48 })} alt={emoji.name} />
        : <span className={cl("icon", "emoji")}>{emoji.name}</span>;
}

function HistoryModal({ modalProps }: { modalProps: RenderModalProps; }) {
    return (
        <Modal
            {...modalProps}
            size="md"
            title="Your reactions"
            subtitle="Reactions you added recently, newest first."
            actions={[{ text: "Close", variant: "primary", onClick: modalProps.onClose }]}
        >
            {reactions.length
                ? <div className={cl("list")}>{reactions.map(r => {
                    const channel = ChannelStore.getChannel(r.channelId);
                    const text = MessageStore.getMessage(r.channelId, r.messageId)?.content;
                    return (
                        <div key={keyOf(r)} className={cl("row")}>
                            <Emoji emoji={r.emoji} />
                            <div className={cl("main")}>
                                <div className={cl("title")}>{text || place(r.channelId)}</div>
                                <div className={cl("sub")}>{text ? `${place(r.channelId)} · ` : ""}{moment(r.at).fromNow()}</div>
                            </div>
                            {channel && <Button size="small" variant="secondary" onClick={() => { modalProps.onClose(); NavigationRouter.transitionTo(`/channels/${channel.guild_id ?? "@me"}/${channel.id}/${r.messageId}`); }}>Jump</Button>}
                        </div>
                    );
                })}</div>
                : <Paragraph>Reactions you add show up here.</Paragraph>}
        </Modal>
    );
}

export default definePlugin({
    name: "ReactionHistory",
    description: "Keeps a list of the reactions you added recently, with a jump to each message.",
    tags: ["Reactions", "Utility"],
    authors: [Devs.K3],

    toolboxActions: {
        "Reaction history": () => openModal(props => <HistoryModal modalProps={props} />)
    },

    flux: {
        MESSAGE_REACTION_ADD({ channelId, messageId, userId, emoji }: { channelId: string; messageId: string; userId: string; emoji: Reacted["emoji"]; }) {
            if (userId !== UserStore.getCurrentUser().id) return;
            const entry = { channelId, messageId, emoji: { id: emoji.id, name: emoji.name, animated: emoji.animated }, at: Date.now() };
            reactions = [entry, ...reactions.filter(r => keyOf(r) !== keyOf(entry))].slice(0, MAX);
            void DataStore.set(STORE_KEY, reactions);
        },
        MESSAGE_REACTION_REMOVE({ messageId, userId, emoji }: { messageId: string; userId: string; emoji: Reacted["emoji"]; }) {
            if (userId !== UserStore.getCurrentUser().id) return;
            const key = keyOf({ messageId, emoji });
            if (!reactions.some(r => keyOf(r) === key)) return;
            reactions = reactions.filter(r => keyOf(r) !== key);
            void DataStore.set(STORE_KEY, reactions);
        }
    },

    async start() {
        reactions = await DataStore.get<Reacted[]>(STORE_KEY) ?? [];
    }
});
