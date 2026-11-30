/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { Button } from "@components/Button";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { getGuildAcronym } from "@utils/discord";
import definePlugin from "@utils/types";
import type { Guild, RenderModalProps } from "@vencord/discord-types";
import { findByPropsLazy } from "@webpack";
import { ChannelStore, GuildStore, IconUtils, Modal, moment, NavigationRouter, openModal, SortedGuildStore, TextInput, UserGuildSettingsStore, useState, useStateFromStores } from "@webpack/common";

const cl = classNameFactory("vc-notifoverview-");
const NotificationActions = findByPropsLazy("updateGuildNotificationSettings", "updateChannelOverrideSettings");
const LEVELS = ["All messages", "Only @mentions", "Nothing"];

function muteText(muted: boolean, end: string | null | undefined) {
    if (!muted) return null;
    return end ? `Muted until ${moment(end).calendar()}` : "Muted";
}

function GuildRow({ guild, open, onToggle }: { guild: Guild; open: boolean; onToggle(): void; }) {
    const muted = UserGuildSettingsStore.isMuted(guild.id);
    const mutedChannels = [...UserGuildSettingsStore.getMutedChannels(guild.id)].filter(id => ChannelStore.getChannel(id));
    const level = LEVELS[UserGuildSettingsStore.getMessageNotifications(guild.id)] ?? LEVELS[0];
    const icon = IconUtils.getGuildIconURL({ id: guild.id, icon: guild.icon, size: 64 });
    const extras = [
        UserGuildSettingsStore.isSuppressEveryoneEnabled(guild.id) && "@everyone off",
        UserGuildSettingsStore.isSuppressRolesEnabled(guild.id) && "role mentions off",
        mutedChannels.length > 0 && `${mutedChannels.length} muted ${mutedChannels.length === 1 ? "channel" : "channels"}`
    ].filter(Boolean);

    return (
        <>
            <div className={cl("row")}>
                {icon ? <img className={cl("icon")} src={icon} alt="" /> : <div className={cl("icon")}>{getGuildAcronym(guild)}</div>}
                <div className={cl("body")}>
                    <div className={cl("name")}>{guild.name}</div>
                    <div className={cl("meta")}>
                        {muted && <span className={cl("muted")}>{muteText(true, UserGuildSettingsStore.getMuteConfig(guild.id)?.end_time)} · </span>}
                        {[level, ...extras].join(" · ")}
                    </div>
                </div>
                {mutedChannels.length > 0 && <Button size="small" variant="secondary" onClick={onToggle}>{open ? "Hide channels" : "Channels"}</Button>}
                {muted && <Button size="small" variant="secondary" onClick={() => NotificationActions.updateGuildNotificationSettings(guild.id, { muted: false })}>Unmute</Button>}
                <Button size="small" variant="secondary" onClick={() => NavigationRouter.transitionToGuild(guild.id)}>Open</Button>
            </div>
            {open && (
                <div className={cl("channels")}>
                    {mutedChannels.map(id => {
                        const channel = ChannelStore.getChannel(id);
                        const end = UserGuildSettingsStore.getChannelMuteConfig(guild.id, id)?.end_time;
                        return (
                            <div key={id} className={cl("channel")}>
                                <span>#{channel.name} <span className={cl("meta")}>{muteText(true, end)}</span></span>
                                <Button size="small" variant="secondary" onClick={() => NotificationActions.updateChannelOverrideSettings(guild.id, id, { muted: false })}>Unmute</Button>
                            </div>
                        );
                    })}
                </div>
            )}
        </>
    );
}

function isQuiet(guildId: string) {
    return UserGuildSettingsStore.isMuted(guildId) || UserGuildSettingsStore.getMessageNotifications(guildId) !== 0 || UserGuildSettingsStore.getMutedChannels(guildId).size > 0;
}

function OverviewModal({ modalProps }: { modalProps: RenderModalProps; }) {
    const [query, setQuery] = useState("");
    const [quietOnly, setQuietOnly] = useState(true);
    const [openId, setOpenId] = useState<string | null>(null);
    useStateFromStores([UserGuildSettingsStore], () => UserGuildSettingsStore.getAllSettings());

    const guilds = SortedGuildStore.getFlattenedGuildIds()
        .map(id => GuildStore.getGuild(id))
        .filter(g => g && (!quietOnly || isQuiet(g.id)) && g.name.toLowerCase().includes(query.trim().toLowerCase()));

    return (
        <Modal
            {...modalProps}
            size="md"
            title="Notification overview"
            subtitle="How every server is set to notify you, in your server list order."
            actions={[{ text: "Close", variant: "primary", onClick: modalProps.onClose }]}
        >
            <div className={cl("tools")}>
                <TextInput value={query} onChange={setQuery} placeholder="Search servers" autoFocus />
                <Button size="small" variant="secondary" onClick={() => setQuietOnly(!quietOnly)}>{quietOnly ? "Show all servers" : "Only muted or quiet"}</Button>
            </div>
            <div className={cl("list")}>
                {guilds.map(guild => <GuildRow key={guild.id} guild={guild} open={openId === guild.id} onToggle={() => setOpenId(openId === guild.id ? null : guild.id)} />)}
            </div>
        </Modal>
    );
}

export default definePlugin({
    name: "NotificationOverview",
    description: "Shows every server's notification level, mutes and muted channels in one list, with buttons to unmute them.",
    tags: ["Notifications", "Servers"],
    authors: [Devs.K3],

    toolboxActions: {
        "Notification overview": () => openModal(props => <OverviewModal modalProps={props} />)
    }
});
