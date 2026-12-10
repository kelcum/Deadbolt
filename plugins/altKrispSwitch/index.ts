const { definePlugin, ui, storage, native } = equicord;

const SLOT_ID = "alt-krisp-switch";
const STORAGE_KEY = "krispEnabled";

let removeSlot: (() => void) | null = null;

function isKrispEnabled(): boolean {
    return Boolean(storage.get<boolean>(STORAGE_KEY, true));
}

function syncSlot(): void {
    const enabled = isKrispEnabled();
    ui.userArea.update(SLOT_ID, {
        icon: enabled ? "icons/ExperimentalMicrophoneSparkle.svg" : "icons/Microphone.svg",
        tooltip: enabled
            ? "Noise Suppression: Krisp (Click for None)"
            : "Noise Suppression: None (Click for Krisp)",
        active: enabled,
        color: enabled ? "brand" : "muted",
        mode: enabled ? "krisp" : "none",
    });
}

definePlugin({
    name: "AltKrispSwitch",
    description: "Makes the Noise Suppression Popout switch between None and Krisp instead of Krisp and Standard",
    tags: ["Customisation", "Voice"],
    authors: [{ name: "newwares", id: "421405303951851520" }],

    start() {
        const enabled = isKrispEnabled();
        removeSlot = ui.userArea.add(SLOT_ID, {
            icon: enabled ? "icons/ExperimentalMicrophoneSparkle.svg" : "icons/Microphone.svg",
            tooltip: enabled
                ? "Noise Suppression: Krisp (Click for None)"
                : "Noise Suppression: None (Click for Krisp)",
            label: "Krisp Switch",
            active: enabled,
            color: enabled ? "brand" : "muted",
            mode: enabled ? "krisp" : "none",
            onClick() {
                const next = !isKrispEnabled();
                storage.set(STORAGE_KEY, next);
                syncSlot();
                native.showToast?.(
                    `Noise Suppression switched to ${next ? "Krisp" : "None"}.`,
                    "info",
                );
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },
});
