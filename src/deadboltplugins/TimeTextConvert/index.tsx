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
import type { Message } from "@vencord/discord-types";

const cl = classNameFactory("vc-timetext");

const ZONES: Record<string, number> = {
    UTC: 0, GMT: 0, WET: 0, BST: 60, IST: 330, CET: 60, CEST: 120, EET: 120, EEST: 180, MSK: 180,
    EST: -300, EDT: -240, CST: -360, CDT: -300, MST: -420, MDT: -360, PST: -480, PDT: -420, AKST: -540, AKDT: -480, HST: -600,
    JST: 540, KST: 540, AEST: 600, AEDT: 660, ACST: 570, AWST: 480, NZST: 720, NZDT: 780, SGT: 480, HKT: 480
};

const TIME = new RegExp(`\\b(\\d{1,2})(?::(\\d{2}))?\\s?(am|pm|a\\.m\\.|p\\.m\\.)?\\s?(${Object.keys(ZONES).join("|")})(?:([+-])(\\d{1,2}))?\\b`, "gi");

interface Found {
    text: string;
    at: Date;
}

function find(content: string) {
    const found: Found[] = [];
    const clean = content.replace(/```[\s\S]*?```|`[^`\n]*`|https?:\/\/\S+/g, " ");
    for (const m of clean.matchAll(TIME)) {
        const [text, h, min, half, zone, sign, extra] = m;
        let hour = Number(h);
        const minute = Number(min ?? 0);
        const meridiem = half?.[0].toLowerCase();
        if (!min && !half && !sign) continue;
        if (minute > 59 || (meridiem ? hour < 1 || hour > 12 : hour > 23)) continue;
        if (meridiem === "p" && hour < 12) hour += 12;
        if (meridiem === "a" && hour === 12) hour = 0;

        const offset = ZONES[zone.toUpperCase()] + (sign ? (sign === "-" ? -1 : 1) * Number(extra) * 60 : 0);
        const now = new Date();
        const at = new Date(Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate(), hour, minute) - offset * 60_000);
        if (offset === -at.getTimezoneOffset()) continue;
        found.push({ text: text.trim(), at });
    }
    return found.slice(0, 4);
}

function TimeLine({ message }: { message: Message; }) {
    if (!message.content) return null;
    const found = find(message.content);
    if (!found.length) return null;
    const format = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" });
    return (
        <div className={cl()}>
            🕒 {found.map(f => `${f.text} is ${format.format(f.at)} for you`).join(" · ")}
        </div>
    );
}

const SafeTimeLine = ErrorBoundary.wrap(TimeLine, { noop: true });

export default definePlugin({
    name: "TimeTextConvert",
    description: "When someone writes a time with a time zone, like 5pm EST or 17:00 CET, shows what time that is for you under the message.",
    tags: ["Chat", "Utility"],
    authors: [Devs.K3],

    renderMessageAccessory: props => props.isMessageSnapshot ? null : <SafeTimeLine message={props.message} />
});
