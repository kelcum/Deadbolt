/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { PresenceStore, UserStore } from "@webpack/common";

const POLL_MS = 5000;
const LISTENING = 2; // Discord activity type for "Listening to ..."

const settings = definePluginSettings({
    mode: {
        type: OptionType.SELECT,
        description: "What to do with Discord's notification sounds while music is playing.",
        options: [
            { label: "Lower the volume", value: "lower", default: true },
            { label: "Mute completely", value: "mute" }
        ]
    },
    maxVolume: {
        type: OptionType.SLIDER,
        description: "Loudest a notification sound can be while listening (only for \"Lower the volume\").",
        markers: [0, 10, 25, 40, 60, 80],
        default: 25
    }
});

const originalPlay = HTMLMediaElement.prototype.play;
const touched = new Map<HTMLMediaElement, { volume: number; muted: boolean; }>();
let listening = false;
let timer: ReturnType<typeof setInterval> | undefined;

function isListening() {
    const me = UserStore.getCurrentUser()?.id;
    if (!me) return false;
    return PresenceStore.getActivities(me).some(a => a.type === LISTENING);
}

// Discord's own notification / call sounds are small audio files served from /assets/
function isDiscordSound(el: HTMLMediaElement) {
    const src = el.currentSrc || el.src || "";
    return /\/assets\/[^?#]+\.(?:mp3|ogg|wav)/i.test(src);
}

function restore(el: HTMLMediaElement) {
    const original = touched.get(el);
    if (!original) return;
    el.volume = original.volume;
    el.muted = original.muted;
    touched.delete(el);
}

function patchedPlay(this: HTMLMediaElement) {
    if (listening && isDiscordSound(this)) {
        if (!touched.has(this)) {
            touched.set(this, { volume: this.volume, muted: this.muted });
            this.addEventListener("ended", () => restore(this), { once: true });
        }
        if (settings.store.mode === "mute") this.muted = true;
        else this.volume = Math.min(touched.get(this)!.volume, settings.store.maxVolume / 100);
    } else if (touched.has(this)) {
        restore(this);
    }
    return originalPlay.call(this);
}

export default definePlugin({
    name: "Quiet pings",
    description: "Lowers or mutes Discord's notification sounds while you're listening to music, so a ping doesn't blast over your song. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Media", "Notifications"],
    settings,

    start() {
        HTMLMediaElement.prototype.play = patchedPlay;
        listening = isListening();
        timer = setInterval(() => { listening = isListening(); }, POLL_MS);
    },

    stop() {
        clearInterval(timer);
        HTMLMediaElement.prototype.play = originalPlay;
        for (const el of [...touched.keys()]) restore(el);
        listening = false;
    }
});
