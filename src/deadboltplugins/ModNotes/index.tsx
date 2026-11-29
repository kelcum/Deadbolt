/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import ErrorBoundary from "@components/ErrorBoundary";
import { SafetyIcon } from "@components/Icons";
import { Margins } from "@components/margins";
import { Text } from "@components/Text";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { getUniqueUsername } from "@utils/discord";
import { proxyLazy } from "@utils/lazy";
import definePlugin, { OptionType } from "@utils/types";
import type { RenderModalProps, User } from "@vencord/discord-types";
import { findComponentByCodeLazy } from "@webpack";
import { GuildStore, Menu, Modal, openModal, PermissionsBits, PermissionStore, SelectedGuildStore, showToast, TextArea, Tooltip, useState, useStateFromStores, zustandCreate } from "@webpack/common";

const cl = classNameFactory("vc-modnotes-");
const STORE_KEY = "ModNotes_notes";
const MAX_LENGTH = 2000;

const Section = findComponentByCodeLazy("headingVariant:", '"section"', "headingIcon:");

type Notes = Record<string, string>;

interface NoteStore {
    <T>(selector: (state: { notes: Notes; }) => T): T;
    getState(): { notes: Notes; };
    setState(state: { notes: Notes; }): void;
}

const useNotes: NoteStore = proxyLazy(() => zustandCreate(() => ({ notes: {} })));

const settings = definePluginSettings({
    showInChat: {
        type: OptionType.BOOLEAN,
        description: "Show an icon next to the names of members you wrote a mod note about.",
        default: true
    }
});

const keyOf = (guildId: string, userId: string) => `${guildId}:${userId}`;

function isMod(guildId: string) {
    const guild = GuildStore.getGuild(guildId);
    return !!guild && [PermissionsBits.KICK_MEMBERS, PermissionsBits.BAN_MEMBERS, PermissionsBits.MODERATE_MEMBERS, PermissionsBits.MANAGE_MESSAGES].some(p => PermissionStore.can(p, guild));
}

function saveNote(guildId: string, userId: string, text: string) {
    const notes = { ...useNotes.getState().notes };
    if (text) notes[keyOf(guildId, userId)] = text;
    else delete notes[keyOf(guildId, userId)];
    useNotes.setState({ notes });
    return DataStore.set(STORE_KEY, notes);
}

function NoteModal({ modalProps, guildId, user }: { modalProps: RenderModalProps; guildId: string; user: User; }) {
    const saved = useNotes(s => s.notes[keyOf(guildId, user.id)]) ?? "";
    const [text, setText] = useState(saved);

    const save = async (value: string) => {
        await saveNote(guildId, user.id, value);
        modalProps.onClose();
        showToast({ text: value ? "Mod note saved." : "Mod note deleted.", variant: "success" });
    };

    return (
        <Modal
            {...modalProps}
            title={`Mod note for ${getUniqueUsername(user)}`}
            actions={[
                ...(saved ? [{ text: "Delete", variant: "critical-primary", onClick: () => save("") }] : []),
                { text: "Cancel", variant: "secondary", onClick: modalProps.onClose },
                { text: "Save", variant: "primary", onClick: () => save(text.trim()) }
            ]}
        >
            <Text size="sm" className={Margins.bottom8}>Only you can see this note. It is kept for {GuildStore.getGuild(guildId)?.name ?? "this server"} only.</Text>
            <TextArea value={text} onChange={setText} placeholder="Warnings given, past behavior, anything worth remembering" maxLength={MAX_LENGTH} rows={6} autoFocus />
        </Modal>
    );
}

const patchUserMenu: NavContextMenuPatchCallback = (children, { user, guildId }: { user?: User; guildId?: string; }) => {
    if (!user || !guildId || !isMod(guildId)) return;
    const has = !!useNotes.getState().notes[keyOf(guildId, user.id)];
    children.push(
        <Menu.MenuItem
            id="vc-modnotes-edit"
            label={has ? "Edit Mod Note" : "Add Mod Note"}
            action={() => openModal(props => <NoteModal modalProps={props} guildId={guildId} user={user} />)}
        />
    );
};

const NoteSection = ErrorBoundary.wrap(({ userId, isSideBar }: { userId: string; isSideBar: boolean; }) => {
    const guildId = useStateFromStores([SelectedGuildStore], () => SelectedGuildStore.getGuildId());
    const note = useNotes(s => guildId ? s.notes[keyOf(guildId, userId)] : undefined);
    if (!note) return null;

    return (
        <Section
            heading="Mod Note"
            headingVariant={isSideBar ? "text-xs/semibold" : "text-xs/medium"}
            headingColor={isSideBar ? "text-strong" : "text-default"}
        >
            <Text size="sm" className={cl("note")}>{note}</Text>
        </Section>
    );
}, { noop: true });

const NoteIcon = ErrorBoundary.wrap(({ guildId, userId }: { guildId: string; userId: string; }) => {
    const note = useNotes(s => s.notes[keyOf(guildId, userId)]);
    if (!note) return null;

    return (
        <Tooltip text={note} tooltipContentClassName={cl("tooltip")}>
            {props => (
                <span {...props} className={cl("icon")} aria-label={`Mod note: ${note}`}>
                    <SafetyIcon width={16} height={16} />
                </span>
            )}
        </Tooltip>
    );
}, { noop: true });

export default definePlugin({
    name: "ModNotes",
    description: "Keep private notes about members of servers you moderate, separate for each server. Right click a member to write one.",
    tags: ["Servers", "Utility"],
    authors: [Devs.K3],
    dependencies: ["MessageDecorationsAPI"],
    settings,

    contextMenus: {
        "user-context": patchUserMenu
    },

    renderProfileSection: {
        render: NoteSection,
        priority: 0
    },

    renderMessageDecoration({ message, channel }) {
        if (!settings.store.showInChat || !channel.guild_id) return null;
        return <NoteIcon guildId={channel.guild_id} userId={message.author.id} />;
    },

    async start() {
        useNotes.setState({ notes: await DataStore.get<Notes>(STORE_KEY) ?? {} });
    }
});
