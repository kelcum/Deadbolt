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
import { moment, SnowflakeUtils, Tooltip, UserStore } from "@webpack/common";

const cl = classNameFactory("vc-newaccountwarning-");

const settings = definePluginSettings({
    days: {
        type: OptionType.SLIDER,
        description: "Mark accounts younger than this many days.",
        markers: [1, 7, 14, 30, 60, 90],
        default: 30,
        stickToMarkers: false
    },
    onlyDMs: {
        type: OptionType.BOOLEAN,
        description: "Only mark people in DMs and group DMs.",
        default: false
    }
});

function NewAccountTag({ message, guildId }: { message: Message; guildId: string | null; }) {
    const { author } = message;
    if (author.bot || author.id === UserStore.getCurrentUser().id) return null;
    if (settings.store.onlyDMs && guildId) return null;
    const created = SnowflakeUtils.extractTimestamp(author.id);
    if (Date.now() - created > settings.store.days * 86_400_000) return null;

    return (
        <Tooltip text={`Account created ${moment(created).fromNow()}, on ${moment(created).format("LL")}.`}>
            {props => <span {...props} className={cl("tag")}>New account</span>}
        </Tooltip>
    );
}

const SafeTag = ErrorBoundary.wrap(NewAccountTag, { noop: true });

export default definePlugin({
    name: "NewAccountWarning",
    description: "Tags messages from Discord accounts that were created recently, a common sign of spam and scam accounts.",
    tags: ["Utility", "Chat"],
    authors: [Devs.K3],
    dependencies: ["MessageDecorationsAPI"],
    settings,

    renderMessageDecoration: ({ message, channel }) => <SafeTag message={message} guildId={channel.guild_id} />
});
