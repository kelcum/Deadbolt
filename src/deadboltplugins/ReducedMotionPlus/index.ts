/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

export default definePlugin({
    name: "ReducedMotionPlus",
    description: "Keeps every avatar, banner and server icon still, even when you hover it. Pair it with Discord's own Reduced Motion and animated emoji settings to stop the rest.",
    tags: ["Accessibility", "Appearance"],
    authors: [Devs.K3],

    patches: [
        {
            find: "isAnimatedIconHash:",
            replacement: {
                match: /(?<=function \i\((\i)\)\{return )(?=null!=\1&&\1\.startsWith\("a_"\)\})/,
                replace: "!1&&"
            }
        }
    ]
});
