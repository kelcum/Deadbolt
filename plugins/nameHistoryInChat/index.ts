import * as DataStore from "@api/DataStore";
import { refreshMessageDecorations } from "@api/MessageDecorations";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

import { Changes, PROFILE_HISTORY_KEY } from "../shared/profileHistory";

let changes: Changes = {};
let timer: ReturnType<typeof setInterval> | undefined;

async function load() {
    const stored = (await DataStore.get<Changes>(PROFILE_HISTORY_KEY)) ?? {};
    if (JSON.stringify(stored) === JSON.stringify(changes)) return;
    changes = stored;
    refreshMessageDecorations();
}

definePlugin({
    name: "NameHistoryInChat",
    description: "Shows a small clock next to names in chat when someone used other names before. Hover it to see them. Uses what ProfileHistory remembered, so turn that on too.",
    tags: ["Chat", "Friends"],
    authors: [DeadboltDevs.K3],

    renderMessageDecoration({ message }) {
        const names = new Set((changes[message.author?.id] ?? []).flatMap(c => c.field !== "avatar" && c.from ? [c.from] : []).reverse());
        return names.size ? { type: "icon", icon: "icons/Clock.svg", size: 14, tooltip: `Earlier names:\n${[...names].join("\n")}` } : null;
    },

    async start() {
        timer = setInterval(load, 60_000);
        await load();
    },

    stop() {
        clearInterval(timer);
        changes = {};
    },
});
