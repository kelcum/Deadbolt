import { dataStore } from "@api/DataStore";
import { native } from "@api/Native";
import { notifications } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { stores } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import definePlugin, { OptionType } from "@utils/types";

const TOKEN_KEY = "ThemeLibrary_uniqueToken";
const API_URL = "https://themes.equicord.org/api";
const REMOVAL_URL =
    "https://github.com/Faf4a/plugins/issues/new?labels=removal&projects=&template=request_removal.yml&title=Theme+Removal";

async function copyToken(): Promise<void> {
    const token = await dataStore.get<string>(TOKEN_KEY);
    if (!token) {
        native.showToast?.("No token to copy, try authorizing first!", "critical");
        return;
    }
    native.copyToClipboard?.(String(token));
    native.showToast?.("Copied to Clipboard!", "success");
}

async function deauthorizeUser(): Promise<void> {
    const token = await dataStore.get<string>(TOKEN_KEY);
    if (!token) {
        native.showToast?.("No uniqueToken present, try authorizing first!", "critical");
        return;
    }
    const res = await fetch(API_URL + "/user/revoke", {
        method: "DELETE",
        headers: {
            "Content-Type": "application/json",
            Authorization: `Bearer ${token}`,
        },
        body: JSON.stringify({ userId: stores.me()?.id }),
    });
    if (res.ok) {
        await dataStore.del(TOKEN_KEY);
        notifications.show({
            title: "ThemeLibrary",
            body: "Successfully deauthorized from ThemeLibrary!",
        });
        return;
    }
    try {
        await dataStore.del(TOKEN_KEY);
    } catch (e) {
        log.error("Failed to delete token", e);
        notifications.show({
            title: "ThemeLibrary",
            body: "Failed to deauthorize, check console",
        });
    }
}

const settings = definePluginSettings({
    hideWarningCard: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Hide the warning card displayed at the top of the theme library tab",
        restartNeeded: false,
    },
    buttons: {
        type: OptionType.COMPONENT,
        description: "ThemeLibrary Buttons",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 8,
                children: [
                    { type: "heading", title: "ThemeLibrary Auth" },
                    {
                        type: "row",
                        gap: 8,
                        wrap: true,
                        children: [
                            { type: "button", id: "tl-copy", label: "Copy ThemeLibrary Token", action: "copy-token" },
                            { type: "button", id: "tl-deauth", label: "Deauthorize ThemeLibrary", variant: "danger", action: "deauth" },
                        ],
                    },
                    { type: "heading", title: "Theme Removal" },
                    { type: "text", text: "All Theme Authors are given credit in the theme info, no source has been modified, if you wish your theme to be removed anyway, open an Issue by clicking below." },
                    { type: "button", id: "tl-removal", label: "Request Theme Removal", icon: "icons/LinkExternalSmall.svg", action: "request-removal" },
                ],
            };
        },
        onAction(action: string) {
            if (action === "copy-token") void copyToken();
            else if (action === "deauth") void deauthorizeUser().catch(e => log.error("Failed to deauthorize", e));
            else if (action === "request-removal") native.openExternal?.(REMOVAL_URL);
        },
    },
});

definePlugin({
    name: "ThemeLibrary",
    description: "A library of themes for Vencord.",
    tags: ["Appearance", "Customisation"],
    authors: [EquicordDevs.Fafa],
    settings,
});
