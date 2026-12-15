import { createAudioPlayer } from "@api/AudioPlayer";
import { definePluginSettings } from "@api/Settings";
import { addSurfacePropsProvider } from "@api/SurfaceClasses";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

let clickCount = 0;
let croissant: Equicord.AudioPlayer | null = null;
let removeProvider: (() => void) | undefined;

const settings = definePluginSettings({
    amount: {
        type: OptionType.NUMBER,
        description: "amount of clicks to trigger crossant",
        default: 10,
    },
});

definePlugin({
    name: "Equissant",
    description: "Crossant every specified amount of clicks :trolley:",
    tags: ["Fun"],
    authors: [Devs.SomeAspy, Devs.thororen],
    settings,

    start() {
        croissant = createAudioPlayer("https://github.com/Equicord/Equibored/raw/main/sounds/equissant/croissant.mp3", { persistent: true });
        removeProvider = addSurfacePropsProvider("base", () => ({
            onMouseDownCapture: event => {
                if (event.button !== 0) return;
                clickCount++;
                if (clickCount % settings.store.amount === 0) {
                    croissant?.play();
                    clickCount = 0;
                }
            },
        }));
    },

    stop() {
        removeProvider?.();
        removeProvider = undefined;
        croissant?.delete();
        croissant = null;
    },
});
