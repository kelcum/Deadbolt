/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { Paragraph } from "@components/Paragraph";
import { resolveUserTimezone } from "@equicordplugins/timezones";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { openPrivateChannel } from "@utils/discord";
import { useFixedTimer } from "@utils/react";
import definePlugin from "@utils/types";
import type { RenderModalProps } from "@vencord/discord-types";
import { Clickable, IconUtils, Modal, openModal, RelationshipStore, TextInput, UserStore, useState } from "@webpack/common";

const cl = classNameFactory("vc-worldclock-");

function offsetMinutes(timeZone: string, now: Date) {
    const parts = new Intl.DateTimeFormat("en-US", { timeZone, hourCycle: "h23", year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "numeric" }).formatToParts(now);
    const get = (type: string) => Number(parts.find(p => p.type === type)?.value);
    return (Date.UTC(get("year"), get("month") - 1, get("day"), get("hour"), get("minute")) - now.getTime()) / 60_000;
}

function ClockModal({ modalProps }: { modalProps: RenderModalProps; }) {
    useFixedTimer({ interval: 30_000 });
    const [query, setQuery] = useState("");
    const now = new Date();
    const mine = -now.getTimezoneOffset();

    const rows = RelationshipStore.getFriendIDs()
        .map(id => ({ id, user: UserStore.getUser(id), timeZone: resolveUserTimezone(id) }))
        .filter(r => r.user && r.timeZone)
        .map(r => ({ ...r, name: RelationshipStore.getNickname(r.id) ?? r.user.globalName ?? r.user.username, offset: offsetMinutes(r.timeZone as string, now) }))
        .filter(r => `${r.name} ${r.user.username} ${r.timeZone}`.toLowerCase().includes(query.trim().toLowerCase()))
        .sort((a, b) => a.offset - b.offset || a.name.localeCompare(b.name));

    return (
        <Modal
            {...modalProps}
            size="sm"
            title="World clock"
            subtitle="The local time of friends who have a time zone set in the Timezones plugin."
            actions={[{ text: "Close", variant: "primary", onClick: modalProps.onClose }]}
        >
            <TextInput value={query} onChange={setQuery} placeholder="Search friends" autoFocus />
            {rows.length
                ? <div className={cl("list")}>{rows.map(r => {
                    const diff = (r.offset - mine) / 60;
                    const time = new Intl.DateTimeFormat(undefined, { weekday: "short", hour: "numeric", minute: "2-digit", timeZone: r.timeZone as string }).format(now);
                    return (
                        <Clickable key={r.id} className={cl("row")} onClick={() => { modalProps.onClose(); openPrivateChannel(r.id); }}>
                            <img className={cl("icon")} src={IconUtils.getUserAvatarURL(r.user, false, 64)} alt="" />
                            <div className={cl("main")}>
                                <div className={cl("title")}>{r.name}</div>
                                <div className={cl("sub")}>{r.timeZone} · {diff === 0 ? "same as you" : `${diff > 0 ? "+" : ""}${diff}h from you`}</div>
                            </div>
                            <div className={cl("title")}>{time}</div>
                        </Clickable>
                    );
                })}</div>
                : <Paragraph>No friends with a time zone yet. Right click someone and set their time zone with the Timezones plugin.</Paragraph>}
        </Modal>
    );
}

export default definePlugin({
    name: "WorldClock",
    description: "Shows the local time of every friend who has a time zone set, sorted from earliest to latest.",
    tags: ["Friends", "Utility"],
    authors: [Devs.K3],
    dependencies: ["Timezones"],

    toolboxActions: {
        "World clock": () => openModal(props => <ClockModal modalProps={props} />)
    }
});
