import { DraftStore, SelectedChannelStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

let shown = "";

const drafted = () => DraftStore.getDrafts().filter(({ channelId, draft }) => draft.trim() && channelId !== SelectedChannelStore.getChannelId()).map(({ channelId }) => channelId);

function refresh() {
    const next = drafted().sort().join();
    if (next === shown) return;
    shown = next;
    equicord.memberListDecorators.refresh();
}

definePlugin({
    name: "DraftIndicator",
    description: "Shows a pencil next to DMs where you left an unsent draft.",
    tags: ["Chat", "Organisation"],
    authors: [DeadboltDevs.K3],

    renderMemberListDecorator({ type, channel }) {
        return type === "dm" && channel && drafted().includes(channel.id) ? { icon: "icons/Pencil.svg", size: 14, tooltip: "Unsent draft" } : null;
    },

    gateway: {
        "equicord:draft-change": refresh,
        "equicord:channel-select": refresh,
    },
});
