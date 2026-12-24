import * as DataStore from "@api/DataStore";
import { isPluginEnabled } from "@api/PluginManager";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { profileBanners, setMemberBanners, setUsrbgBanners } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const DATASTORE_KEY = "bannersEverywhere";
const CACHE_DELAY = 5000;

let data: Record<string, { url: string; fetchedAt: number; }> | undefined;
let usrbgLoaded = false;
let timer: ReturnType<typeof setTimeout> | undefined;

const settings = definePluginSettings({
    animate: {
        description: "Animate banners",
        type: OptionType.BOOLEAN,
        default: false,
    },
    preferNameplate: {
        description: "prefer nameplate over banner",
        type: OptionType.BOOLEAN,
        default: false,
    },
});

async function loadUsrbg() {
    if (usrbgLoaded || !isPluginEnabled("USRBG")) return;
    usrbgLoaded = true;
    try {
        const res = await fetch("https://usrbg.is-hardly.online/users");
        if (!res.ok) throw new Error(`USRBG answered ${res.status}`);
        setUsrbgBanners?.(await res.text());
    } catch (err) {
        usrbgLoaded = false;
        console.error("Could not load the USRBG banners", err);
    }
}

function refresh(initial = false) {
    if (!data) return;
    let changed = false;
    for (const [userId, { banner, fetchedAt }] of Object.entries(profileBanners?.() ?? {})) {
        if (data[userId]?.fetchedAt >= fetchedAt) continue;
        const url = `https://cdn.discordapp.com/banners/${userId}/${banner}.${banner.startsWith("a_") ? "gif" : "png"}?size=480`;
        data[userId] = { url, fetchedAt };
        changed = true;
    }
    if (initial || changed) {
        setMemberBanners?.(Object.fromEntries(Object.entries(data).map(([userId, { url }]) => [userId, url])));
    }
    if (changed) void DataStore.set(DATASTORE_KEY, data);
    void loadUsrbg();
}

definePlugin({
    name: "BannersEverywhere",
    description: "Displays banners in the member list ",
    tags: ["Appearance", "Customisation"],
    authors: [Devs.ImLvna, Devs.AutumnVN],
    settings,

    async start() {
        data = await DataStore.get(DATASTORE_KEY) ?? {};
        refresh(true);
    },

    stop() {
        clearTimeout(timer);
        timer = undefined;
        data = undefined;
        setMemberBanners?.(null);
    },

    gateway: {
        READY() {
            refresh();
        },
    },

    renderProfileSection: {
        render() {
            timer ??= setTimeout(() => {
                timer = undefined;
                refresh();
            }, CACHE_DELAY);
            return null;
        },
    },
});
