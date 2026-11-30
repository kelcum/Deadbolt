/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import * as DataStore from "@api/DataStore";
import { Button } from "@components/Button";
import { Paragraph } from "@components/Paragraph";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { copyWithToast } from "@utils/discord";
import definePlugin from "@utils/types";
import type { RenderModalProps } from "@vencord/discord-types";
import { ChannelStore, Modal, moment, NavigationRouter, openModal, TextInput, useState } from "@webpack/common";

const cl = classNameFactory("vc-linkhistory-");
const STORE_KEY = "LinkHistory_links";
const MAX = 300;

interface Clicked {
    url: string;
    at: number;
    channelId?: string;
    messageId?: string;
}

let links: Clicked[] = [];

function onClick(e: MouseEvent) {
    if (!(e.target instanceof Element)) return;
    const anchor = e.target.closest("a[href]");
    if (!(anchor instanceof HTMLAnchorElement) || !/^https?:$/.test(anchor.protocol)) return;
    if (/^(?:canary\.|ptb\.)?discord\.com$/.test(anchor.hostname) && anchor.pathname.startsWith("/channels/")) return;
    const ids = anchor.closest("[id^='chat-messages-']")?.id.match(/^chat-messages-(\d+)-(\d+)$/);
    links = [{ url: anchor.href, at: Date.now(), channelId: ids?.[1], messageId: ids?.[2] }, ...links.filter(l => l.url !== anchor.href)].slice(0, MAX);
    void DataStore.set(STORE_KEY, links);
}

function jump({ channelId, messageId }: Clicked) {
    const channel = channelId && ChannelStore.getChannel(channelId);
    if (channel) NavigationRouter.transitionTo(`/channels/${channel.guild_id ?? "@me"}/${channel.id}/${messageId}`);
}

function HistoryModal({ modalProps }: { modalProps: RenderModalProps; }) {
    const [query, setQuery] = useState("");
    const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
    const rows = links.filter(l => words.every(w => l.url.toLowerCase().includes(w)));

    return (
        <Modal
            {...modalProps}
            size="md"
            title="Link history"
            subtitle="Links you opened from Discord on this device, newest first."
            actions={[
                { text: "Clear", variant: "secondary", disabled: !links.length, onClick: () => { links = []; void DataStore.del(STORE_KEY); modalProps.onClose(); } },
                { text: "Close", variant: "primary", onClick: modalProps.onClose }
            ]}
        >
            <TextInput value={query} onChange={setQuery} placeholder="Search links" autoFocus />
            {rows.length
                ? <div className={cl("list")}>{rows.map(l => {
                    const channel = l.channelId ? ChannelStore.getChannel(l.channelId) : undefined;
                    return (
                        <div key={l.url} className={cl("row")}>
                            <div className={cl("main")}>
                                <div className={cl("title")}>{l.url}</div>
                                <div className={cl("sub")}>{moment(l.at).fromNow()}{channel ? ` · ${channel.name ? `#${channel.name}` : "DM"}` : ""}</div>
                            </div>
                            {channel && l.messageId && <Button size="small" variant="secondary" onClick={() => { modalProps.onClose(); jump(l); }}>Jump</Button>}
                            <Button size="small" variant="secondary" onClick={() => copyWithToast(l.url)}>Copy</Button>
                        </div>
                    );
                })}</div>
                : <Paragraph>{links.length ? "No links match that search." : "Links you click in Discord show up here."}</Paragraph>}
        </Modal>
    );
}

export default definePlugin({
    name: "LinkHistory",
    description: "Keeps a searchable list of the links you opened from Discord, with a jump back to the message each came from.",
    tags: ["Utility"],
    authors: [Devs.K3],

    toolboxActions: {
        "Link history": () => openModal(props => <HistoryModal modalProps={props} />)
    },

    async start() {
        links = await DataStore.get<Clicked[]>(STORE_KEY) ?? [];
        document.addEventListener("click", onClick, true);
        document.addEventListener("auxclick", onClick, true);
    },

    stop() {
        document.removeEventListener("click", onClick, true);
        document.removeEventListener("auxclick", onClick, true);
    }
});
