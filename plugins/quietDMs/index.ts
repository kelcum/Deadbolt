import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { ensureDm } from "@utils/discord";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

async function openQuietly(userId: string) {
    const user = UserStore.getUser(userId);
    try {
        await ensureDm(userId);
        showToast?.(`Opened DM with ${user?.global_name ?? user?.username ?? "user"}`, "success");
    } catch {
        showToast?.("Could not open the DM.", "critical");
    }
}

definePlugin({
    name: "QuietDMs",
    description: "Open a direct message from the user menu without leaving your current channel.",
    authors: [DeadboltDevs.reqon, DeadboltDevs.Zot],
    tags: ["Chat", "Utility"],
    contextMenus: {
        "user-context"(children, { userId }) {
            if (!userId || userId === UserStore.getCurrentUser()?.id) return;
            children.push({ id: "db-quiet-dm", label: "Open DM without switching", onClick: () => { openQuietly(userId); } });
        },
    },
});
