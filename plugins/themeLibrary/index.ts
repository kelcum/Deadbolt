import * as DataStore from "@api/DataStore";
import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { EquicordDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import { openExternal, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const TOKEN_KEY = "ThemeLibrary_uniqueToken";
const API_URL = "https://themes.equicord.org/api";
const REMOVAL_URL =
    "https://github.com/Faf4a/plugins/issues/new?labels=removal&projects=&template=request_removal.yml&title=Theme+Removal";

async function copyToken(): Promise<void> {
    const token = await DataStore.get<string>(TOKEN_KEY);
    if (!token) {
        showToast?.("No token to copy, try authorizing first!", "critical");
        return;
    }
    copyToClipboard?.(String(token));
    showToast?.("Copied to Clipboard!", "success");
}

async function deauthorizeUser(): Promise<void> {
    const token = await DataStore.get<string>(TOKEN_KEY);
    if (!token) {
        showToast?.("No uniqueToken present, try authorizing first!", "critical");
        return;
    }
    const res = await fetch(API_URL + "/user/revoke", {
        method: "DELETE",
        headers: {
            "Content-Type": "application/json",
            Authorization: `Bearer ${token}`,
        },
        body: JSON.stringify({ userId: UserStore.getCurrentUser()?.id }),
    });
    if (res.ok) {
        await DataStore.del(TOKEN_KEY);
        showNotification({
            title: "ThemeLibrary",
            body: "Successfully deauthorized from ThemeLibrary!",
        });
        return;
    }
    try {
        await DataStore.del(TOKEN_KEY);
    } catch (e) {
        log.error("Failed to delete token", e);
        showNotification({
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
            else if (action === "request-removal") openExternal?.(REMOVAL_URL);
        },
    },
});

interface Theme {
    name: string;
    description: string;
    release_date: string;
}

let themes: Theme[] | undefined;
let search = "";
let status = "";

definePlugin({
    name: "ThemeLibrary",
    description: "A library of themes for Vencord.",
    tags: ["Appearance", "Customisation"],
    authors: [EquicordDevs.Fafa],
    settings,
    toolboxActions: {
        "Open Theme Library": () => equicord.openSettingsTab(),
    },
    settingsTab: {
        render() {
            if (!themes && !status) {
                status = "Loading themes...";
                fetch(API_URL + "/themes").then(async response => {
                    if (!response.ok) throw new Error(String(response.status));
                    themes = Object.values(await response.json() as Record<string, Theme>)
                        .filter(theme => typeof theme?.name === "string" && typeof theme.description === "string")
                        .sort((a, b) => Date.parse(b.release_date) - Date.parse(a.release_date));
                }).catch(() => {
                    status = "Could not fetch the theme list. Try again later.";
                }).finally(() => equicord.refreshSettingsTab());
            }
            const children: Equicord.UiNode[] = [{ type: "heading", title: "Theme Library" }];
            if (!settings.store.hideWarningCard) {
                children.push({
                    type: "card",
                    children: [
                        { type: "heading", title: "Want your theme removed?" },
                        { type: "button", id: "tl-issue", label: "GitHub", action: "request-removal" },
                        { type: "button", id: "tl-hide", label: "Hide", variant: "danger", action: "hide" },
                    ],
                });
            }
            if (!themes) children.push({ type: "text", text: status });
            else {
                children.push({ type: "input", id: "tl-search", placeholder: "Search themes", value: search, action: "search" });
                const query = search.toLowerCase();
                for (const theme of themes.filter(theme => theme.name.toLowerCase().includes(query)).slice(0, 50)) {
                    children.push({
                        type: "card",
                        children: [{ type: "heading", title: theme.name }, { type: "text", text: theme.description }],
                    });
                }
            }
            return { type: "stack", gap: 12, children };
        },
        onAction(action, value) {
            if (action === "hide") settings.store.hideWarningCard = true;
            else if (action === "request-removal") openExternal?.(REMOVAL_URL);
            else if (action === "search") search = value ?? "";
        },
    },
});
