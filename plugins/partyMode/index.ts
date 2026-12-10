const { OptionType, definePlugin, definePluginSettings, styles, native } = equicord;

const Intensity = {
    Normal: 0,
    Better: 1,
    ProjectX: 2,
} as const;

type IntensityValue = (typeof Intensity)[keyof typeof Intensity];

interface PartyState {
    screenshakeEnabledLocations: { 0: boolean; 1: boolean; 2: boolean; };
    shakeIntensity: number;
    confettiSize: number;
    confettiCount: number;
    combosRequiredCount: number;
}

const STYLE_ID = "party-mode";
const COMBO_WINDOW_MS = 5000;

let active = false;
let removeStyle: (() => void) | null = null;
let comboCount = 0;
let comboTimer: number | null = null;
let currentState: PartyState = getIntensityState(Intensity.Normal);

function getIntensityState(intensity: IntensityValue): PartyState {
    const state: PartyState = {
        screenshakeEnabledLocations: { 0: true, 1: true, 2: true },
        shakeIntensity: 1,
        confettiSize: 16,
        confettiCount: 5,
        combosRequiredCount: 1,
    };

    switch (intensity) {
        case Intensity.Normal:
            state.screenshakeEnabledLocations = { 0: true, 1: false, 2: false };
            state.combosRequiredCount = 5;
            break;
        case Intensity.Better:
            state.confettiSize = 12;
            state.confettiCount = 8;
            break;
        case Intensity.ProjectX:
            state.shakeIntensity = 20;
            state.confettiSize = 25;
            state.confettiCount = 15;
            break;
    }
    return state;
}

function applyIntensity(intensity: IntensityValue): void {
    currentState = getIntensityState(intensity);
    if (!active) return;
    removeStyle?.();
    removeStyle = styles.register(
        STYLE_ID,
        `:root {\n` +
        `    --vc-party-shake-intensity: ${currentState.shakeIntensity};\n` +
        `    --vc-party-confetti-size: ${currentState.confettiSize}px;\n` +
        `    --vc-party-confetti-count: ${currentState.confettiCount};\n` +
        `    --vc-party-combos-required: ${currentState.combosRequiredCount};\n` +
        `}\n`,
    );
}

function resetCombo(): void {
    comboCount = 0;
    if (comboTimer !== null) {
        clearTimeout(comboTimer);
        comboTimer = null;
    }
}

const settings = definePluginSettings({
    superIntensePartyMode: {
        description: "Party intensity",
        type: OptionType.SELECT,
        options: [
            { label: "Normal", value: Intensity.Normal, default: true },
            { label: "Better", value: Intensity.Better },
            { label: "Project X", value: Intensity.ProjectX },
        ],
        restartNeeded: false,
        onChange: applyIntensity,
    },
});

definePlugin({
    name: "PartyMode",
    description: "Allows you to use party mode cause the party never ends ✨",
    tags: ["Fun"],
    authors: [{ name: "UwU", id: "691413039156690994" }],
    settings,

    start() {
        active = true;
        resetCombo();
        applyIntensity(settings.store.superIntensePartyMode);
    },

    stop() {
        active = false;
        resetCombo();
        removeStyle?.();
        removeStyle = null;
    },

    onBeforeMessageSend(_channelId, message) {
        if (!active || !message?.content?.trim()) return;
        comboCount += 1;
        if (comboTimer !== null) clearTimeout(comboTimer);
        comboTimer = setTimeout(() => {
            comboTimer = null;
            comboCount = 0;
        }, COMBO_WINDOW_MS);

        if (comboCount >= currentState.combosRequiredCount && (comboCount === 5 || comboCount === 10 || comboCount % 25 === 0)) {
            const intensityTag = settings.store.superIntensePartyMode === Intensity.ProjectX
                ? "PROJECT X"
                : settings.store.superIntensePartyMode === Intensity.Better
                    ? "SUPER"
                    : "PARTY";
            native.showToast?.(`${intensityTag} COMBO x${comboCount}!`, "info");
        }
    },
});
