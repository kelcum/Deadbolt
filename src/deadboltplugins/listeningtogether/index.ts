/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { PresenceStore, RelationshipStore, SelectedChannelStore, showToast, UserStore, VoiceStateStore } from "@webpack/common";

const POLL_MS = 5000;
const LISTENING = 2; // Discord activity type for "Listening to ..."

const settings = definePluginSettings({
    friendsOnly: {
        type: OptionType.BOOLEAN,
        description: "Only show people on your friends list.",
        default: false
    },
    showToast: {
        type: OptionType.BOOLEAN,
        description: "Show a popup the moment someone starts listening to the same song as you.",
        default: true
    }
});

let pill: HTMLDivElement | null = null;
let styleEl: HTMLStyleElement | null = null;
let timer: ReturnType<typeof setInterval> | undefined;
const announced = new Set<string>(); // "userId|song" pairs we've already popped up for

function getTrack(userId: string) {
    const a = PresenceStore.getActivities(userId).find(x => x.type === LISTENING && x.details && x.state);
    if (!a) return null;
    return {
        key: (a as any).sync_id ?? `${a.details}|${a.state}`,
        title: a.details as string
    };
}

function nameOf(id: string) {
    const u = UserStore.getUser(id);
    return u?.globalName ?? u?.username ?? "Someone";
}

function render(text: string | null) {
    if (!pill) return;
    pill.style.display = text ? "block" : "none";
    if (text) pill.textContent = text;
}

function tick() {
    const me = UserStore.getCurrentUser()?.id;
    const voiceChannel = SelectedChannelStore.getVoiceChannelId();
    const mine = me ? getTrack(me) : null;

    if (!me || !voiceChannel || !mine) return render(null);

    const matches: string[] = [];
    for (const id of Object.keys(VoiceStateStore.getVoiceStatesForChannel(voiceChannel) ?? {})) {
        if (id === me) continue;
        if (settings.store.friendsOnly && !RelationshipStore.isFriend(id)) continue;
        const theirs = getTrack(id);
        if (theirs && theirs.key === mine.key) matches.push(id);
    }

    if (!matches.length) return render(null);

    const names = matches.map(nameOf);
    const shown = names.length > 3 ? `${names.slice(0, 3).join(", ")} +${names.length - 3}` : names.join(", ");
    render(`🎧 Listening together with ${shown} · ${mine.title.slice(0, 40)}`);

    if (settings.store.showToast) {
        for (const id of matches) {
            const pair = `${id}|${mine.key}`;
            if (announced.has(pair)) continue;
            announced.add(pair);
            showToast({
                text: `${nameOf(id)} is listening to the same song as you!`,
                variant: "success"
            });
        }
    }
}

export default definePlugin({
    name: "Listening together",
    description: "Shows a small badge when someone in your voice channel is listening to the same song as you. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Media", "Voice"],
    settings,

    start() {
        styleEl = document.createElement("style");
        styleEl.textContent = `
            #vc-listening-together {
                position: fixed; top: 12px; left: 50%; transform: translateX(-50%);
                z-index: 99999; display: none; pointer-events: none;
                padding: 6px 14px; border-radius: 999px; font-size: 13px;
                background: var(--background-floating, #111214);
                color: var(--text-normal, #fff);
                box-shadow: 0 2px 10px rgba(0,0,0,.4);
                max-width: 80vw; white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
            }
        `;
        document.head.appendChild(styleEl);

        pill = document.createElement("div");
        pill.id = "vc-listening-together";
        document.body.appendChild(pill);

        timer = setInterval(tick, POLL_MS);
        tick();
    },

    stop() {
        clearInterval(timer);
        pill?.remove();
        styleEl?.remove();
        pill = styleEl = null;
        announced.clear();
    }
});
