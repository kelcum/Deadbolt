import { addContextMenuItem } from "@api/ContextMenu";
import { sendGatewayPayload } from "@api/Gateway";
import { definePluginSettings, Settings } from "@api/Settings";
import * as Storage from "@api/Storage";
import { PresenceStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const FilterMode = {
    Whitelist: 0,
    Blacklist: 1,
} as const;

const ActivitiesTypes = {
    Game: 0,
    Embedded: 1,
} as const;

interface IgnoredActivity {
    id: string;
    name: string;
    type: number;
}

const IDS_KEY = "idsList";
let active = false;
let removeMenu: (() => void) | null = null;

function getIdsRaw(): string {
    const stored = Storage.get<string>(IDS_KEY, "");
    return typeof stored === "string" ? stored : "";
}

function parseIds(): Set<string> {
    return new Set(getIdsRaw().split(",").map(s => s.trim()).filter(Boolean));
}

function pushIdToList(id: string): boolean {
    const currentIds = parseIds();
    const alreadyAdded = currentIds.has(id);
    if (!alreadyAdded) {
        currentIds.add(id);
        Storage.set(IDS_KEY, Array.from(currentIds).join(", "));
        recalculateActivities();
    }
    return alreadyAdded;
}

function getIgnoredActivities(): IgnoredActivity[] {
    return Array.isArray(settings.store.ignoredActivities)
        ? (settings.store.ignoredActivities as IgnoredActivity[])
        : [];
}

function isActivityTypeIgnored(type: number, appId?: string): boolean {
    if (appId && parseIds().has(appId)) {
        return Number(settings.store.listMode) === FilterMode.Blacklist;
    }
    switch (type) {
        case 0: return Boolean(settings.store.ignorePlaying);
        case 1: return Boolean(settings.store.ignoreStreaming);
        case 2: return Boolean(settings.store.ignoreListening);
        case 3: return Boolean(settings.store.ignoreWatching);
        case 5: return Boolean(settings.store.ignoreCompeting);
        default: return false;
    }
}

function isActivityIgnored(act: Record<string, any>): boolean {
    const type = typeof act?.type === "number" ? act.type : -1;
    const appId = typeof act?.application_id === "string" ? act.application_id : undefined;
    const name = typeof act?.name === "string" ? act.name : undefined;

    if (isActivityTypeIgnored(type, appId)) return true;

    const ignored = getIgnoredActivities();
    if (appId != null) {
        const isInIgnored = ignored.some(a => a?.id === appId);
        if (isInIgnored) {
            return !(Number(settings.store.listMode) === FilterMode.Whitelist && parseIds().has(appId));
        }
    } else if (name) {
        if (ignored.some(a => a?.id === name || a?.name === name)) {
            return true;
        }
    }
    return false;
}

function recalculateActivities(): void {
    if (!active) return;
    const st = PresenceStore.getStatus();
    const status = st?.status || "online";
    const filtered = (Array.isArray(st?.activities) ? st.activities : []).filter(a => !isActivityIgnored(a));
    try {
        sendGatewayPayload(3, {
            status,
            since: status === "idle" ? Date.now() : null,
            activities: filtered,
            afk: status === "idle",
        });
    } catch {
        // Gateway may not be connected yet.
    }
}

const settings = definePluginSettings({
    importCustomRPC: {
        type: OptionType.COMPONENT,
        description: "Import the application id of the CustomRPC plugin to the filter list",
        render(): Equicord.UiNode {
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "text", text: "Import the application id of the CustomRPC plugin to the filter list", color: "muted" },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "button", id: "import-customrpc", label: "Import CustomRPC ID", icon: "icons/GameController.svg", variant: "primary", action: "import" },
                        ],
                    },
                ],
            };
        },
        onAction(action: string) {
            if (action === "import") {
                const rpc = Settings.plugins.CustomRPC;
                const profiles = rpc?.profiles;
                const selected = rpc?.selectedProfileId;
                const profile = Array.isArray(profiles) ? profiles.find(p => p?.id === selected) ?? profiles[0] : undefined;
                const id = profile?.appID;
                if (typeof id !== "string" || !/^\d{16,21}$/.test(id)) {
                    showToast?.("CustomRPC application ID is not set.", "critical");
                    return;
                }
                if (pushIdToList(id)) showToast?.("CustomRPC application ID is already added.", "critical");
            }
        },
    },
    listMode: {
        type: OptionType.SELECT,
        description: "Change the mode of the filter list",
        options: [
            { label: "Whitelist", value: FilterMode.Whitelist, default: true },
            { label: "Blacklist", value: FilterMode.Blacklist },
        ],
        onChange: recalculateActivities,
    },
    idsList: {
        type: OptionType.COMPONENT,
        description: "Comma separated list of activity IDs to filter",
        render(): Equicord.UiNode {
            const ignored = getIgnoredActivities();
            const children: Equicord.UiNode[] = [
                {
                    type: "heading",
                    title: "Filter List",
                    description: "Comma separated list of activity IDs to filter (Useful for filtering specific RPC activities and CustomRPC)",
                },
                {
                    type: "input",
                    id: "ids-list",
                    value: getIdsRaw(),
                    placeholder: "235834946571337729, 343383572805058560",
                    action: "set-ids",
                },
            ];
            const activities = new Map(ignored.map(a => [a.id, a.name]));
            for (const { application_id: id, name } of PresenceStore.getStatus()?.activities ?? []) {
                if (id && !activities.has(id)) activities.set(id, name);
            }
            if (activities.size) {
                children.push({ type: "divider" });
                for (const [id, name] of activities) {
                    const hidden = ignored.some(a => a.id === id);
                    children.push({
                        type: "row",
                        gap: 8,
                        justify: "between",
                        children: [
                            { type: "text", text: name && name !== id ? `${name} (${id})` : id, size: 12 },
                            {
                                type: "button", id: `activity-${id}`, variant: "secondary", size: "small",
                                label: hidden ? "Enable Activity" : "Disable Activity",
                                icon: hidden ? "icons/Eye.svg" : "icons/EyeSlash.svg",
                                action: hidden ? `unignore:${id}` : `ignore:${id}`,
                            },
                        ],
                    });
                }
            }
            return { type: "stack", gap: 6, children };
        },
        onAction(action: string, value?: string) {
            if (action === "set-ids" && typeof value === "string") {
                const ids = Array.from(new Set(value.split(",").map(id => id.trim()).filter(Boolean)));
                Storage.set(IDS_KEY, ids.join(", "));
                recalculateActivities();
            } else if (action.startsWith("ignore:")) {
                const id = action.slice("ignore:".length);
                const activity = PresenceStore.getStatus()?.activities?.find(a => a.application_id === id);
                const ignored = getIgnoredActivities();
                if (!activity || ignored.some(a => a.id === id)) return;
                settings.store.ignoredActivities = [...ignored, { id, name: activity.name || id, type: ActivitiesTypes.Embedded }];
                recalculateActivities();
            } else if (action.startsWith("unignore:")) {
                const targetId = action.slice("unignore:".length);
                settings.store.ignoredActivities = getIgnoredActivities().filter(a => a?.id !== targetId);
                recalculateActivities();
            }
        },
    },
    ignorePlaying: {
        type: OptionType.BOOLEAN,
        description: "Ignore all playing activities (These are usually game and RPC activities)",
        default: false,
        onChange: recalculateActivities,
    },
    ignoreStreaming: {
        type: OptionType.BOOLEAN,
        description: "Ignore all streaming activities",
        default: false,
        onChange: recalculateActivities,
    },
    ignoreListening: {
        type: OptionType.BOOLEAN,
        description: "Ignore all listening activities (These are usually Spotify activities)",
        default: false,
        onChange: recalculateActivities,
    },
    ignoreWatching: {
        type: OptionType.BOOLEAN,
        description: "Ignore all watching activities",
        default: false,
        onChange: recalculateActivities,
    },
    ignoreCompeting: {
        type: OptionType.BOOLEAN,
        description: "Ignore all competing activities (These are normally special game activities)",
        default: false,
        onChange: recalculateActivities,
    },
    ignoredActivities: {
        type: OptionType.CUSTOM,
        default: [] as IgnoredActivity[],
        description: "",
        onChange: recalculateActivities,
    },
});

