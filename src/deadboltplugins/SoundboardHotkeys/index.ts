/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";
import { Constants, RestAPI, SelectedChannelStore, showToast, SoundboardStore } from "@webpack/common";

function onKeyDown(e: KeyboardEvent) {
    if (!e.ctrlKey || !e.altKey || e.shiftKey || e.metaKey || !/^Digit[1-9]$/.test(e.code)) return;
    const voiceId = SelectedChannelStore.getVoiceChannelId();
    if (!voiceId) return;
    e.preventDefault();

    const soundId = SoundboardStore.getOverlaySerializedState().orderedFavoritedSoundIds[Number(e.code.slice(5)) - 1];
    const sound = soundId ? SoundboardStore.getSoundById(soundId) : undefined;
    if (!sound) {
        showToast({ text: "Favorite more soundboard sounds to use this hotkey.", variant: "default" });
        return;
    }
    RestAPI.post({
        url: Constants.Endpoints.SEND_SOUNDBOARD_SOUND(voiceId),
        body: sound.guildId === "DEFAULT" ? { sound_id: sound.soundId } : { sound_id: sound.soundId, source_guild_id: sound.guildId }
    }).catch(() => showToast({ text: `Couldn't play ${sound.name} here.`, variant: "critical" }));
}

export default definePlugin({
    name: "SoundboardHotkeys",
    description: "Press Ctrl+Alt+1 to Ctrl+Alt+9 to play your favorite soundboard sounds while in a voice channel.",
    tags: ["Voice", "Shortcuts"],
    authors: [Devs.K3],

    start() {
        document.addEventListener("keydown", onKeyDown);
    },

    stop() {
        document.removeEventListener("keydown", onKeyDown);
    }
});
