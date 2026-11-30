/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { Heading } from "@components/Heading";
import { Paragraph } from "@components/Paragraph";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { Margins } from "@utils/margins";
import definePlugin from "@utils/types";
import { chooseFile } from "@utils/web";
import type { RenderModalProps } from "@vencord/discord-types";
import { Modal, openModal, useState } from "@webpack/common";
import { strFromU8, unzipSync } from "fflate";

const cl = classNameFactory("vc-datapackage-");

interface Stats {
    total: number;
    words: number;
    first: number;
    years: [string, number][];
    hours: number[];
    channels: [string, number][];
}

interface Row {
    time: number;
    text: string;
}

function parseTime(raw: string) {
    const iso = raw.trim().replace(" ", "T");
    const t = Date.parse(/[zZ]|[+-]\d\d:?\d\d$/.test(iso) ? iso : `${iso}Z`);
    return isNaN(t) ? null : t;
}

function parseCsv(text: string) {
    const rows: string[][] = [];
    let row: string[] = [];
    let field = "";
    let quoted = false;
    for (let i = 0; i < text.length; i++) {
        const c = text[i];
        if (quoted) {
            if (c === "\"" && text[i + 1] === "\"") { field += "\""; i++; }
            else if (c === "\"") quoted = false;
            else field += c;
        } else if (c === "\"") quoted = true;
        else if (c === ",") { row.push(field); field = ""; }
        else if (c === "\n") { row.push(field.replace(/\r$/, "")); rows.push(row); row = []; field = ""; }
        else field += c;
    }
    if (field || row.length) rows.push([...row, field]);
    return rows;
}

function readMessages(name: string, data: Uint8Array): Row[] {
    const text = strFromU8(data);
    if (name.endsWith(".json")) {
        const list = JSON.parse(text) as { Timestamp?: string; Contents?: string; }[];
        return list.flatMap(m => {
            const time = m.Timestamp ? parseTime(m.Timestamp) : null;
            return time === null ? [] : [{ time, text: m.Contents ?? "" }];
        });
    }
    const [header, ...rows] = parseCsv(text);
    const at = header?.findIndex(h => /timestamp/i.test(h)) ?? -1;
    const content = header?.findIndex(h => /contents/i.test(h)) ?? -1;
    if (at < 0) return [];
    return rows.flatMap(r => {
        const time = r[at] ? parseTime(r[at]) : null;
        return time === null ? [] : [{ time, text: content >= 0 ? r[content] ?? "" : "" }];
    });
}

function channelName(info: { name?: string; guild?: { name?: string; }; recipients?: unknown[]; } | undefined, fallback: string | undefined) {
    if (fallback) return fallback;
    if (!info) return "Unknown chat";
    if (info.guild?.name) return `#${info.name ?? "channel"} in ${info.guild.name}`;
    return info.name || "Direct message";
}

async function analyze(file: File): Promise<Stats> {
    const files = unzipSync(new Uint8Array(await file.arrayBuffer()), {
        filter: f => /^messages\//i.test(f.name) && /(messages\.(json|csv)|channel\.json|index\.json)$/i.test(f.name)
    });
    const names = Object.keys(files);
    const indexName = names.find(n => /^messages\/index\.json$/i.test(n));
    const index = indexName ? JSON.parse(strFromU8(files[indexName])) as Record<string, string | null> : {};

    const years = new Map<string, number>();
    const hours = Array(24).fill(0);
    const channels: [string, number][] = [];
    let total = 0;
    let words = 0;
    let first = Infinity;

    for (const name of names) {
        const match = name.match(/^messages\/c?(\d+)\/messages\.(json|csv)$/i);
        if (!match) continue;
        const rows = readMessages(name, files[name]);
        if (!rows.length) continue;
        const infoName = names.find(n => n.toLowerCase() === name.toLowerCase().replace(/messages\.(json|csv)$/, "channel.json"));
        const info = infoName ? JSON.parse(strFromU8(files[infoName])) : undefined;
        channels.push([channelName(info, index[match[1]] ?? undefined), rows.length]);
        for (const { time, text } of rows) {
            const date = new Date(time);
            total++;
            words += text.split(/\s+/).filter(Boolean).length;
            first = Math.min(first, time);
            hours[date.getHours()]++;
            years.set(String(date.getFullYear()), (years.get(String(date.getFullYear())) ?? 0) + 1);
        }
    }

    if (!total) throw new Error("no messages");
    return {
        total,
        words,
        first,
        years: [...years].sort(([a], [b]) => a.localeCompare(b)),
        hours,
        channels: channels.sort(([, a], [, b]) => b - a).slice(0, 15)
    };
}

function Bars({ rows }: { rows: [string, number][]; }) {
    const max = Math.max(...rows.map(([, n]) => n), 1);
    return (
        <div className={cl("bars")}>
            {rows.map(([label, n]) => (
                <div key={label} className={cl("bar-row")}>
                    <span className={cl("bar-label")}>{label}</span>
                    <div className={cl("bar-track")}><div className={cl("bar")} style={{ width: `${n / max * 100}%` }} /></div>
                    <span className={cl("bar-value")}>{n.toLocaleString()}</span>
                </div>
            ))}
        </div>
    );
}

function ViewerModal({ modalProps }: { modalProps: RenderModalProps; }) {
    const [state, setState] = useState<"idle" | "loading" | "error" | Stats>("idle");

    const pick = async () => {
        const file = await chooseFile("application/zip,.zip");
        if (!file) return;
        setState("loading");
        try {
            setState(await analyze(file));
        } catch {
            setState("error");
        }
    };

    const stats = typeof state === "object" ? state : null;
    const busiest = stats ? stats.hours.indexOf(Math.max(...stats.hours)) : 0;

    return (
        <Modal
            {...modalProps}
            size="md"
            title="Data package viewer"
            subtitle="Request your data in Settings › Data & Privacy, then open the zip Discord emails you. It's read on this computer only."
            actions={[
                { text: stats ? "Open another" : "Choose zip file", variant: "primary", disabled: state === "loading", onClick: pick },
                { text: "Close", variant: "secondary", onClick: modalProps.onClose }
            ]}
        >
            {state === "loading" && <Paragraph>Reading your messages. Big packages can take a minute…</Paragraph>}
            {state === "error" && <Paragraph>Couldn't find any messages in that file. Make sure it's the package.zip from Discord.</Paragraph>}
            {stats && (
                <>
                    <div className={cl("title")}>{stats.total.toLocaleString()} messages</div>
                    <Paragraph className={Margins.bottom16}>
                        {stats.words.toLocaleString()} words since {new Date(stats.first).toLocaleDateString(undefined, { year: "numeric", month: "long", day: "numeric" })}. You write most around {new Intl.DateTimeFormat(undefined, { hour: "numeric" }).format(new Date(2000, 0, 1, busiest))}.
                    </Paragraph>
                    <Heading className={Margins.bottom8}>By year</Heading>
                    <Bars rows={stats.years} />
                    <Heading className={Margins.top16}>Where you talk most</Heading>
                    <Bars rows={stats.channels} />
                </>
            )}
        </Modal>
    );
}

export default definePlugin({
    name: "DataPackageViewer",
    description: "Opens the data package you can request from Discord and shows stats about your messages, all on your own computer.",
    tags: ["Utility", "Fun"],
    authors: [Devs.K3],

    toolboxActions: {
        "Data package viewer": () => openModal(props => <ViewerModal modalProps={props} />)
    }
});
