import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { profileBanners, setMemberBanners } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const DATASTORE_KEY = "bannersEverywhere";
const CACHE_DELAY = 5000;

let data: Record<string, { url: string; fetchedAt: number; }> | undefined;
let generation = 0;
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
}

definePlugin({
    name: "BannersEverywhere",
    description: "Displays banners in the member list ",
    tags: ["Appearance", "Customisation"],
    authors: [Devs.ImLvna, Devs.AutumnVN],
    settings,

    async start() {
        const token = ++generation;
        const saved = await DataStore.get<typeof data>(DATASTORE_KEY);
        if (token !== generation) return;
        data = saved ?? {};
        refresh(true);
    },

    stop() {
        generation++;
        data = undefined;
        clearTimeout(timer);
        timer = undefined;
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
