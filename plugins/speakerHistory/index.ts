import { UserStore, VoiceStateStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { fromNow } from "@utils/text";
import definePlugin from "@utils/types";

let callId: string | undefined;
let modal: Equicord.CustomModalHandle | undefined;
let ticker: ReturnType<typeof setInterval> | undefined;
const spoke = new Map<string, number>();
const speaking = new Set<string>();

function currentCall(): string | undefined {
    const me = UserStore.getCurrentUser()?.id;
    return (me && VoiceStateStore.getVoiceStateForUser(me)?.channel_id) || undefined;
}

function buildBody(): Equicord.UiNode {
    const rows = [...spoke].sort((a, b) => Number(speaking.has(b[0])) - Number(speaking.has(a[0])) || b[1] - a[1]);
    if (!rows.length) return { type: "text", text: "Nobody has spoken since you joined." };
    return {
        type: "scroll",
        maxHeight: 360,
        gap: 8,
        children: rows.map(([id, at]) => ({
            type: "row",
            gap: 10,
            align: "center",
            children: [
                { type: "avatar", userId: id, size: 24 },
                { type: "text", text: UserStore.getUser(id)?.username ?? id, flexGrow: 1 },
                { type: "text", text: speaking.has(id) ? "Speaking now" : fromNow(at), size: 12, color: speaking.has(id) ? "positive" : "muted" },
            ],
        })),
    };
}

function followCall() {
    const call = currentCall();
    if (call !== callId) {
        callId = call;
        spoke.clear();
        speaking.clear();
    }
    return call;
}

function openList() {
    followCall();
    modal?.close();
    modal = openModal({
        title: "Who Spoke Recently",
        size: "sm",
        body: buildBody(),
        footer: [{ label: "Close", action: "close", variant: "primary" }],
        onAction() {
            clearInterval(ticker);
            modal?.close();
        },
        onClose() {
            clearInterval(ticker);
            modal = undefined;
        },
    });
    clearInterval(ticker);
    ticker = setInterval(() => { modal?.update({ body: buildBody() }); }, 1000);
}

definePlugin({
    name: "SpeakerHistory",
    description: "Adds a top bar button during calls that lists who spoke most recently, so you can tell who just said something.",
    tags: ["Voice"],
    authors: [DeadboltDevs.K3],

    headerBarButton: {
        icon: "icons/VoiceNormal.svg",
        render: () => currentCall() ? { icon: "icons/VoiceNormal.svg", label: "Who Spoke Recently", tooltip: "Who Spoke Recently", onClick: openList } : null,
    },

    gateway: {
        VOICE_STATE_UPDATE({ user_id }: { user_id: string; }) {
            if (user_id === UserStore.getCurrentUser()?.id) followCall();
        },
        "equicord:speaking"({ userId, speakingFlags }: { userId: string; speakingFlags: number; }) {
            if (!followCall()) return;
            if (speakingFlags) speaking.add(userId);
            else speaking.delete(userId);
            spoke.set(userId, Date.now());
        },
    },

    stop() {
        modal?.close();
        clearInterval(ticker);
        spoke.clear();
        speaking.clear();
    },
});
