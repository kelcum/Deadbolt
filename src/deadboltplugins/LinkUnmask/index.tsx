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

const cl = classNameFactory("vc-linkunmask-");
const MASKED_RE = /\[([^[\]]+)\]\(\s*<?(https?:\/\/[^\s)>]+)>?(?:\s+"[^"]*")?\s*\)/g;

const settings = definePluginSettings({
    fullUrl: {
        type: OptionType.BOOLEAN,
        description: "Show the whole address instead of just the site.",
        default: false
    },
    onlyMismatched: {
        type: OptionType.BOOLEAN,
        description: "Skip links whose text already names the site they go to.",
        default: true
    }
});

function unmask(content: string) {
    const { fullUrl, onlyMismatched } = settings.store;
    const links = new Map<string, string>();
    for (const [, text, href] of content.matchAll(MASKED_RE)) {
        const url = URL.parse(href);
        if (!url) continue;
        const host = url.hostname.replace(/^www\./, "");
        if (onlyMismatched && text.toLowerCase().includes(host)) continue;
        links.set(text.trim(), fullUrl ? url.href : host);
    }
    return [...links];
}

function Unmasked({ message }: { message: Message; }) {
    const links = unmask(message.content);
    if (!links.length) return null;

    return (
        <div className={cl("list")}>
            {links.map(([text, target]) => (
                <div key={text} className={cl("row")}>
                    <span className={cl("text")}>{text}</span> goes to <span className={cl("target")}>{target}</span>
                </div>
            ))}
        </div>
    );
}

const SafeUnmasked = ErrorBoundary.wrap(Unmasked, { noop: true });

export default definePlugin({
    name: "LinkUnmask",
    description: "Shows where each masked link really goes under the message, so link text can't hide the destination.",
    tags: ["Privacy", "Chat"],
    authors: [Devs.K3],
    settings,

    renderMessageAccessory: props => props.isMessageSnapshot ? null : <SafeUnmasked message={props.message} />
});
