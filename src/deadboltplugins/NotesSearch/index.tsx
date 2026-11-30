/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { Paragraph } from "@components/Paragraph";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { openUserProfile } from "@utils/discord";
import definePlugin from "@utils/types";
import type { RenderModalProps } from "@vencord/discord-types";
import { Clickable, Constants, IconUtils, Modal, openModal, RelationshipStore, RestAPI, TextInput, useEffect, UserStore, useState } from "@webpack/common";

const cl = classNameFactory("vc-notessearch-");

function nameOf(userId: string) {
    const user = UserStore.getUser(userId);
    if (!user) return `Unknown user (${userId})`;
    const nick = RelationshipStore.getNickname(userId) ?? user.globalName;
    return nick && nick !== user.username ? `${nick} (${user.username})` : user.username;
}

function NotesModal({ modalProps }: { modalProps: RenderModalProps; }) {
    const [notes, setNotes] = useState<[string, string][] | null>(null);
    const [failed, setFailed] = useState(false);
    const [query, setQuery] = useState("");

    useEffect(() => {
        RestAPI.get({ url: Constants.Endpoints.NOTES })
            .then(({ body }) => setNotes(Object.entries(body as Record<string, string>).filter(([, note]) => note.trim())))
            .catch(() => setFailed(true));
    }, []);

    const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
    const rows = (notes ?? [])
        .filter(([id, note]) => words.every(w => `${nameOf(id)} ${note}`.toLowerCase().includes(w)))
        .sort(([a], [b]) => nameOf(a).localeCompare(nameOf(b)));

    return (
        <Modal
            {...modalProps}
            size="md"
            title="Your notes"
            subtitle="Every note you've written on someone's profile. Click a person to open their profile."
            actions={[{ text: "Close", variant: "primary", onClick: modalProps.onClose }]}
        >
            <TextInput value={query} onChange={setQuery} placeholder="Search names and notes" autoFocus />
            {failed
                ? <Paragraph>Couldn't load your notes. Try again in a moment.</Paragraph>
                : !notes
                    ? <Paragraph>Loading your notes…</Paragraph>
                    : rows.length
                        ? <div className={cl("list")}>{rows.map(([id, note]) => {
                            const user = UserStore.getUser(id);
                            return (
                                <Clickable key={id} className={cl("row")} onClick={() => openUserProfile(id)}>
                                    <img className={cl("avatar")} src={user ? IconUtils.getUserAvatarURL(user, false, 64) : IconUtils.getDefaultAvatarURL(id)} alt="" />
                                    <div>
                                        <div className={cl("name")}>{nameOf(id)}</div>
                                        <div className={cl("note")}>{note}</div>
                                    </div>
                                </Clickable>
                            );
                        })}</div>
                        : <Paragraph>{notes.length ? "No notes match that search." : "You haven't written any notes yet."}</Paragraph>}
        </Modal>
    );
}

export default definePlugin({
    name: "NotesSearch",
    description: "Lists every note you've written on people's profiles in one searchable window.",
    tags: ["Friends", "Utility"],
    authors: [Devs.K3],

    toolboxActions: {
        "Search my notes": () => openModal(props => <NotesModal modalProps={props} />)
    }
});
