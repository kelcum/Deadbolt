const { OptionType, definePlugin, definePluginSettings } = equicord;

definePlugin({
    name: "AutoZipper",
    description: "Automatically zips specified file types and folders before uploading to Discord",
    tags: ["Chat", "Organisation"],
    authors: [{ name: "Snowy", id: "1183482753375809537" }],
    settings: definePluginSettings({
        extensions: {
            type: OptionType.STRING,
            description: "Comma-separated list of file extensions to auto-zip (e.g., .psd,.blend,.exe,.dmg)",
            default: ".psd,.blend,.exe,.dmg,.app,.apk,.iso",
        },
    }),
});
