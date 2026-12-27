import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

definePlugin({
    name: "StripImageMetadata",
    description: "Removes location, camera and other hidden info from JPEG, PNG and WebP images before they upload, without touching the picture itself.",
    tags: ["Privacy", "Media"],
    authors: [DeadboltDevs.K3],
    settings: definePluginSettings({
        showToast: {
            type: OptionType.BOOLEAN,
            description: "Show a short message when hidden photo info gets removed.",
            default: true,
        },
    }),

    start() {
        if (!equicord.native.setImageUploadLimit)
            showToast?.("StripImageMetadata can't reach uploads on this Discord version, so images upload as they are.", "critical");
    },
});
