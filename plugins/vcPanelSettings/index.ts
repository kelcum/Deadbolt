import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    title1: {
        hidden: true,
        type: OptionType.COMPONENT,
        description: "",
        render(): Equicord.UiNode {
            return { type: "heading", title: "Appearance" };
        },
    },
    uncollapseSettingsByDefault: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: false,
        description: "Automatically uncollapse voice settings by default",
    },
    title2: {
        hidden: true,
        type: OptionType.COMPONENT,
        description: "",
        render(): Equicord.UiNode {
            return { type: "heading", title: "Settings to show" };
        },
    },
    outputVolume: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show an output volume slider",
    },
    inputVolume: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show an input volume slider",
    },
    outputDevice: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show an output device selector",
    },
    inputDevice: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show an input device selector",
    },
    camera: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: false,
        description: "Show a camera selector",
    },
    title3: {
        hidden: true,
        type: OptionType.COMPONENT,
        description: "",
        render(): Equicord.UiNode {
            return { type: "heading", title: "Headers to show" };
        },
    },
    showOutputVolumeHeader: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show header above output volume slider",
    },
    showInputVolumeHeader: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show header above input volume slider",
    },
    showOutputDeviceHeader: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: false,
        description: "Show header above output device selector",
    },
    showInputDeviceHeader: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: false,
        description: "Show header above input device selector",
    },
    showVideoDeviceHeader: {
        hidden: true,
        type: OptionType.BOOLEAN,
        default: false,
        description: "Show header above camera selector",
    },
});

definePlugin({
    name: "VCPanelSettings",
    description: "Control voice settings right from the voice panel",
    tags: ["Utility", "Voice"],
    authors: [Devs.nin0dev],
    settings,
});