definePlugin({
    name: "IgnoreActivities",
    description: "Ignore activities from showing up on your status ONLY. You can configure which ones are specifically ignored from the Registered Games and Activities tabs, or use the general settings below",
    tags: ["Activity", "Privacy", "Customisation"],
    authors: [Devs.Nuckyz, Devs.Kylie],
    isVencord: true,
    settings,

    start() {
        active = true;
        removeMenu = addContextMenuItem("registered-game-overflow-menu", {
            id: "ignore-activities-toggle-activity",
            label: "Enable Activity",
            render({ applicationId, activityId }) {
                const id = applicationId ?? activityId;
                if (!id) return null;
                return {
                    checked: !getIgnoredActivities().some(a => a.id === id),
                    onClick() {
                        const current = getIgnoredActivities();
                        const activity = PresenceStore.getStatus()?.activities?.find((a: any) => a.application_id === id);
                        settings.store.ignoredActivities = current.some(a => a.id === id)
                            ? current.filter(a => a.id !== id)
                            : [...current, { id, name: activity?.name ?? id, type: ActivitiesTypes.Game }];
                        recalculateActivities();
                    },
                };
            },
        });
    },

    stop() {
        active = false;
        removeMenu?.();
        removeMenu = null;
    },

    gatewaySendBefore: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            if (!Array.isArray(d?.activities) || d.activities.length === 0) return;
            const kept = d.activities.filter((act: Record<string, any>) => !isActivityIgnored(act));
            if (kept.length !== d.activities.length) {
                d.activities = kept;
                return d;
            }
        },
    },
});
