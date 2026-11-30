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
import { getGuildAcronym } from "@utils/discord";
import definePlugin from "@utils/types";
import type { RenderModalProps } from "@vencord/discord-types";
import { findByPropsLazy } from "@webpack";
import { ChannelStore, GuildStore, IconUtils, Modal, moment, openModal, PermissionsBits, PermissionStore, SelectedChannelStore, UserStore } from "@webpack/common";

const cl = classNameFactory("vc-voicehistory-");
const STORE_KEY = "VoiceHistory_channels";
const MAX = 30;
const ChannelActions = findByPropsLazy("selectVoiceChannel", "selectChannel");

interface Joined {
    channelId: string;
    at: number;
}

let history: Joined[] = [];

function describe(channelId: string) {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel) return null;
    if (!channel.guild_id) {
        const names = channel.recipients.map(id => UserStore.getUser(id)?.username).filter(Boolean);
        return { channel, name: channel.name || names.join(", ") || "Call", place: channel.isDM() ? "DM call" : "Group call", icon: undefined, acronym: "@" };
    }
    const guild = GuildStore.getGuild(channel.guild_id);
    return {
        channel,
        name: channel.name,
        place: guild?.name ?? "",
        icon: guild?.icon ? IconUtils.getGuildIconURL({ id: guild.id, icon: guild.icon, size: 64 }) : undefined,
        acronym: guild ? getGuildAcronym(guild) : "#"
    };
}

function HistoryModal({ modalProps }: { modalProps: RenderModalProps; }) {
    const current = SelectedChannelStore.getVoiceChannelId();
    const rows = history.map(h => ({ ...h, info: describe(h.channelId) })).filter(h => h.info);

    return (
        <Modal
            {...modalProps}
            size="sm"
            title="Recent voice channels"
            subtitle="Voice channels and calls you were in, newest first."
            actions={[{ text: "Close", variant: "primary", onClick: modalProps.onClose }]}
        >
            {rows.length
                ? <div className={cl("list")}>{rows.map(({ channelId, at, info }) => {
                    if (!info) return null;
                    const canJoin = channelId !== current && (!info.channel.guild_id || PermissionStore.can(PermissionsBits.CONNECT, info.channel));
                    return (
                        <div key={channelId} className={cl("row")}>
                            {info.icon ? <img className={cl("icon")} src={info.icon} alt="" /> : <div className={cl("icon")}>{info.acronym}</div>}
                            <div className={cl("main")}>
                                <div className={cl("title")}>{info.name}</div>
                                <div className={cl("sub")}>{info.place} · {moment(at).fromNow()}</div>
                            </div>
                            {info.channel.guild_id && <Button size="small" variant="secondary" disabled={!canJoin} onClick={() => { modalProps.onClose(); ChannelActions.selectVoiceChannel(channelId); }}>{channelId === current ? "Joined" : "Join"}</Button>}
                        </div>
                    );
                })}</div>
                : <Paragraph>Voice channels you join show up here.</Paragraph>}
        </Modal>
    );
}

export default definePlugin({
    name: "VoiceHistory",
    description: "Lists the voice channels and calls you were in recently, with a button to join a server voice channel again.",
    tags: ["Voice"],
    authors: [Devs.K3],

    toolboxActions: {
        "Recent voice channels": () => openModal(props => <HistoryModal modalProps={props} />)
    },

    flux: {
        VOICE_CHANNEL_SELECT({ channelId }: { channelId: string | null; }) {
            if (!channelId) return;
            history = [{ channelId, at: Date.now() }, ...history.filter(h => h.channelId !== channelId)].slice(0, MAX);
            void DataStore.set(STORE_KEY, history);
        }
    },

    async start() {
        history = await DataStore.get<Joined[]>(STORE_KEY) ?? [];
    }
});
