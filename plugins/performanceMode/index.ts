import { addHeaderBarButton } from "@api/HeaderBar";
import { isPluginEnabled } from "@api/PluginManager";
import { definePluginSettings } from "@api/Settings";
import { registerStyle, unregisterStyle } from "@api/Styles";
import { DeadboltDevs } from "@utils/constants";
import { setReducedMotion } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const ID = "PerformanceMode";
const SURFACES = ["#modal", "#mana-modal", "#profile-popout", "#account-popout"];

const settings = definePluginSettings({
    active: { type: OptionType.BOOLEAN, default: true, description: "Reduce decorative visual effects.", onChange: () => refresh() },
    reduceMotion: { type: OptionType.BOOLEAN, default: true, description: "Reduce animation and transitions.", onChange: () => refresh() },
    reduceEffects: { type: OptionType.BOOLEAN, default: true, description: "Remove decorative profile effects and shadows.", onChange: () => refresh() },
});

let removeButton: (() => void) | undefined;
let still = false;

function setStill(value: boolean) {
    if (value === still) return;
    still = value;
    setReducedMotion?.(value || isPluginEnabled("ReducedMotionPlus"));
}

function refresh() {
    const { active, reduceMotion, reduceEffects } = settings.store;
    setStill(active && reduceMotion);
    const css = [
        active && reduceMotion ? `${SURFACES.join(",")}{transition:none !important}` : "",
        active && reduceEffects ? `#profile-effect,#decoration{display:none !important}${SURFACES.join(",")}{box-shadow:none !important}` : "",
    ].join("");
    if (css) registerStyle(ID, css);
    else unregisterStyle(ID);
    removeButton?.();
    removeButton = addHeaderBarButton("performance-mode", () => ({
        icon: "icons/Sparkles.svg",
        active,
        tooltip: active ? "Turn performance mode off" : "Turn performance mode on",
        onClick: toggle,
    }));
}

function toggle() {
    settings.store.active = !settings.store.active;
    refresh();
}

definePlugin({
    name: ID,
    description: "Toggle reduced decorative animation and expensive visual effects without disabling calls, media or message handling.",
    authors: [DeadboltDevs.Zot],
    tags: ["Accessibility", "Appearance", "Utility"],
    settings,

    toolboxActions: { "Toggle performance mode": toggle },
    start: refresh,

    stop() {
        setStill(false);
        unregisterStyle(ID);
        removeButton?.();
    },
});
