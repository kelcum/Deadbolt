/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import ErrorBoundary from "@components/ErrorBoundary";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { proxyLazy } from "@utils/lazy";
import definePlugin from "@utils/types";
import type { Message } from "@vencord/discord-types";
import { TextInput, useEffect, zustandCreate } from "@webpack/common";

const cl = classNameFactory("vc-pinssearch-");

interface QueryStore {
    <T>(selector: (state: { query: string; }) => T): T;
    getState(): { query: string; };
    setState(state: { query: string; }): void;
}

const useQuery: QueryStore = proxyLazy(() => zustandCreate(() => ({ query: "" })));

function matches(message: Message, words: string[]) {
    const { author } = message;
    const haystack = [message.content, author.username, author.globalName ?? "", ...message.attachments.map(a => a.filename), ...message.embeds.flatMap(e => [e.rawTitle ?? "", e.rawDescription ?? ""])]
        .join("\n")
        .toLowerCase();
    return words.every(w => haystack.includes(w));
}

const SearchBox = ErrorBoundary.wrap(() => {
    const query = useQuery(s => s.query);
    useEffect(() => () => useQuery.setState({ query: "" }), []);

    return (
        <div className={cl("box")}>
            <TextInput value={query} onChange={(query: string) => useQuery.setState({ query })} placeholder="Search pins" autoFocus />
        </div>
    );
}, { noop: true });

export default definePlugin({
    name: "PinsSearch",
    description: "Adds a search box to the pinned messages popout that filters pins by text, author and file name.",
    tags: ["Chat", "Utility"],
    authors: [Devs.K3],

    patches: [
        {
            find: "#{intl::NO_PINS_IN_CHANNEL}",
            replacement: [
                {
                    match: /#{intl::PINNED_MESSAGES}\)\}\)(?=\])/,
                    replace: "$&,$self.renderSearch()"
                },
                {
                    match: /(?<=children:\[)(\i)(?=\.map\(\i=>\(0,\i\.jsx\)\(\i,\{message:\i,channel:\i,onJump:\i\},\i\.id\)\))/,
                    replace: "$self.useFiltered($1)"
                }
            ]
        }
    ],

    renderSearch() {
        return <SearchBox key="vc-pinssearch" />;
    },

    useFiltered(pins: Message[]) {
        const query = useQuery(s => s.query.trim().toLowerCase());
        if (!query) return pins;
        const words = query.split(/\s+/);
        return pins.filter(p => matches(p, words));
    }
});
