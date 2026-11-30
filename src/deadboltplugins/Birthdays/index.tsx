/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import * as DataStore from "@api/DataStore";
import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import ErrorBoundary from "@components/ErrorBoundary";
import { Heading } from "@components/Heading";
import { Paragraph } from "@components/Paragraph";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { openPrivateChannel } from "@utils/discord";
import { Margins } from "@utils/margins";
import definePlugin, { OptionType } from "@utils/types";
import type { RenderModalProps, User } from "@vencord/discord-types";
import { IconUtils, Menu, Modal, openModal, RelationshipStore, Select, Tooltip, UserStore, useState } from "@webpack/common";

const cl = classNameFactory("vc-birthdays-");
const DATES_KEY = "Birthdays_dates";
const NOTIFIED_KEY = "Birthdays_notified";
const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const MONTH_DAYS = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

interface Birthday {
    month: number;
    day: number;
}

interface Notified {
    day: string;
    ids: string[];
}

const settings = definePluginSettings({
    notify: {
        type: OptionType.BOOLEAN,
        description: "Send a notification on someone's birthday.",
        default: true
    },
    cake: {
        type: OptionType.BOOLEAN,
        description: "Show a cake next to their name in chat on their birthday.",
        default: true
    },
    anniversaries: {
        type: OptionType.BOOLEAN,
        description: "Also notify you on the day you became friends with someone, every year.",
        default: false
    }
});

let dates: Record<string, Birthday> = {};
let notified: Notified = { day: "", ids: [] };
let timer: ReturnType<typeof setInterval> | undefined;

function isLeap(year: number) {
    return year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
}

function isToday({ month, day }: Birthday, now = new Date()) {
    if (month === 1 && day === 29 && !isLeap(now.getFullYear())) return now.getMonth() === 1 && now.getDate() === 28;
    return now.getMonth() === month && now.getDate() === day;
}

function daysUntil({ month, day }: Birthday) {
    const now = new Date();
    const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
    let next = new Date(today.getFullYear(), month, day);
    if (next < today) next = new Date(today.getFullYear() + 1, month, day);
    return Math.round((next.getTime() - today.getTime()) / 86_400_000);
}

function nameOf(userId: string) {
    const user = UserStore.getUser(userId);
    return RelationshipStore.getNickname(userId) ?? user?.globalName ?? user?.username ?? "Someone";
}

function setBirthday(userId: string, birthday: Birthday | null) {
    const next = { ...dates };
    if (birthday) next[userId] = birthday;
    else delete next[userId];
    dates = next;
    void DataStore.set(DATES_KEY, dates);
    check();
}

function notify(userId: string, body: string) {
    const user = UserStore.getUser(userId);
    showNotification({
        title: nameOf(userId),
        body,
        icon: user ? IconUtils.getUserAvatarURL(user, false, 128) : undefined,
        onClick: () => openPrivateChannel(userId)
    });
}

function check() {
    const now = new Date();
    const day = now.toDateString();
    if (notified.day !== day) notified = { day, ids: [] };
    const fresh: string[] = [];

    if (settings.store.notify) {
        for (const [userId, birthday] of Object.entries(dates)) {
            if (!isToday(birthday, now) || notified.ids.includes(userId)) continue;
            fresh.push(userId);
            notify(userId, "It's their birthday today. 🎂");
        }
    }

    if (settings.store.anniversaries) {
        for (const [userId, since] of Object.entries(RelationshipStore.getSinces())) {
            const key = `friend:${userId}`;
            if (!RelationshipStore.isFriend(userId) || notified.ids.includes(key)) continue;
            const start = new Date(since);
            const years = now.getFullYear() - start.getFullYear();
            if (years < 1 || !isToday({ month: start.getMonth(), day: start.getDate() }, now)) continue;
            fresh.push(key);
            notify(userId, `You've been friends for ${years} ${years === 1 ? "year" : "years"} today.`);
        }
    }

    if (!fresh.length) return;
    notified = { day, ids: [...notified.ids, ...fresh] };
    void DataStore.set(NOTIFIED_KEY, notified);
}

