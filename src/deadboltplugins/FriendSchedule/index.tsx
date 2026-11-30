/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import * as DataStore from "@api/DataStore";
import ErrorBoundary from "@components/ErrorBoundary";
import { Text } from "@components/Text";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import definePlugin from "@utils/types";
import { findComponentByCodeLazy } from "@webpack";
import { PresenceStore, RelationshipStore } from "@webpack/common";

const cl = classNameFactory("vc-friendschedule-");
const Section = findComponentByCodeLazy("headingVariant:", '"section"', "headingIcon:");
const STORE_KEY = "FriendSchedule_hours";
const MIN_MINUTES = 300;

type Hours = number[];

let hours: Record<string, Hours> = {};
const onlineSince = new Map<string, number>();

function addSession(userId: string, from: number, to: number) {
    if (to - from < 60_000) return;
    const buckets = hours[userId] ?? Array(24).fill(0);
    for (let t = from; t < to;) {
        const date = new Date(t);
        const next = new Date(date.getFullYear(), date.getMonth(), date.getDate(), date.getHours() + 1).getTime();
        const end = Math.min(next, to);
        buckets[date.getHours()] += (end - t) / 60_000;
        t = end;
    }
    hours[userId] = buckets;
}

function flush(userId: string) {
    const since = onlineSince.get(userId);
    if (since === undefined) return;
    onlineSince.delete(userId);
    addSession(userId, since, Date.now());
    void DataStore.set(STORE_KEY, hours);
}

function ranges(buckets: Hours) {
    const max = Math.max(...buckets);
    const busy = buckets.map(m => m >= max * 0.5);
    if (busy.every(Boolean)) return null;
    const out: [number, number][] = [];
    for (let h = 0; h < 24; h++) {
        if (!busy[h] || busy[(h + 23) % 24]) continue;
        let length = 1;
        while (busy[(h + length) % 24]) length++;
        out.push([h, (h + length) % 24]);
    }
    return out;
}

function hourLabel(hour: number) {
    return new Intl.DateTimeFormat(undefined, { hour: "numeric" }).format(new Date(2000, 0, 1, hour));
}

const ScheduleSection = ErrorBoundary.wrap(({ userId, isSideBar }: { userId: string; isSideBar: boolean; }) => {
    const buckets = hours[userId];
    if (!buckets || !RelationshipStore.isFriend(userId)) return null;
    const total = buckets.reduce((a, b) => a + b, 0);
    if (total < MIN_MINUTES) return null;
    const max = Math.max(...buckets);

    return (
        <Section
            heading="Usually Online"
            headingVariant={isSideBar ? "text-xs/semibold" : "text-xs/medium"}
            headingColor={isSideBar ? "text-strong" : "text-default"}
        >
            <Text size="sm">{ranges(buckets)?.map(([a, b]) => `${hourLabel(a)} to ${hourLabel(b)}`).join(", ") ?? "Around the clock"}, your time</Text>
            <div className={cl("bars")}>
                {buckets.map((m, h) => <div key={h} className={cl("bar")} style={{ height: `${m / max * 100}%` }} title={`${hourLabel(h)}: ${Math.round(m / 60)}h seen`} />)}
            </div>
            <div className={cl("axis")}><span>{hourLabel(0)}</span><span>{hourLabel(12)}</span><span>{hourLabel(23)}</span></div>
        </Section>
    );
}, { noop: true });

export default definePlugin({
    name: "FriendSchedule",
    description: "Learns when your friends are usually online, from what Discord shows while you're connected, and shows it on their profile.",
    tags: ["Friends"],
    authors: [Devs.K3],

    renderProfileSection: {
        render: ScheduleSection,
        priority: 0
    },

    flux: {
        PRESENCE_UPDATES({ updates }: { updates: { user: { id: string; }; status: string; }[]; }) {
            for (const { user, status } of updates) {
                if (!RelationshipStore.isFriend(user.id)) continue;
                if (status === "offline") flush(user.id);
                else if (!onlineSince.has(user.id)) onlineSince.set(user.id, Date.now());
            }
        }
    },

    async start() {
        hours = await DataStore.get<Record<string, Hours>>(STORE_KEY) ?? {};
        for (const id of RelationshipStore.getFriendIDs()) {
            if (PresenceStore.getStatus(id) !== "offline") onlineSince.set(id, Date.now());
        }
    },

    stop() {
        for (const id of [...onlineSince.keys()]) flush(id);
    }
});
