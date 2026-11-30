/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import "./style.css";

import { HeaderBarButton } from "@api/HeaderBar";
import { Paragraph } from "@components/Paragraph";
import { Devs } from "@utils/constants";
import { classNameFactory } from "@utils/css";
import { getUniqueUsername, openUserProfile } from "@utils/discord";
import { proxyLazy } from "@utils/lazy";
import { useTimer } from "@utils/react";
import definePlugin from "@utils/types";
import type { RenderModalProps } from "@vencord/discord-types";
import { Clickable, IconUtils, Modal, moment, openModal, SelectedChannelStore, SpeakingStore, UserStore, useStateFromStores, zustandCreate } from "@webpack/common";

const cl = classNameFactory("vc-speakerhistory-");

type Spoke = Record<string, number>;

interface SpokeStore {
    <T>(selector: (state: { spoke: Spoke; }) => T): T;
    getState(): { spoke: Spoke; };
    setState(state: { spoke: Spoke; }): void;
}

const useSpoke: SpokeStore = proxyLazy(() => zustandCreate(() => ({ spoke: {} })));

function SpeakerList({ modalProps }: { modalProps: RenderModalProps; }) {
    useTimer({ interval: 1000 });
    const spoke = useSpoke(s => s.spoke);
    const speaking = useStateFromStores([SpeakingStore], () => SpeakingStore.getSpeakers().join());
    const now = new Set(speaking.split(",").filter(Boolean));
    const rows = Object.entries(spoke).sort((a, b) => Number(now.has(b[0])) - Number(now.has(a[0])) || b[1] - a[1]);

    return (
        <Modal
            {...modalProps}
            size="sm"
            title="Who Spoke Recently"
            subtitle="Everyone who talked since you joined this call, most recent first."
            actions={[{ text: "Close", variant: "primary", onClick: modalProps.onClose }]}
        >
            {rows.length
                ? <div className={cl("list")}>{rows.map(([id, at]) => {
                    const user = UserStore.getUser(id);
                    return (
                        <Clickable key={id} className={cl("row")} onClick={() => openUserProfile(id)}>
                            {user && <img className={cl("avatar")} src={IconUtils.getUserAvatarURL(user)} alt="" />}
                            <span className={cl("name")}>{user ? getUniqueUsername(user) : id}</span>
                            <span className={cl("when", { now: now.has(id) })}>{now.has(id) ? "Speaking now" : moment(at).fromNow()}</span>
                        </Clickable>
                    );
                })}</div>
                : <Paragraph className={cl("empty")}>Nobody has spoken since you joined.</Paragraph>}
        </Modal>
    );
}

function SpeakerIcon({ width, height }: { width?: number | string; height?: number | string; }) {
    return (
        <svg width={width} height={height} viewBox="0 0 24 24" fill="currentColor">
            <path d="M12 2a4 4 0 0 0-4 4v5a4 4 0 0 0 8 0V6a4 4 0 0 0-4-4Zm-7 9a1 1 0 0 1 2 0 5 5 0 0 0 10 0 1 1 0 1 1 2 0 7 7 0 0 1-6 6.93V20h3a1 1 0 1 1 0 2H8a1 1 0 1 1 0-2h3v-2.07A7 7 0 0 1 5 11Z" />
        </svg>
    );
}

function SpeakerButton() {
    const inVoice = useStateFromStores([SelectedChannelStore], () => !!SelectedChannelStore.getVoiceChannelId());
    if (!inVoice) return null;
    return <HeaderBarButton icon={SpeakerIcon} tooltip="Who Spoke Recently" onClick={() => openModal(props => <SpeakerList modalProps={props} />)} />;
}

export default definePlugin({
    name: "SpeakerHistory",
    description: "Adds a top bar button during calls that lists who spoke most recently, so you can tell who just said something.",
    tags: ["Voice"],
    authors: [Devs.K3],

    headerBarButton: {
        icon: SpeakerIcon,
        render: SpeakerButton
    },

    flux: {
        SPEAKING({ userId, context }: { userId: string; context: string; }) {
            if (context !== "default" || !SelectedChannelStore.getVoiceChannelId()) return;
            useSpoke.setState({ spoke: { ...useSpoke.getState().spoke, [userId]: Date.now() } });
        },
        VOICE_CHANNEL_SELECT() {
            useSpoke.setState({ spoke: {} });
        }
    }
});
