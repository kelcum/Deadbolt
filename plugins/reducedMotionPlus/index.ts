import { DeadboltDevs } from "@utils/constants";
import { setReducedMotion } from "@utils/native";
import definePlugin from "@utils/types";

definePlugin({
    name: "ReducedMotionPlus",
    description: "Keeps every avatar, banner and server icon still, even when you hover it. Pair it with Discord's own Reduced Motion and animated emoji settings to stop the rest.",
    tags: ["Accessibility", "Appearance"],
    authors: [DeadboltDevs.K3],

    start() {
        setReducedMotion?.(true);
    },

    stop() {
        setReducedMotion?.(false);
    },
});
