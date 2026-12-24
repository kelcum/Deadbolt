import { DeadboltDevs } from "@utils/constants";
import { confirmAction } from "@utils/modal";
import { relaunch } from "@utils/native";
import definePlugin from "@utils/types";

function confirmRestart() {
    confirmAction({
        title: "Restart Discord?",
        body: "Discord will reopen. Finish any unsent messages or ongoing calls first.",
        confirmText: "Restart",
        onConfirm: () => { relaunch?.(); },
    });
}

definePlugin({
    name: "QuickRestart",
    description: "Restart Discord with a top-bar button.",
    authors: [DeadboltDevs.Zot],
    tags: ["Utility"],
    headerBarButton: {
        icon: "icons/Refresh.svg",
        render: () => ({ icon: "icons/Refresh.svg", label: "Restart Discord", tooltip: "Restart Discord", onClick: confirmRestart }),
    },
    toolboxActions: { "Restart Discord": confirmRestart },
});
