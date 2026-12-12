const { OptionType, definePlugin, definePluginSettings, audio } = equicord;

const CROISSANT_URL = "https://github.com/Equicord/Equibored/raw/main/sounds/equissant/croissant.mp3";

const settings = definePluginSettings({
    amount: {
        type: OptionType.NUMBER,
        description: "amount of clicks to trigger crossant",
        default: 10,
    },
});

let counter = 0;
let croissant: Equicord.AudioPlayer | null = null;

function playCroissant(): void {
    croissant?.play();
}

definePlugin({
    name: "Equissant",
    description: "Crossant every specified amount of clicks :trolley:",
    tags: ["Fun"],
    authors: [
        { name: "SomeAspy", id: "516750892372852754" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,

    start() {
        croissant = audio.createAudioPlayer(CROISSANT_URL, { persistent: true });
    },

    stop() {
        counter = 0;
        croissant?.delete();
        croissant = null;
    },

    onBeforeMessageSend() {
        const trigger = Math.max(1, Math.floor(Number(settings.store.amount) || 10));
        counter += 1;
        if (counter % trigger === 0) {
            counter = 0;
            playCroissant();
        }
    },

    commands: [
        {
            name: "croissant",
            description: "Play the croissant sound right now",
            usage: "/croissant",
            execute() {
                playCroissant();
                return { cancel: true };
            },
        },
    ],
});
