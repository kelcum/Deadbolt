import { EquicordDevs } from "../shared/constants";

const { OptionType, definePlugin, definePluginSettings } = equicord;

definePlugin({
    name: "AutoZipper",
    description: "Automatically zips specified file types and folders before uploading to Discord",
    tags: ["Chat", "Organisation"],
    authors: [EquicordDevs.SSnowly],
    settings: definePluginSettings({
        extensions: {
            type: OptionType.STRING,
            description: "Comma-separated list of file extensions to auto-zip (e.g., .psd,.blend,.exe,.dmg)",
            default: ".psd,.blend,.exe,.dmg,.app,.apk,.iso",
        },
    }),
});
