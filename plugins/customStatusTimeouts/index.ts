import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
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

definePlugin({
    name: "CustomStatusTimeouts",
    description: "Adds configurable timeout presets to the status (presence) menu.",
    tags: ["Activity", "Utility"],
    authors: [EquicordDevs.Kiri, Devs.thororen],
    settings,

    contextMenus: {
        account(children) {
            const userId = UserStore.getCurrentUser()?.id;
            if (!userId) return;
            const { extraSeconds, extraMinutes, extraHours, extraDays, showForeverOnTop } = settings.store;
            const units = [
                [extraSeconds, 1000, "Second"],
                [extraMinutes, 60_000, "Minute"],
                [extraHours, 3_600_000, "Hour"],
                [extraDays, 86_400_000, "Day"],
                ["1,2,3", 604_800_000, "Week"],
                ["2,4", 2_592_000_000, "Month"],
            ] as const;
            const durations = new Map<number, string>([
                [900_000, "For 15 Minutes"],
                [3_600_000, "For 1 Hour"],
                [28_800_000, "For 8 Hours"],
                [86_400_000, "For 24 Hours"],
                [259_200_000, "For 3 Days"],
            ]);
            const now = Date.now();
            for (const [values, ms, unit] of units) {
                for (const part of values.split(",")) {
                    const amount = Number(part.trim());
                    const duration = amount * ms;
                    if (duration > 0 && Number.isSafeInteger(duration) && duration <= Number.MAX_SAFE_INTEGER - now && !durations.has(duration)) {
                        durations.set(duration, `For ${amount} ${unit}${amount === 1 ? "" : "s"}`);
                    }
                }
            }
            const sorted = [...durations].sort(([a], [b]) => a - b);
            sorted.splice(showForeverOnTop ? 0 : sorted.length, 0, [0, "Forever"]);
            children.push([{
                id: "status-duration",
                label: "Status Duration",
                children: sorted.map(([duration, label]) => ({
                    id: "status-duration-" + duration,
                    label,
                    async onClick() {
                        if (UserStore.getCurrentUser()?.id !== userId) return;
                        const expiresAt = duration ? Date.now() + duration : 0;
                        try {
                            await getUserSettingLazy("status", "statusExpiresAtMs").updateSetting(String(expiresAt));
                        } catch {
                            showToast?.("Could not update status duration.", "danger");
                        }
                    },
                })),
            }]);
        },
    },
});
