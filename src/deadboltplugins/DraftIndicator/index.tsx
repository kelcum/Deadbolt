/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import ErrorBoundary from "@components/ErrorBoundary";
import { PencilIcon } from "@components/Icons";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import definePlugin from "@utils/types";
import { DraftStore, DraftType, SelectedChannelStore, Tooltip, useStateFromStores } from "@webpack/common";

const cl = classNameFactory("vc-draftindicator-");

const DraftDot = ErrorBoundary.wrap(({ channelId }: { channelId: string; }) => {
    const hasDraft = useStateFromStores([DraftStore, SelectedChannelStore], () =>
        SelectedChannelStore.getChannelId() !== channelId && !!DraftStore.getDraft(channelId, DraftType.ChannelMessage).trim(), [channelId]);
    if (!hasDraft) return null;

    return (
        <Tooltip text="Unsent draft">
            {props => (
                <span {...props} className={cl("icon")} aria-label="Unsent draft">
                    <PencilIcon width={14} height={14} />
                </span>
            )}
        </Tooltip>
    );
}, { noop: true });

export default definePlugin({
    name: "DraftIndicator",
    description: "Shows a pencil next to channels and DMs where you left an unsent draft.",
    tags: ["Chat", "Organisation"],
    authors: [Devs.K3],

    patches: [
        {
            find: "UNREAD_IMPORTANT:",
            replacement: {
                match: /\(0,\i\.jsx\)\(\i,\{textVariant:\i,channel:(\i),name:[^{}]{0,40}\}\)/,
                replace: "[$&,$self.renderDot($1.id)]"
            }
        },
        {
            find: "PrivateChannel.renderAvatar",
            replacement: {
                match: /(?<=decorators:)((\i)\.isSystemDM\(\)\?.{0,150}?:null)(?=,withDisplayNameStyles)/,
                replace: "[$1,$self.renderDot($2.id)]"
            }
        }
    ],

    renderDot(channelId: string) {
        return <DraftDot key="vc-draftindicator" channelId={channelId} />;
    }
});
