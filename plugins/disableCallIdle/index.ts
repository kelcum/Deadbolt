import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

definePlugin({
    name: "DisableCallIdle",
    description: "Disables automatically getting kicked from a DM voice call after 3 minutes and being moved to an AFK voice channel.",
    tags: ["Voice", "Utility"],
    authors: [Devs.Nuckyz],
    isVencord: true,
});
