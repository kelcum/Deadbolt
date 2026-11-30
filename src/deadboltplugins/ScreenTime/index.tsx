/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import * as DataStore from "@api/DataStore";
import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { Heading } from "@components/Heading";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import definePlugin, { OptionType } from "@utils/types";
import type { RenderModalProps } from "@vencord/discord-types";
import { GuildStore, IconUtils, IdleStore, Modal, openModal, SelectedGuildStore, WindowStore } from "@webpack/common";

const cl = classNameFactory("vc-screentime-");
const STORE_KEY = "ScreenTime_days";
const TICK_SECONDS = 30;
const KEEP_DAYS = 60;

interface Day {
    total: number;
    places: Record<string, number>;
    warned?: true;
}

const settings = definePluginSettings({
    dailyLimit: {
        type: OptionType.SLIDER,
        description: "Remind you once you've spent this many minutes in Discord today. 0 turns the reminder off.",
        markers: [0, 30, 60, 120, 180, 240, 360],
        default: 0
    }
});

let days: Record<string, Day> = {};
let timer: ReturnType<typeof setInterval> | undefined;

function dayKey(date = new Date()) {
    return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

function formatTime(seconds: number) {
    const hours = Math.floor(seconds / 3600);
    const minutes = Math.floor(seconds % 3600 / 60);
    return hours ? `${hours}h ${minutes}m` : `${minutes}m`;
}

function tick() {
    if (!WindowStore.isFocused() || IdleStore.isIdle()) return;
    const key = dayKey();
    const day = days[key] ?? { total: 0, places: {} };
    const place = SelectedGuildStore.getGuildId() ?? "@me";
    day.total += TICK_SECONDS;
    day.places[place] = (day.places[place] ?? 0) + TICK_SECONDS;
    days[key] = day;

    const limit = settings.store.dailyLimit;
    if (limit && !day.warned && day.total >= limit * 60) {
        day.warned = true;
        showNotification({ title: "Time for a break?", body: `You've spent ${formatTime(day.total)} in Discord today.` });
    }

    const cutoff = dayKey(new Date(Date.now() - KEEP_DAYS * 86_400_000));
    for (const k of Object.keys(days)) if (k < cutoff) delete days[k];
    void DataStore.set(STORE_KEY, days);
}

function lastWeek() {
    return Array.from({ length: 7 }, (_, i) => {
        const date = new Date(Date.now() - (6 - i) * 86_400_000);
        return { date, total: days[dayKey(date)]?.total ?? 0 };
    });
}

function placeLabel(id: string) {
    if (id === "@me") return { name: "Direct messages", icon: undefined };
    const guild = GuildStore.getGuild(id);
    return { name: guild?.name ?? "A server you left", icon: guild?.icon ? IconUtils.getGuildIconURL({ id, icon: guild.icon, size: 48 }) : undefined };
}

function ScreenTimeModal({ modalProps }: { modalProps: RenderModalProps; }) {
    const today = days[dayKey()] ?? { total: 0, places: {} };
    const week = lastWeek();
    const max = Math.max(...week.map(d => d.total), 1);
    const average = week.reduce((sum, d) => sum + d.total, 0) / 7;
    const places = Object.entries(today.places).sort(([, a], [, b]) => b - a).slice(0, 8);

    return (
        <Modal
            {...modalProps}
            size="sm"
            title="Screen time"
            subtitle="Time with Discord focused and you not idle, counted on this device."
            actions={[{ text: "Close", variant: "primary", onClick: modalProps.onClose }]}
        >
            <div className={cl("total")}>{formatTime(today.total)}</div>
            <div className={cl("sub")}>today · {formatTime(average)} a day this week</div>
            <div className={cl("bars")}>
                {week.map(({ date, total }, i) => (
                    <div key={i} className={cl("bar", { today: i === 6 })} title={formatTime(total)}>
                        <div className={cl("fill")} style={{ height: `${total / max * 100}%` }} />
                        {date.toLocaleDateString(undefined, { weekday: "short" })}
                    </div>
                ))}
            </div>
            {places.length > 0 && <Heading>Where you spent it today</Heading>}
            {places.map(([id, seconds]) => {
                const { name, icon } = placeLabel(id);
                return (
                    <div key={id} className={cl("place")}>
                        {icon ? <img className={cl("icon")} src={icon} alt="" /> : <div className={cl("icon")} />}
                        <span>{name}</span>
                        <span>{formatTime(seconds)}</span>
                    </div>
                );
            })}
        </Modal>
    );
}

export default definePlugin({
    name: "ScreenTime",
    description: "Tracks how long you spend in Discord each day and where, with an optional daily reminder to take a break.",
    tags: ["Utility"],
    authors: [Devs.K3],
    settings,

    toolboxActions: {
        "Screen time": () => openModal(props => <ScreenTimeModal modalProps={props} />)
    },

    async start() {
        days = await DataStore.get<Record<string, Day>>(STORE_KEY) ?? {};
        timer = setInterval(tick, TICK_SECONDS * 1000);
    },

    stop() {
        if (timer !== undefined) {
            clearInterval(timer);
            timer = undefined;
        }
    }
});
