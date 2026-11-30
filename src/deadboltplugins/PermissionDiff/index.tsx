/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import { Paragraph } from "@components/Paragraph";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { getUniqueUsername } from "@utils/discord";
import definePlugin from "@utils/types";
import type { Channel, PermissionOverwrite, RenderModalProps } from "@vencord/discord-types";
import { ChannelStore, GuildRoleStore, Menu, Modal, openModal, PermissionsBits, UserStore } from "@webpack/common";

const cl = classNameFactory("vc-permissiondiff-");

type State = "allow" | "deny" | "neutral";

const LABELS: Record<State, string> = { allow: "Allowed", deny: "Denied", neutral: "Default" };

function stateOf(overwrite: PermissionOverwrite | undefined, bit: bigint): State {
    if (!overwrite) return "neutral";
    if (overwrite.allow & bit) return "allow";
    return overwrite.deny & bit ? "deny" : "neutral";
}

function title(name: string) {
    return name.toLowerCase().split("_").map(w => w[0].toUpperCase() + w.slice(1)).join(" ");
}

function targetName(guildId: string, id: string, type: number) {
    if (type === 1) {
        const user = UserStore.getUser(id);
        return user ? `@${getUniqueUsername(user)}` : id;
    }
    if (id === guildId) return "@everyone";
    return `@${GuildRoleStore.getRole(guildId, id)?.name ?? id}`;
}

function diff(channel: Channel, parent: Channel) {
    const here = channel.permissionOverwrites;
    const there = parent.permissionOverwrites;
    const ids = new Set([...Object.keys(here), ...Object.keys(there)]);
    return [...ids].flatMap(id => {
        const a = here[id];
        const b = there[id];
        const changes = Object.entries(PermissionsBits).flatMap(([name, bit]) => {
            const mine = stateOf(a, bit);
            const theirs = stateOf(b, bit);
            return mine === theirs ? [] : [{ name: title(name), mine, theirs }];
        });
        return changes.length ? [{ id, label: targetName(channel.guild_id, id, (a ?? b).type), changes }] : [];
    });
}

function DiffModal({ modalProps, channel, parent }: { modalProps: RenderModalProps; channel: Channel; parent: Channel; }) {
    const targets = diff(channel, parent);
    return (
        <Modal
            {...modalProps}
            size="md"
            title={`#${channel.name} compared with ${parent.name}`}
            subtitle="Each line shows the setting in this channel, then the setting in its category."
            actions={[{ text: "Close", variant: "primary", onClick: modalProps.onClose }]}
        >
            {targets.length
                ? <div className={cl("list")}>{targets.map(({ id, label, changes }) => (
                    <div key={id}>
                        <div className={cl("target")}>{label}</div>
                        {changes.map(({ name, mine, theirs }) => (
                            <div key={name} className={cl("row")}>
                                <span>{name}</span>
                                <span><span className={cl(mine)}>{LABELS[mine]}</span> here, <span className={cl(theirs)}>{LABELS[theirs]}</span> in category</span>
                            </div>
                        ))}
                    </div>
                ))}</div>
                : <Paragraph>This channel has the same permissions as its category.</Paragraph>}
        </Modal>
    );
}

const channelMenu: NavContextMenuPatchCallback = (children, { channel }: { channel?: Channel; }) => {
    const parent = channel?.parent_id ? ChannelStore.getChannel(channel.parent_id) : undefined;
    if (!channel || !parent || channel.isThread()) return;
    children.push(
        <Menu.MenuItem
            id="vc-permissiondiff"
            label="Compare Permissions With Category"
            action={() => openModal(props => <DiffModal modalProps={props} channel={channel} parent={parent} />)}
        />
    );
};

export default definePlugin({
    name: "PermissionDiff",
    description: "Right click a channel to see exactly which permissions differ from its category.",
    tags: ["Servers", "Utility"],
    authors: [Devs.K3],

    contextMenus: {
        "channel-context": channelMenu
    }
});
