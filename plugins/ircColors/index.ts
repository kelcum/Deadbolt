import { definePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { Devs } from "@utils/constants";
import { setIrcColors } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

function refresh() {
    const { seed, saturation, lightness, applyColorOnlyInDms, applyColorOnlyToUsersWithoutColor } = settings.store;
    setIrcColors?.({
        seed, saturation, lightness,
        dmsOnly: applyColorOnlyInDms,
        keepRoles: applyColorOnlyToUsersWithoutColor,
        members: settings.store.memberListColors,
        me: UserStore.getCurrentUser()?.id,
    });
}

const settings = definePluginSettings({
    lightness: {
        onChange: refresh,
        description: "Lightness, in %. Change if the colors are too light or too dark",
        type: OptionType.NUMBER,
        default: 70,
        min: 0,
        max: 100,
    },
    saturation: {
        onChange: refresh,
        description: "Saturation, in %. Change if the colors are too vibrant or dull",
        type: OptionType.NUMBER,
        default: 100,
        min: 0,
        max: 100,
    },
    seed: {
        onChange: refresh,
        description: "Changing this will shuffle everyone's username color to a new color",
        type: OptionType.STRING,
        default: "",
    },
    memberListColors: {
        description: "Replace role colors in the member list",
        onChange: refresh,
        type: OptionType.BOOLEAN,
        default: true,
    },
    applyColorOnlyToUsersWithoutColor: {
        onChange: refresh,
        description: "Apply colors only to users who don't have a predefined color",
        restartNeeded: false,
        type: OptionType.BOOLEAN,
        default: false,
    },
    applyColorOnlyInDms: {
        onChange: refresh,
        displayName: "Apply Color Only In DMs",
        description: "Apply colors only in direct messages; do not apply colors in servers.",
        restartNeeded: false,
        type: OptionType.BOOLEAN,
        default: false,
    },
});

definePlugin({
    name: "IrcColors",
    description: "Makes username colors in chat unique, like in IRC clients",
    tags: ["Appearance", "Customisation"],
    authors: [Devs.Grzesiek11, Devs.jamesbt365],
    isVencord: true,
    settings,
    start: refresh,
    gateway: { READY: refresh },
    stop() {
        setIrcColors?.(null);
    },
});
