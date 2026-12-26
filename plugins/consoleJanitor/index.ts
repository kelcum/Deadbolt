import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

interface AllowLevels {
    error: boolean;
    warn: boolean;
    trace: boolean;
    log: boolean;
    info: boolean;
    debug: boolean;
}

const DEFAULT_LEVELS: AllowLevels = {
    error: true,
    warn: false,
    trace: false,
    log: false,
    info: false,
    debug: false,
};

const LEVEL_KEYS: readonly (keyof AllowLevels)[] = ["error", "warn", "trace", "log", "info", "debug"];

function loadAllowLevels(): AllowLevels {
    return { ...DEFAULT_LEVELS, ...settings.store.allowLevel };
}

const settings = definePluginSettings({
    disableLoggers: {
        hidden: true,
        type: OptionType.BOOLEAN,
        description: "Filter plugin console messages",
        default: false,
        restartNeeded: true,
    },
    disableSpotifyLogger: {
        hidden: true,
        type: OptionType.BOOLEAN,
        description: "Hide console messages tagged Spotify",
        default: true,
        restartNeeded: true,
    },
    whitelistedLoggers: {
        hidden: true,
        type: OptionType.STRING,
        description: "Semicolon (;) separated list of loggers to allow even if others are hidden",
        default: "GatewaySocket; Routing/Utils",
        multiline: true,
    },
    allowLevel: {
        hidden: true,
        type: OptionType.COMPONENT,
        default: DEFAULT_LEVELS as Partial<AllowLevels>,
        displayName: "Filter List",
        render(): Equicord.UiNode {
            const levels = loadAllowLevels();
            return {
                type: "stack",
                gap: 6,
                children: [
                    { type: "heading", title: "Filter List", description: "Always allow loggers of these types" },
                    ...LEVEL_KEYS.map(lvl => ({
                        type: "switch" as const,
                        id: `cj-lvl-${lvl}`,
                        label: lvl[0].toUpperCase() + lvl.slice(1),
                        value: Boolean(levels[lvl]),
                        action: `toggle:${lvl}`,
                    })),
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action.startsWith("toggle:")) {
                const lvl = action.slice(7) as keyof AllowLevels;
                if (!LEVEL_KEYS.includes(lvl)) return;
                const levels = loadAllowLevels();
                levels[lvl] = value === "true" ? true : value === "false" ? false : !levels[lvl];
                settings.store.allowLevel = levels;
            }
        },
    },
});

definePlugin({
    name: "ConsoleJanitor",
    description: "Disables annoying console messages/errors",
    tags: ["Developers", "Console", "Utility"],
    authors: [Devs.Nuckyz, Devs.sadan],
    isVencord: true,
    settings,
});
