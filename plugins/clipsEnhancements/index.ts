import { definePluginSettings, migratePluginSettings } from "@api/Settings";
import { Devs, EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { getApplicationId } from "./activity";

const settings = definePluginSettings({
    richPresenceTagging: {
        type: OptionType.SELECT,
        description: "When should clips be tagged with the current Rich Presence?",
        options: [
            { label: "Always", value: "always" },
            { label: "Only when beginning or end of activity name matches", value: "whenMatched", default: true },
            { label: "Never", value: "never" },
        ],
    },
});

migratePluginSettings("ClipsEnhancements", "TimelessClips");
definePlugin({
    name: "ClipsEnhancements",
    description: "Add more Clip FPS and duration options, custom clip length, RPC tagging and more",
    tags: ["Activity", "Media", "Utility"],
    authors: [Devs.niko, Devs.Joona, EquicordDevs.keircn, { name: "Miguelki", id: "523415130751500298" }],
    settings,

    onBeforeRestRequest(req) {
        if (req.method !== "POST" || !req.body || typeof req.body !== "object") return;
        if (!/\/channels\/\d+\/(?:attachments|messages)(?:\?|$)/.test(req.url)) return;

        const lists = [req.body.files, req.body.attachments];
        for (const list of lists) {
            if (!Array.isArray(list)) continue;
            for (const item of list) {
                if (!item || typeof item !== "object" || !item.is_clip || item.application_id) continue;
                const activityName = String(item.title ?? "").trim() || String(item.filename ?? "").replace(/\.(mp4|m4v)$/i, "");
                const appId = getApplicationId(activityName, settings.store.richPresenceTagging);
                if (appId) {
                    item.application_id = appId;
                }
            }
        }
    },
});
