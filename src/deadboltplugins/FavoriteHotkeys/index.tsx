/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { NavContextMenuPatchCallback } from "@api/ContextMenu";
import * as DataStore from "@api/DataStore";
import { Devs, IS_MAC } from "@utils/constants";
import definePlugin from "@utils/types";
import type { Channel, User } from "@vencord/discord-types";
import { ChannelStore, GuildStore, Menu, NavigationRouter, showToast, UserStore } from "@webpack/common";

const STORE_KEY = "FavoriteHotkeys_slots";
const SLOTS = 9;

let slots: (string | null)[] = Array(SLOTS).fill(null);

function save(next: (string | null)[]) {
    slots = next;
    void DataStore.set(STORE_KEY, slots);
}

function label(channelId: string) {
    const channel = ChannelStore.getChannel(channelId);
    if (!channel) return "a chat you can't see anymore";
    if (channel.isDM()) {
        const user = UserStore.getUser(channel.getRecipientId() ?? "");
        return user ? `your DM with ${user.globalName ?? user.username}` : "a DM";
    }
    if (channel.isGroupDM()) return channel.name || "a group DM";
    const guild = GuildStore.getGuild(channel.guild_id);
    return guild ? `#${channel.name} in ${guild.name}` : `#${channel.name}`;
}

function go(slot: number) {
    const channelId = slots[slot];
    const channel = channelId && ChannelStore.getChannel(channelId);
    if (!channel) {
        showToast({ text: `Nothing on Ctrl+Shift+${slot + 1} yet. Right click a channel to put it there.`, variant: "default" });
        return;
    }
    NavigationRouter.transitionTo(`/channels/${channel.guild_id ?? "@me"}/${channel.id}`);
}

function assign(slot: number, channelId: string) {
    const next = slots.map(id => id === channelId ? null : id);
    next[slot] = channelId;
    save(next);
    showToast({ text: `Ctrl+Shift+${slot + 1} now opens ${label(channelId)}.`, variant: "success" });
}

function menu(channelId: string) {
    const current = slots.indexOf(channelId);
    return (
        <Menu.MenuItem id="vc-favorite-hotkeys" label={current >= 0 ? `Hotkey: Ctrl+Shift+${current + 1}` : "Favorite Hotkey"}>
            {slots.map((id, i) => (
                <Menu.MenuItem
                    key={i}
                    id={`vc-favorite-hotkeys-${i}`}
                    label={`Ctrl+Shift+${i + 1}${id && id !== channelId ? ` (replaces ${label(id)})` : ""}`}
                    disabled={id === channelId}
                    action={() => assign(i, channelId)}
                />
            ))}
            {current >= 0 && (
                <Menu.MenuItem
                    id="vc-favorite-hotkeys-remove"
                    label="Remove Hotkey"
                    color="danger"
                    action={() => save(slots.map(id => id === channelId ? null : id))}
                />
            )}
        </Menu.MenuItem>
    );
}

const channelMenu: NavContextMenuPatchCallback = (children, { channel }: { channel?: Channel; }) => {
    if (channel && !channel.isCategory()) children.push(menu(channel.id));
};

const userMenu: NavContextMenuPatchCallback = (children, { user }: { user?: User; }) => {
    const dm = user && ChannelStore.getDMFromUserId(user.id);
    if (dm) children.push(menu(dm));
};

function onKeyDown(e: KeyboardEvent) {
    if (e.repeat || !e.shiftKey || e.altKey || !(IS_MAC ? e.metaKey : e.ctrlKey) || !/^Digit[1-9]$/.test(e.code)) return;
    e.preventDefault();
    e.stopPropagation();
    go(Number(e.code.slice(5)) - 1);
}

export default definePlugin({
    name: "FavoriteHotkeys",
    description: "Put up to nine channels or DMs on Ctrl+Shift+1 to Ctrl+Shift+9. Right click a channel or a person you DM and pick Favorite Hotkey.",
    tags: ["Shortcuts"],
    authors: [Devs.K3],

    contextMenus: {
        "channel-context": channelMenu,
        "gdm-context": channelMenu,
        "thread-context": channelMenu,
        "user-context": userMenu
    },

    async start() {
        const saved = await DataStore.get<(string | null)[]>(STORE_KEY);
        if (saved) slots = Array.from({ length: SLOTS }, (_, i) => saved[i] ?? null);
        document.addEventListener("keydown", onKeyDown, true);
    },

    stop() {
        document.removeEventListener("keydown", onKeyDown, true);
    }
});
