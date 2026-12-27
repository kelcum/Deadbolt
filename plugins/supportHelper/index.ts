import { isPluginEnabled, plugins } from "@api/PluginManager";
import { RestAPI } from "@api/RestAPI";
import { Settings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { getUserSettingLazy } from "@api/UserSettings";
import { Devs, EquicordDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import { showAlert } from "@utils/modal";
import { getDebugInfo } from "@utils/native";
import definePlugin from "@utils/types";

const GUILD_ID = "1173279886065029291";
const ShowCurrentGame = getUserSettingLazy<boolean>("status", "showCurrentGame")!;
const ShowEmbeds = getUserSettingLazy<boolean>("textAndImages", "renderEmbeds")!;
const PLATFORM_NAMES: Record<string, string> = { windows: "Windows", linux: "Linux", macos: "MacOS" };

function isAnyPluginDev(id: string | undefined) {
    return !!id && [...Object.values(Devs), ...Object.values(EquicordDevs)].some(dev => dev.id === id);
}

function canUseCommands(ctx: Equicord.CommandContext) {
    return isAnyPluginDev(UserStore.getCurrentUser()?.id) || ctx.guild?.id === GUILD_ID;
}

function generateDebugInfoMessage() {
    const debug = getDebugInfo?.();
    const hash = debug?.gitHash;
    const built = (debug?.buildTimestamp ?? 0) * 1000;
    const version = [`v${debug?.equicordVersion ?? "unknown"}`];
    if (hash) version.push(`[${hash.slice(0, 7)}](<https://github.com/kelcum/Deadbolt/commit/${hash}>)`);
    if (built > 0 && built <= 8.64e15) version.push(new Date(built).toISOString().slice(0, 10));

    const info = {
        Deadbolt: version.join(" • "),
        Client: ["Discord Phoenix", debug?.buildChannel, debug?.clientVersion, debug?.buildId].filter(Boolean).join(" "),
        Platform: `${PLATFORM_NAMES[debug?.os ?? ""] ?? debug?.os ?? "Unknown"} (${debug?.arch ?? "unknown"})`,
    };

    const potentiallyProblematicPlugins = [
        "NoRPC", "NoProfileThemes", "NoMosaic", "NoRoleHeaders", "NoSystemBadge",
        "AlwaysAnimate", "ClientTheme", "Ingtoninator", "NeverPausePreviews",
        "IdleAutoRestart",
    ].filter(isPluginEnabled).sort();

    if (isPluginEnabled("CustomIdle") && Settings.plugins.CustomIdle?.idleTimeout === 0) {
        potentiallyProblematicPlugins.push("CustomIdle");
    }

    const potentiallyProblematicPluginsNote = "-# Note: These plugins might not be the cause of your problem. They are simply plugins that cause common issues.";

    const commonIssues = {
        "Activity Sharing Disabled": ShowCurrentGame.getSetting() === false,
        "Link Embeds Disabled": ShowEmbeds.getSetting() === false,
        "Deadbolt Debug Build": debug?.debugBuild,
        "Build Over Two Weeks Old": built > 0 && Date.now() - built > 14 * 86400000,
        "Has UserPlugins": !!debug?.userplugins.length,
        [`Potentially Problematic Plugins: ${potentiallyProblematicPlugins.join(", ")}\n${potentiallyProblematicPluginsNote}`]: potentiallyProblematicPlugins.length,
    };

    let content = `>>> ${Object.entries(info).map(([k, v]) => `**${k}**: ${v}`).join("\n")}`;
    content += "\n" + Object.entries(commonIssues)
        .filter(([, v]) => v).map(([k]) => `⚠️ ${k}`)
        .join("\n");

    return content.trim();
}

async function uploadPluginListFile(channelId: string, fileContent: string, filename: string) {
    const bytes = new TextEncoder().encode(fileContent);
    const { body } = await RestAPI.post({
        url: `/channels/${channelId}/attachments`,
        body: { files: [{ id: "0", filename, file_size: bytes.byteLength }] },
    });
    const attachment = body.attachments[0];

    const put = await fetch(attachment.upload_url, { method: "PUT", headers: { "Content-Type": "text/plain" }, body: bytes });
    if (!put.ok) throw new Error(`Upload failed with status ${put.status}`);

    await RestAPI.post({
        url: `/channels/${channelId}/messages`,
        body: {
            flags: 0,
            channel_id: channelId,
            content: `⚠️ Plugin list attached as file due to high plugin count (${fileContent.split("\n").filter(l => l.startsWith("  -")).length} plugins enabled)`,
            nonce: String((BigInt(Date.now() - 1420070400000) << 22n)),
            sticker_ids: [],
            type: 0,
            attachments: [{
                id: "0",
                filename,
                uploaded_filename: attachment.upload_filename,
            }],
        },
    });
}

function generatePluginList() {
    const userPlugins = new Set(getDebugInfo?.()?.userplugins);

    const enabledPlugins = Object.keys(plugins)
        .filter(p => isPluginEnabled(p) && !p.endsWith("API") && !plugins[p].required);

    const enabledStockPlugins = enabledPlugins.filter(p => !userPlugins.has(p)).sort();
    const enabledUserPlugins = enabledPlugins.filter(p => userPlugins.has(p)).sort();

    const user = UserStore.getCurrentUser();

    if (enabledPlugins.length > 100 && !isAnyPluginDev(user?.id)) {
        showAlert(
            "Warning: High Plugin Count",
            "You have more than 100 plugins enabled.\n\nDue to the sheer amount of plugins, you may not receive support.\n\nYour issue is likely caused by plugin conflicts.\n\nPlease consider disabling some plugins to troubleshoot.\n\nYour plugin list will be sent as a text file.",
        );

        const fileContent = [
            `Enabled Stock Plugins (${enabledStockPlugins.length}):`,
            ...enabledStockPlugins.map(p => `  - ${p}`),
            "",
        ];

        if (enabledUserPlugins.length) {
            fileContent.push(
                `Enabled User Plugins (${enabledUserPlugins.length}):`,
                ...enabledUserPlugins.map(p => `  - ${p}`),
                "",
            );
        }

        fileContent.push(
            "---",
            `Total Enabled Plugins: ${enabledPlugins.length}`,
            "Warning: Due to the high number of enabled plugins, support may be limited.",
        );

        return {
            uploadFile: true,
            fileContent: fileContent.join("\n"),
            filename: `${user?.username}-plugins.txt`,
        };
    }

    let content = `**Enabled Plugins (${enabledStockPlugins.length}):**\n\`\`\`\n${enabledStockPlugins.join(", ")}\n\`\`\``;

    if (enabledUserPlugins.length) {
        content += `**Enabled UserPlugins (${enabledUserPlugins.length}):**\n\`\`\`\n${enabledUserPlugins.join(", ")}\n\`\`\``;
    }

    return content;
}

definePlugin({
    name: "SupportHelper",
    required: true,
    description: "Helps us provide support to you",
    authors: [Devs.Ven],
    isVencord: true,
    tags: ["Utility"],

    commands: [
        {
            name: "equicord-debug",
            description: "Send Deadbolt debug info",
            predicate: canUseCommands,
            execute: () => ({ content: generateDebugInfoMessage() }),
        },
        {
            name: "equicord-plugins",
            description: "Send Deadbolt plugin list",
            predicate: canUseCommands,
            execute: async (_, ctx) => {
                const pluginList = generatePluginList();

                if (typeof pluginList === "string") {
                    return { content: pluginList };
                }
                try {
                    await uploadPluginListFile(ctx.channel.id, pluginList.fileContent, pluginList.filename);
                    return;
                } catch (e) {
                    log.error("Failed to upload plugin list:", e);
                    return { content: "Failed to upload plugin list file. Please try again." };
                }
            },
        },
    ],
});
