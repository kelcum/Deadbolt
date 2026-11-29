/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { definePluginSettings } from "@api/Settings";
import ErrorBoundary from "@components/ErrorBoundary";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import definePlugin, { OptionType } from "@utils/types";
import { Message } from "@vencord/discord-types";
import { GuildMemberStore, moment, Tooltip, useStateFromStores } from "@webpack/common";

const cl = classNameFactory("vc-newjoinerhighlight-");

const settings = definePluginSettings({
    days: {
        type: OptionType.SLIDER,
        description: "Mark members who joined the server within this many days.",
        markers: [1, 3, 7, 14, 30],
        default: 7,
        stickToMarkers: false
    }
});

function JoinedTag({ message, guildId }: { message: Message; guildId: string | null; }) {
    const joinedAt = useStateFromStores([GuildMemberStore], () => guildId ? GuildMemberStore.getMember(guildId, message.author.id)?.joinedAt : undefined, [guildId, message.author.id]);
    if (!joinedAt || message.author.bot) return null;
    const joined = new Date(joinedAt).getTime();
    if (Date.now() - joined > settings.store.days * 86_400_000) return null;

    return (
        <Tooltip text={`Joined this server on ${moment(joined).format("LLL")}.`}>
            {props => <span {...props} className={cl("tag")}>Joined {moment(joined).fromNow()}</span>}
        </Tooltip>
    );
}

const SafeTag = ErrorBoundary.wrap(JoinedTag, { noop: true });

export default definePlugin({
    name: "NewJoinerHighlight",
    description: "Tags messages from members who joined the server recently and shows how long ago they joined.",
    tags: ["Servers", "Chat"],
    authors: [Devs.K3],
    dependencies: ["MessageDecorationsAPI"],
    settings,

    renderMessageDecoration: ({ message, channel }) => <SafeTag message={message} guildId={channel.guild_id} />
});
