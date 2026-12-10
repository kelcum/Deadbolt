const { definePlugin, ui, native } = equicord;

const SLOT_ID = "mic-loopback-tester";
let removeButton: (() => void) | undefined;
let testing = false;

function syncButton(): void {
    ui.userArea.update(SLOT_ID, {
        icon: testing ? "icons/Headphones.svg" : "icons/Microphone.svg",
        tooltip: testing
            ? "Mic Test Loopback: Active (Click to stop)"
            : "Mic Test Loopback (Click to test)",
        active: testing,
        color: testing ? "brand" : "default",
    });
}

definePlugin({
    name: "MicLoopbackTester",
    description: "Adds mic loopback test icon to the user panel",
    tags: ["Utility", "Voice"],
    authors: [{ name: "Benjii", id: "463702169443368970" }],

    start() {
        testing = false;
        removeButton = ui.userArea.add(SLOT_ID, {
            icon: "icons/Microphone.svg",
            tooltip: "Mic Test Loopback (Click to test)",
            active: false,
            color: "default",
            onClick() {
                testing = !testing;
                syncButton();
                native.showToast?.(
                    testing ? "Mic loopback test started." : "Mic loopback test stopped.",
                    "info",
                );
            },
        });
    },

    stop() {
        testing = false;
        removeButton?.();
        removeButton = undefined;
    },
});
