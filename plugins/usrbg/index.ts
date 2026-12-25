import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { setUsrbgBanners } from "@utils/native";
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
        description: "Use USRBG banners as voice chat backgrounds",
        type: OptionType.BOOLEAN,
        default: true,
        restartNeeded: true,
    },
});

let generation = 0;
let base = "";
let users: Record<string, string> = {};

definePlugin({
    name: "USRBG",
    description: "Displays user banners from USRBG, allowing anyone to get a banner without Nitro",
    tags: ["Appearance", "Customisation"],
    authors: [Devs.AutumnVN, Devs.katlyn, Devs.pylix, Devs.TheKodeToad],
    isVencord: true,
    settings,

    async start() {
        const run = ++generation;
        try {
            const response = await fetch("https://usrbg.is-hardly.online/users");
            if (!response.ok) return;
            const data = await response.json();
            if (generation !== run || !data) return;
            const { endpoint, bucket, prefix, users: entries } = data;
            if (typeof endpoint !== "string" || !endpoint.startsWith("https://") || typeof bucket !== "string" || typeof prefix !== "string") return;
            if (!entries || typeof entries !== "object" || Array.isArray(entries)) return;
            base = `${endpoint}/${bucket}/${prefix}`;
            users = entries;
            setUsrbgBanners?.(JSON.stringify(data));
        } catch {
            console.error("Could not load USRBG banners");
        }
    },

    stop() {
        generation++;
        base = "";
        users = {};
        setUsrbgBanners?.(null);
    },

    renderProfileSection: {
        includeModal: true,
        render({ userId }) {
            const etag = users[userId];
            if (!etag || typeof etag !== "string") return null;
            if (settings.store.nitroFirst) {
                const profile = equicord.stores.profile(userId);
                if (profile?.user_profile?.banner || profile?.user?.banner || equicord.stores.user(userId)?.banner) return null;
            }
            return { type: "image", src: `${base}${userId}?${etag}`, height: 100, radius: 8 };
        },
    },
});
