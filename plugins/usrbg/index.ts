import { definePluginSettings } from "@api/Settings";
import { UserProfileStore, UserStore } from "@api/Stores";
import { setUsrbgBanners, usrbgBanner } from "@utils/native";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    nitroFirst: {
        description: "Banner to use if both Nitro and USRBG banners are present",
        type: OptionType.SELECT,
        options: [
            { label: "Nitro banner", value: true, default: true },
            { label: "USRBG banner", value: false },
        ],
    },
    voiceBackground: {
        hidden: true,
        description: "Use USRBG banners as voice chat backgrounds",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
});

let generation = 0;
let pending: Promise<void> | undefined;

async function load(token: number) {
    try {
        const response = await fetch("https://usrbg.is-hardly.online/users");
        if (!response.ok) throw new Error("USRBG returned " + response.status);
        const list = await response.text();
        if (generation === token) setUsrbgBanners?.(list);
    } catch (error) {
        if (generation === token) console.error("Could not load USRBG", error);
    }
}

definePlugin({
    name: "USRBG",
    description: "Displays user banners from USRBG, allowing anyone to get a banner without Nitro",
    tags: ["Appearance", "Customisation"],
    authors: [Devs.AutumnVN, Devs.katlyn, Devs.pylix, Devs.TheKodeToad],
    isVencord: true,
    settings,
    start() {
        pending = load(++generation);
    },
    stop() {
        generation++;
        pending = undefined;
        setUsrbgBanners?.(null);
    },
    renderProfileSection: {
        priority: 100,
        includeModal: true,
        async render({ userId }) {
            const token = generation;
            await pending;
            if (generation !== token || !pending) return null;
            if (settings.store.nitroFirst && (UserProfileStore.getUserProfile(userId)?.banner || UserStore.getUser(userId)?.banner)) return null;
            const src = usrbgBanner?.(userId);
            return src ? { type: "image", src, height: 100, radius: 8 } : null;
        },
    },
});
