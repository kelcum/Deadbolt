import { UserStore } from "@api/Stores";
import { definePluginSettings } from "@api/Settings";
import { getUserSettingLazy } from "@api/UserSettings";
import { Devs, EquicordDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    showForeverOnTop: {
        type: OptionType.BOOLEAN,
        description: "Show the Forever option at the top of the list instead of the bottom.",
        default: true,
    },
    extraSeconds: {
        type: OptionType.STRING,
        description: "Extra seconds to add, separated by a comma (e.g. 5, 10, 30)",
        default: "15, 30, 45",
    },
    extraMinutes: {
        type: OptionType.STRING,
        description: "Extra minutes to add, separated by a comma (e.g. 5, 10, 30)",
        default: "5, 10, 30",
    },
    extraHours: {
        type: OptionType.STRING,
        description: "Extra hours to add, separated by a comma (e.g. 2, 4, 6, 12)",
        default: "2, 4, 6, 12",
    },
    extraDays: {
        type: OptionType.STRING,
        description: "Extra days to add, separated by a comma (e.g. 1, 2)",
        default: "1, 2",
    },
});

const expiry = getUserSettingLazy<string>("status", "statusExpiresAtMs");
let updating = false;

async function setTimeoutForStatus(duration: number) {
    if (updating) return;
    updating = true;
    try {
        await expiry.updateSetting(duration ? String(Date.now() + duration) : "0");
        showToast?.(duration ? "Status timeout updated" : "Status timeout removed", "success");
    } catch {
        showToast?.("Could not update status timeout", "danger");
    } finally {
        updating = false;
    }
}

function presets() {
    const { extraSeconds, extraMinutes, extraHours, extraDays, showForeverOnTop } = settings.store;
    const userId = UserStore.getCurrentUser()?.id;
    const choices = new Map<number, string>([
        [900_000, "For 15 Minutes"],
        [3_600_000, "For 1 Hour"],
        [28_800_000, "For 8 Hours"],
        [86_400_000, "For 24 Hours"],
        [259_200_000, "For 3 Days"],
    ]);
    function add(values: string, scale: number, unit: string) {
        for (const part of values.split(",")) {
            const n = Number(part.trim());
            const ms = n * scale;
            if (!Number.isSafeInteger(n) || n <= 0 || !Number.isSafeInteger(Date.now() + ms)) continue;
            choices.set(ms, "For " + n + " " + unit + (n === 1 ? "" : "s"));
        }
    }
    add(extraSeconds, 1000, "Second");
    add(extraMinutes, 60000, "Minute");
    add(extraHours, 3600000, "Hour");
    add(extraDays, 86400000, "Day");
    add("1,2,3", 7 * 86400000, "Week");
    add("2,4", 30 * 86400000, "Month");
    const items = [...choices].sort(([a], [b]) => a - b);
    if (showForeverOnTop) items.unshift([0, "Forever"]);
    else items.push([0, "Forever"]);
    return items.map(([duration, label]) => ({
        id: "status-duration-" + duration,
        label,
        onClick: () => { if (userId && UserStore.getCurrentUser()?.id === userId) void setTimeoutForStatus(duration); },
    }));
}

definePlugin({
    name: "CustomStatusTimeouts",
    description: "Adds configurable timeout presets to the status (presence) menu.",
    tags: ["Activity", "Utility"],
    authors: [EquicordDevs.Kiri, Devs.thororen],
    settings,
    contextMenus: {
        account(children) {
            children.push({ id: "status-duration", label: "Status Duration", children: presets() });
        },
    },
});
