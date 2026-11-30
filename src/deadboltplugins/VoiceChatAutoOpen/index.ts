/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";
import { findByPropsLazy } from "@webpack";
import { ChannelStore } from "@webpack/common";

const ChannelRTCActions: { updateChatOpen(channelId: string, open: boolean): void; } = findByPropsLazy("updateChatOpen", "toggleParticipants");

export default definePlugin({
    name: "VoiceChatAutoOpen",
    description: "Opens the text chat of a voice channel as soon as you join it.",
    tags: ["Voice", "Chat"],
    authors: [Devs.K3],

    flux: {
        VOICE_CHANNEL_SELECT({ channelId }: { channelId: string | null; }) {
            if (channelId && ChannelStore.getChannel(channelId)?.isGuildVocal()) ChannelRTCActions.updateChatOpen(channelId, true);
        }
    }
});
