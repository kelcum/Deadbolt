import { native } from "@api/Native";
import { ui } from "@api/UI";
import { EquicordDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import definePlugin from "@utils/types";

const SLOT_ID = "mic-loopback-tester";
let removeButton: (() => void) | undefined;
let testing = false;
let unavailableLogged = false;

function syncButton(): void {
    ui.userArea.update(SLOT_ID, {
        slash: !testing,
        redGlow: !testing,
    });
}

definePlugin({
    name: "MicLoopbackTester",
    description: "Adds mic loopback test icon to the user panel",
    tags: ["Utility", "Voice"],
    authors: [EquicordDevs.benjii],

    start() {
        testing = false;
        removeButton = ui.userArea.add(SLOT_ID, {
            icon: "icons/VoiceNormal.svg",
            tooltip: "Mic Test Loopback",
            slash: true,
            redGlow: true,
            onClick() {
                if (!native.setMicLoopback?.(!testing)) {
                    if (!unavailableLogged) log.warn("Mic loopback is not available on this build.");
                    unavailableLogged = true;
                    return;
                }
                testing = !testing;
                syncButton();
            },
        });
    },

    stop() {
        if (testing) native.setMicLoopback?.(false);
        testing = false;
        removeButton?.();
        removeButton = undefined;
    },
});
