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
import { TextInput, useEffect, zustandCreate } from "@webpack/common";
import type { ComponentType } from "react";

const cl = classNameFactory("vc-auditlogsearch-");

interface QueryStore {
    <T>(selector: (state: { query: string; }) => T): T;
    setState(state: { query: string; }): void;
}

const useQuery: QueryStore = proxyLazy(() => zustandCreate(() => ({ query: "" })));

function textOf(value: unknown, depth = 0): string {
    if (value == null || depth > 3) return "";
    if (typeof value === "string" || typeof value === "number") return String(value);
    if (Array.isArray(value)) return value.map(v => textOf(v, depth + 1)).join(" ");
    if (typeof value === "object") return Object.values(value).map(v => textOf(v, depth + 1)).join(" ");
    return "";
}

const FilterBox = ErrorBoundary.wrap(() => {
    const query = useQuery(s => s.query);
    useEffect(() => () => useQuery.setState({ query: "" }), []);

    return (
        <div className={cl("box")}>
            <TextInput value={query} onChange={(query: string) => useQuery.setState({ query })} placeholder="Search names, reasons and changes" />
        </div>
    );
}, { noop: true });

const FilteredList = ErrorBoundary.wrap(({ List, logs, ...props }: { List: ComponentType<{ logs: unknown[]; }>; logs: unknown[]; }) => {
    const query = useQuery(s => s.query.trim().toLowerCase());
    const words = query.split(/\s+/).filter(Boolean);
    const shown = words.length ? logs.filter(log => {
        const text = textOf(log).toLowerCase();
        return words.every(w => text.includes(w));
    }) : logs;
    return <List {...props} logs={shown} />;
});

export default definePlugin({
    name: "AuditLogSearch",
    description: "Adds a search box to the server audit log that filters entries by names, reasons and changed values.",
    tags: ["Servers", "Utility"],
    authors: [Devs.K3],

    patches: [
        {
            find: "#{intl::GUILD_SETTINGS_FILTER_ACTION}",
            replacement: [
                {
                    match: /(?<=onSelectionChange:this\.handleFilterActionChange,selectionMode:"single"\}\))(?=\]\}\))/,
                    replace: ",$self.renderFilter()"
                },
                {
                    match: /(?<=\(0,\i\.jsx\)\()(\i),\{(?=logs:\i,guildId:)/,
                    replace: "$self.FilteredList,{List:$1,"
                }
            ]
        }
    ],

    FilteredList,

    renderFilter() {
        return <FilterBox key="vc-auditlogsearch" />;
    }
});
