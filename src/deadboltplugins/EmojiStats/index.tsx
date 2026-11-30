/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import * as DataStore from "@api/DataStore";
import { Paragraph } from "@components/Paragraph";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import definePlugin from "@utils/types";
import type { RenderModalProps } from "@vencord/discord-types";
import { IconUtils, Modal, openModal, Select, UserStore, useState } from "@webpack/common";

const cl = classNameFactory("vc-emojistats-");
const STORE_KEY = "EmojiStats_counts";
const CUSTOM = /<(a?):(\w+):(\d+)>/g;
const UNICODE = /\p{Extended_Pictographic}(?:️|\p{Emoji_Modifier}|‍\p{Extended_Pictographic})*|\p{Regional_Indicator}{2}/gu;

interface Count {
    name: string;
    id?: string;
    animated?: boolean;
    sent: number;
    reacted: number;
}

type Sort = "total" | "sent" | "reacted";

let counts: Record<string, Count> = {};
let saveTimer: ReturnType<typeof setTimeout> | undefined;

function bump(key: string, base: Omit<Count, "sent" | "reacted">, field: "sent" | "reacted") {
    const entry = counts[key] ?? { ...base, sent: 0, reacted: 0 };
    entry[field]++;
    counts[key] = entry;
    if (saveTimer === undefined) saveTimer = setTimeout(() => {
        saveTimer = undefined;
        void DataStore.set(STORE_KEY, counts);
    }, 5000);
}

function StatsModal({ modalProps }: { modalProps: RenderModalProps; }) {
    const [sort, setSort] = useState<Sort>("total");
    const value = (c: Count) => sort === "total" ? c.sent + c.reacted : c[sort];
    const rows = Object.entries(counts).filter(([, c]) => value(c) > 0).sort(([, a], [, b]) => value(b) - value(a)).slice(0, 50);

    return (
        <Modal
            {...modalProps}
            size="md"
            title="Your emoji stats"
            subtitle="Emojis you used in messages and reactions since you turned this on."
            actions={[{ text: "Close", variant: "primary", onClick: modalProps.onClose }]}
        >
            <Select
                options={[{ label: "Messages and reactions", value: "total" }, { label: "Messages only", value: "sent" }, { label: "Reactions only", value: "reacted" }]}
                select={setSort}
                isSelected={v => v === sort}
                serialize={String}
            />
            {rows.length
                ? <div className={cl("list")}>{rows.map(([key, c], i) => (
                    <div key={key} className={cl("row")}>
                        <span className={cl("sub")}>{i + 1}</span>
                        {c.id
                            ? <img className={cl("icon")} src={IconUtils.getEmojiURL({ id: c.id, animated: !!c.animated, size: 48 })} alt={c.name} />
                            : <span className={cl("icon", "emoji")}>{c.name}</span>}
                        <div className={cl("main")}>
                            <div className={cl("title")}>{c.id ? `:${c.name}:` : c.name}</div>
                            <div className={cl("sub")}>{c.sent} in messages · {c.reacted} as reactions</div>
                        </div>
                        <div className={cl("title")}>{value(c)}</div>
                    </div>
                ))}</div>
                : <Paragraph>No emojis counted yet. Send a few and check back.</Paragraph>}
        </Modal>
    );
}

export default definePlugin({
    name: "EmojiStats",
    description: "Counts the emojis you use in messages and reactions and shows your favorites.",
    tags: ["Emotes", "Fun"],
    authors: [Devs.K3],

    toolboxActions: {
        "Emoji stats": () => openModal(props => <StatsModal modalProps={props} />)
    },

    flux: {
        MESSAGE_CREATE({ message, optimistic }: { message: { author?: { id: string; }; content?: string; }; optimistic?: boolean; }) {
            if (optimistic || !message.content || message.author?.id !== UserStore.getCurrentUser().id) return;
            for (const [, animated, name, id] of message.content.matchAll(CUSTOM)) bump(id, { name, id, animated: !!animated }, "sent");
            for (const [emoji] of message.content.replace(CUSTOM, "").matchAll(UNICODE)) bump(emoji, { name: emoji }, "sent");
        },
        MESSAGE_REACTION_ADD({ userId, emoji, optimistic }: { userId: string; emoji: { id: string | null; name: string; animated?: boolean; }; optimistic?: boolean; }) {
            if (optimistic || userId !== UserStore.getCurrentUser().id) return;
            if (emoji.id) bump(emoji.id, { name: emoji.name, id: emoji.id, animated: emoji.animated }, "reacted");
            else bump(emoji.name, { name: emoji.name }, "reacted");
        }
    },

    async start() {
        counts = await DataStore.get<Record<string, Count>>(STORE_KEY) ?? {};
    },

    stop() {
        if (saveTimer !== undefined) {
            clearTimeout(saveTimer);
            saveTimer = undefined;
            void DataStore.set(STORE_KEY, counts);
        }
    }
});