function BirthdayModal({ modalProps, user }: { modalProps: RenderModalProps; user: User; }) {
    const current = dates[user.id];
    const [month, setMonth] = useState(current?.month ?? new Date().getMonth());
    const [day, setDay] = useState(current?.day ?? 1);
    const safeDay = Math.min(day, MONTH_DAYS[month]);

    const actions = [
        { text: "Save", variant: "primary" as const, onClick: () => { setBirthday(user.id, { month, day: safeDay }); modalProps.onClose(); } },
        ...current ? [{ text: "Remove", variant: "secondary" as const, onClick: () => { setBirthday(user.id, null); modalProps.onClose(); } }] : []
    ];

    return (
        <Modal {...modalProps} size="sm" title={`${nameOf(user.id)}'s birthday`} subtitle="Saved only on this device. Nobody else can see it." actions={actions}>
            <Heading className={Margins.bottom8}>Month and day</Heading>
            <div className={cl("pickers")}>
                <Select
                    options={MONTHS.map((label, value) => ({ label, value }))}
                    select={setMonth}
                    isSelected={v => v === month}
                    serialize={String}
                />
                <Select
                    options={Array.from({ length: MONTH_DAYS[month] }, (_, i) => ({ label: String(i + 1), value: i + 1 }))}
                    select={setDay}
                    isSelected={v => v === safeDay}
                    serialize={String}
                />
            </div>
        </Modal>
    );
}

function UpcomingModal({ modalProps }: { modalProps: RenderModalProps; }) {
    const rows = Object.entries(dates).sort(([, a], [, b]) => daysUntil(a) - daysUntil(b));

    return (
        <Modal
            {...modalProps}
            size="sm"
            title="Upcoming birthdays"
            subtitle="Right click someone and pick Set Birthday to add them."
            actions={[{ text: "Close", variant: "primary", onClick: modalProps.onClose }]}
        >
            {rows.length
                ? <div className={cl("list")}>{rows.map(([userId, birthday]) => {
                    const user = UserStore.getUser(userId);
                    const days = daysUntil(birthday);
                    return (
                        <div key={userId} className={cl("row")}>
                            <img className={cl("avatar")} src={user ? IconUtils.getUserAvatarURL(user, false, 64) : IconUtils.getDefaultAvatarURL(userId)} alt="" />
                            <span className={cl("name")}>{nameOf(userId)}</span>
                            <span className={cl("when")}>{MONTHS[birthday.month].slice(0, 3)} {birthday.day} · {days === 0 ? "today 🎂" : days === 1 ? "tomorrow" : `in ${days} days`}</span>
                        </div>
                    );
                })}</div>
                : <Paragraph>No birthdays saved yet.</Paragraph>}
        </Modal>
    );
}

const Cake = ErrorBoundary.wrap(({ userId }: { userId: string; }) => {
    const birthday = dates[userId];
    if (!settings.store.cake || !birthday || !isToday(birthday)) return null;
    return (
        <Tooltip text="It's their birthday today">
            {props => <span {...props} className={cl("cake")}>🎂</span>}
        </Tooltip>
    );
}, { noop: true });

const userMenu: NavContextMenuPatchCallback = (children, { user }: { user?: User; }) => {
    if (!user || user.bot || user.id === UserStore.getCurrentUser().id) return;
    const birthday = dates[user.id];

    children.push(
        <Menu.MenuItem
            id="vc-birthdays-set"
            label={birthday ? `Birthday: ${MONTHS[birthday.month]} ${birthday.day}` : "Set Birthday"}
            action={() => openModal(props => <BirthdayModal modalProps={props} user={user} />)}
        />
    );
};

export default definePlugin({
    name: "Birthdays",
    description: "Save your friends' birthdays on this device, get a reminder on the day and see a cake next to their name in chat.",
    tags: ["Friends", "Notifications"],
    authors: [Devs.K3],
    dependencies: ["MessageDecorationsAPI"],
    settings,

    contextMenus: {
        "user-context": userMenu
    },

    toolboxActions: {
        "Upcoming birthdays": () => openModal(props => <UpcomingModal modalProps={props} />)
    },

    renderMessageDecoration: ({ message }) => <Cake userId={message.author.id} />,

    async start() {
        dates = await DataStore.get<Record<string, Birthday>>(DATES_KEY) ?? {};
        notified = await DataStore.get<Notified>(NOTIFIED_KEY) ?? { day: "", ids: [] };
        check();
        timer = setInterval(check, 15 * 60_000);
    },

    stop() {
        if (timer !== undefined) {
            clearInterval(timer);
            timer = undefined;
        }
        dates = {};
    }
});
