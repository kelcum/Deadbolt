import { addKeyListener, KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

function onKeyDown(event: KeyboardEvent): void {
    if (event.key === "F1" && !event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey) event.preventDefault();
}

definePlugin({
    name: "NoF1",
    description: "Disables F1 help bind.",
    tags: ["Utility"],
    authors: [Devs.Cyn],
    isVencord: true,

    start() {
        addKeyListener("keydown", onKeyDown);
    },

    stop() {
        removeKeyListener("keydown", onKeyDown);
    },
});
