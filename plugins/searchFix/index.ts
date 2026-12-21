import { EquicordDevs } from "@utils/constants";
import definePlugin from "@utils/types";

definePlugin({
    name: "SearchFix",
    description: 'Fixes the annoying "We dropped the magnifying glass!" error.',
    tags: ["Utility"],
    authors: [EquicordDevs.Jaxx],

    onBeforeRestRequest(req) {
        if (!req.url.includes("/messages/search")) return;

        if (req.method === "GET") {
            const m = req.url.match(/[?&]offset=(\d+)/);
            if (m && Number(m[1]) > 5000) return { cancel: true };
            return;
        }

        if (req.body && typeof req.body === "object" && typeof req.body.offset === "number" && req.body.offset > 5000) {
            req.body.sort_order = req.body.sort_order === "asc" ? "desc" : "asc";
            req.body.offset = 0;
        }
    },
});
