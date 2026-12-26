import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { openExternal } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    attemptToPreventCrashes: {
        type: OptionType.BOOLEAN,
        description: "Close plugin dialogs when an action fails.",
        default: true,
    },
    attemptToNavigateToHome: {
        type: OptionType.BOOLEAN,
        description: "Offer to open Discord Home after closing a failed dialog.",
        default: false,
    },
});

const recovering = new Set<string>();

definePlugin({
    name: "CrashHandler",
    description: "Recover from failed plugin dialogs without restarting",
    tags: ["Utility", "Developers"],
    authors: [Devs.Nuckyz],
    isVencord: true,
    enabledByDefault: true,
    settings,

    gateway: {
        "equicord:modal-failed"({ owner }: { owner: string; }) {
            if (!settings.store.attemptToPreventCrashes || recovering.has(owner)) return;
            recovering.add(owner);
            setTimeout(() => recovering.delete(owner), 1000);
            const home = settings.store.attemptToNavigateToHome && openExternal;
            showNotification({
                title: owner,
                body: "The dialog closed because an action failed." + (home ? " Click to open Discord Home." : ""),
                onClick: home ? () => home("discord://-/channels/@me") : undefined,
            });
        },
    },
});
