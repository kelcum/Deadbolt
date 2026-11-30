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
import { classes } from "@utils/misc";
import definePlugin, { OptionType } from "@utils/types";
import { ChannelStore, Clickable, PrivateChannelSortStore, ReadStateStore, SelectedChannelStore, SnowflakeUtils, Tooltip, useStateFromStores } from "@webpack/common";

const cl = classNameFactory("vc-quietdmcollapse-");
const KEYS: "expanded"[] = ["expanded"];

const settings = definePluginSettings({
    days: {
        type: OptionType.SLIDER,
        description: "Fold DMs with no messages for this many days.",
        markers: [7, 14, 30, 60, 90, 180],
        default: 30,
        stickToMarkers: true
    },
    expanded: {
        type: OptionType.BOOLEAN,
        description: "Show the folded DMs.",
        default: false,
        hidden: true
    }
});

function isQuiet(id: string, cutoff: number, selected: string | undefined) {
    if (id === selected || ReadStateStore.hasUnread(id)) return false;
    const last = ChannelStore.getChannel(id)?.lastMessageId ?? ReadStateStore.lastMessageId(id);
    return !last || SnowflakeUtils.extractTimestamp(last) < cutoff;
}

function quietIds(ids: string[]) {
    const cutoff = Date.now() - settings.store.days * 86_400_000;
    const selected = SelectedChannelStore.getChannelId();
    return ids.filter(id => isQuiet(id, cutoff, selected));
}

function toggle() {
    settings.store.expanded = !settings.store.expanded;
    PrivateChannelSortStore.emitChange();
}

const Toggle = ErrorBoundary.wrap(({ className, iconClassName }: { className?: string; iconClassName?: string; }) => {
    const { expanded } = settings.use(KEYS);
    const count = useStateFromStores([PrivateChannelSortStore, ReadStateStore, SelectedChannelStore], () => quietIds(PrivateChannelSortStore.getPrivateChannelIds()).length);
    if (!count) return null;

    return (
        <Tooltip text={expanded ? `Fold ${count} quiet DMs` : `Show ${count} quiet DMs`}>
            {props => (
                <Clickable {...props} className={classes(className, cl("toggle"))} onClick={toggle} aria-label={expanded ? "Fold quiet DMs" : "Show quiet DMs"}>
                    <svg className={iconClassName} width={16} height={16} viewBox="0 0 24 24" fill="currentColor">
                        {expanded
                            ? <path d="M5.3 15.7a1 1 0 0 1 0-1.4l6-6a1 1 0 0 1 1.4 0l6 6a1 1 0 0 1-1.4 1.4L12 10.4l-5.3 5.3a1 1 0 0 1-1.4 0Z" />
                            : <path d="M5.3 8.3a1 1 0 0 1 1.4 0l5.3 5.3 5.3-5.3a1 1 0 1 1 1.4 1.4l-6 6a1 1 0 0 1-1.4 0l-6-6a1 1 0 0 1 0-1.4Z" />}
                    </svg>
                </Clickable>
            )}
        </Tooltip>
    );
}, { noop: true });

export default definePlugin({
    name: "QuietDMCollapse",
    description: "Folds DMs that have been quiet for a while out of the DM list. A button next to Direct Messages shows or hides them.",
    tags: ["Organisation", "Friends"],
    authors: [Devs.K3],
    settings,

    patches: [
        {
            find: "getMutablePrivateChannels(),",
            replacement: {
                match: /(?<=\{let \i=)\i\.\i\.getPrivateChannelIds\(\)(?=;return)/,
                replace: "$self.visibleIds($&)"
            }
        },
        {
            find: '#{intl::CREATE_MESSAGE}),tooltipPosition:"top"',
            replacement: {
                match: /(?<=children:\[)(?=\(0,\i\.jsx\)\(\i,\{className:\i\(\)\((\i\.\i),\i\.\i\),iconClassName:(\i\.\i)\}\))/,
                replace: "$self.renderToggle($1,$2),"
            }
        }
    ],

    visibleIds(ids: string[]) {
        if (settings.store.expanded) return ids;
        const quiet = new Set(quietIds(ids));
        return quiet.size ? ids.filter(id => !quiet.has(id)) : ids;
    },

    renderToggle(className: string, iconClassName: string) {
        return <Toggle key="vc-quietdmcollapse" className={className} iconClassName={iconClassName} />;
    }
});
