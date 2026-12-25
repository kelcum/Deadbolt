import * as DataStore from "@api/DataStore";
import { showNotification } from "@api/Notifications";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

interface SavedSession {
    name: string;
    isNew: boolean;
}

interface AuthSession {
    id_hash: string;
    approx_last_used_time?: string;
    client_info: {
        os: string;
        platform: string;
        location: string;
    };
}

let checkInterval: number | undefined;
let request = 0;
let account: { id: string; saved: Record<string, SavedSession>; sessions: AuthSession[]; } | undefined;

function showDevices() {
    const current = account;
    if (!current || current.id !== UserStore.getCurrentUser()?.id || !current.sessions.length) {
        showToast?.("No devices loaded.", "danger");
        return;
    }

    const names = current.sessions.map(session => current.saved[session.id_hash].name);
    const modal = openModal({
        title: "Devices",
        body: {
            type: "scroll",
            maxHeight: 420,
            children: current.sessions.map(({ id_hash, client_info, approx_last_used_time }, index) => {
                const device = [client_info.os, client_info.platform].filter(Boolean).join(" · ");
                const time = approx_last_used_time && new Date(approx_last_used_time);
                const lastUsed = time && Number.isFinite(time.getTime()) ? time.toLocaleString() : "";
                const mobile = /Android|iOS|Mobile/i.test(device);
                const browser = /Chrome|Firefox|Safari|Edge|Opera|Browser|Internet Explorer/i.test(client_info.platform);
                const icon = browser ? "Browser" : mobile ? "MobilePhone" : "Laptop";
                const colors: Record<string, string> = {
                    Windows: "#55a6ef", "Windows Mobile": "#55a6ef", Linux: "#cdcd31", Android: "#7bc958", "Horizon OS": "#0081fb",
                };
                return {
                    type: "stack", gap: 6,
                    children: [
                        {
                            type: "row", align: "center", gap: 6,
                            children: [
                                { type: "icon", icon: `icons/${icon}.svg`, size: 20, color: colors[client_info.os], tooltip: client_info.platform },
                                { type: "text", text: current.saved[id_hash].isNew ? device + " · NEW" : device, weight: 600 },
                            ],
                        },
                        { type: "text", color: "muted", text: [client_info.location, lastUsed].filter(Boolean).join(" · "), tooltip: lastUsed || undefined },
                        { type: "input", id: "name-" + index, action: "name-" + index, placeholder: "Device name", value: names[index] },
                    ],
                };
            }),
        },
        footer: [{ label: "Save", action: "save", variant: "primary" }],
        onAction(action, value) {
            if (action.startsWith("name-")) {
                names[Number(action.slice(5))] = value ?? "";
            } else if (action === "save") {
                if (account?.id === current.id && current.id === UserStore.getCurrentUser()?.id) {
                    const { saved } = account;
                    current.sessions.forEach(({ id_hash }, i) => {
                        if (saved[id_hash]) saved[id_hash] = { name: names[i].trim(), isNew: false };
                    });
                    void DataStore.set("BetterSessions_savedSessions_" + current.id, saved);
                }
                modal.close();
            }
        },
    });
}

async function checkNewSessions(): Promise<void> {
    const userId = UserStore.getCurrentUser()?.id;
    if (!userId) return;
    const check = ++request;
    const dataKey = "BetterSessions_savedSessions_" + userId;
    const { body, ok } = await RestAPI.get<{ user_sessions: AuthSession[]; }>({ url: "/auth/sessions" });
    if (check !== request || !ok || !Array.isArray(body?.user_sessions) || !body.user_sessions.length) return;
    const previous = account && account.id === userId ? account.saved : await DataStore.get<Record<string, SavedSession>>(dataKey) ?? {};
    if (check !== request || UserStore.getCurrentUser()?.id !== userId) return;
    const saved: Record<string, SavedSession> = {};
    for (const session of body.user_sessions) {
        const key = session.id_hash;
        saved[key] = previous[key] ?? { name: "", isNew: true };
        if (previous[key]) continue;
        showNotification({
            title: "BetterSessions",
            body: `New session:\n${session.client_info.os} · ${session.client_info.platform} · ${session.client_info.location}`,
            permanent: true,
            onClick: showDevices,
        });
    }
    account = { id: userId, saved, sessions: body.user_sessions };
    await DataStore.set(dataKey, saved);
}

const settings = definePluginSettings({
    backgroundCheck: {
        type: OptionType.BOOLEAN,
        description: "Check for new sessions in the background, and display notifications when they are detected",
        default: false,
        restartNeeded: true,
    },
    checkInterval: {
        description: "How often to check for new sessions in the background (if enabled), in minutes",
        type: OptionType.NUMBER,
        default: 20,
        min: 1,
        restartNeeded: true,
    },
});

definePlugin({
    name: "BetterSessions",
    description: "Enhances the sessions (devices) menu. Allows you to view exact timestamps, give each session a custom name, and receive notifications about new sessions.",
    authors: [Devs.amia],
    isVencord: true,
    tags: ["Notifications", "Customisation", "Utility"],
    settings,

    settingsAboutComponent() {
        return { type: "button", id: "devices", label: "View Devices", action: "devices" };
    },

    onAboutAction(action) {
        if (action === "devices") showDevices();
    },

    start() {
        void checkNewSessions().catch(() => { });
        if (settings.store.backgroundCheck) {
            checkInterval = setInterval(() => void checkNewSessions().catch(() => { }), settings.store.checkInterval * 60 * 1000);
        }
    },

    stop() {
        request++;
        clearInterval(checkInterval);
        account = undefined;
    },

    gateway: {
        READY() {
            if (account?.id !== UserStore.getCurrentUser()?.id) void checkNewSessions().catch(() => { });
        },
    },
});
