import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    domain: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Remove the untrusted domain popup when opening links",
    },
    file: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Remove the 'Potentially Dangerous Download' popup when opening links",
    },
    noDeleteSafety: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Removes the enter server name requirement when deleting a server",
    },
    confirmModal: {
        type: OptionType.BOOLEAN,
        description: "Ask for confirmation before deleting a server when No Delete Safety is on.",
        default: true,
    },
});

definePlugin({
    name: "AlwaysTrust",
    description: "Removes the annoying untrusted domain and suspicious file popup",
    authors: [Devs.zt, Devs.Trwy],
    isVencord: true,
    isModified: true,
    tags: ["Utility"],
    settings,
});
