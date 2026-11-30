/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import ErrorBoundary from "@components/ErrorBoundary";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import definePlugin from "@utils/types";
import { Tooltip } from "@webpack/common";

import { useHistory } from "../ProfileHistory";

const cl = classNameFactory("vc-namehistoryinchat-");

const EarlierNames = ErrorBoundary.wrap(({ userId }: { userId: string; }) => {
    const names = useHistory(s => [...new Set((s.changes[userId] ?? []).filter(c => c.field !== "avatar" && c.from).reverse().map(c => c.from))].join("\n"));
    if (!names) return null;

    return (
        <Tooltip text={`Earlier names:\n${names}`} tooltipContentClassName={cl("tooltip")}>
            {props => (
                <span {...props} className={cl("icon")} aria-label={`Earlier names: ${names.replaceAll("\n", ", ")}`}>
                    <svg width={14} height={14} viewBox="0 0 24 24" fill="currentColor">
                        <path d="M12 2a10 10 0 1 0 10 10A10 10 0 0 0 12 2Zm1 10.6V7a1 1 0 0 0-2 0v6a1 1 0 0 0 .3.7l3.5 3.5a1 1 0 0 0 1.4-1.4Z" />
                    </svg>
                </span>
            )}
        </Tooltip>
    );
}, { noop: true });

export default definePlugin({
    name: "NameHistoryInChat",
    description: "Shows a small clock next to names in chat when someone used other names before. Hover it to see them. Uses what ProfileHistory remembered.",
    tags: ["Chat", "Friends"],
    authors: [Devs.K3],
    dependencies: ["ProfileHistory", "MessageDecorationsAPI"],

    renderMessageDecoration: ({ message }) => <EarlierNames userId={message.author.id} />
});
