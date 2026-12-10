const { OptionType, definePlugin, definePluginSettings, storage, ui, native } = equicord;

const FMT_KEY = "format";
const DEFAULT_FMT = "{equicordIcon} Equicord {equicordVersion} ({equicordHash})";

let formatError: string | null = null;
let removeSlot: (() => void) | null = null;

function formatBanner(template: string): string {
    const info = native.getDebugInfo?.();
    const shortHash = info?.gitHash ? info.gitHash.slice(0, 9) : "unknown";
    return template
        .replace(/\{discordIcon\}/g, "◈")
        .replace(/\{devbannerIcon\}/g, "⚙")
        .replace(/\{equicordIcon\}/g, "◆")
        .replace(/\{clientIcon\}/g, "▣")
        .replace(/\{electronIcon\}/g, "⚛")
        .replace(/\{chromiumIcon\}/g, "◎")
        .replace(/\{buildChannel\}/g, "Phoenix")
        .replace(/\{buildNumber\}/g, info?.equicordVersion || "dev")
        .replace(/\{buildHash\}/g, shortHash)
        .replace(/\{equicordName\}/g, "Equicord")
        .replace(/\{equicordVersion\}/g, info?.equicordVersion || "dev")
        .replace(/\{equicordHash\}/g, shortHash)
        .replace(/\{equicordPlatform\}/g, info ? `${info.os}/${info.arch}` : "Phoenix")
        .replace(/\{clientName\}/g, "Discord Phoenix")
        .replace(/\{clientVersion\}/g, info?.equicordVersion || "dev")
        .replace(/\{equibopHash\}/g, "Not Supported")
        .replace(/\{equibopPlatform\}/g, "Phoenix")
        .replace(/\{electronVersion\}/g, "N/A (GPUI)")
        .replace(/\{chromiumVersion\}/g, "N/A (GPUI)")
        .replace(/\{os\}/g, info?.os || "unknown")
        .replace(/\{arch\}/g, info?.arch || "unknown")
        .replace(/\\n|\{newline\}/g, "\n");
}

function updateBannerSlot(): void {
    if (!removeSlot) return;
    const rendered = formatBanner(storage.get<string>(FMT_KEY, DEFAULT_FMT));
    ui.headerBar.update("discord-dev-banner", {
        label: rendered.replace(/\n+/g, " | "),
        tooltip: `${rendered}\nClick to copy & inspect build info`,
    });
}

const settings = definePluginSettings({
    format: {
        type: OptionType.COMPONENT,
        description: "Developer banner format template",
        restartNeeded: true,
        render(): Equicord.UiNode {
            const current = storage.get<string>(FMT_KEY, DEFAULT_FMT);
            return {
                type: "stack",
                gap: 8,
                children: [
                    {
                        type: "card",
                        gap: 4,
                        padding: 10,
                        bordered: true,
                        children: [
                            { type: "heading", title: "Preview" },
                            { type: "text", text: formatBanner(current), color: "text" },
                        ],
                    },
                    {
                        type: "input",
                        id: "dev-banner-fmt",
                        value: current,
                        placeholder: DEFAULT_FMT,
                        action: "set-format",
                    },
                    ...(formatError
                        ? [{
                            type: "notice" as const,
                            icon: "icons/CircleError.svg",
                            color: "danger" as const,
                            text: formatError,
                        }]
                        : []),
                    {
                        type: "text",
                        text: "Variables: {discordIcon} {devbannerIcon} {buildChannel} {buildNumber} {buildHash} {equicordIcon} {equicordName} {equicordVersion} {equicordHash} {equicordPlatform} {equibopHash} {equibopPlatform} {clientIcon} {clientName} {clientVersion} {electronIcon} {electronVersion} {chromiumIcon} {chromiumVersion} {os} {arch} {newline}",
                        color: "muted",
                    },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "button", id: "dev-banner-reset", label: "Reset Default", icon: "icons/Retry.svg", variant: "secondary", action: "reset-format" },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            if (action === "reset-format") {
                formatError = null;
                storage.set(FMT_KEY, DEFAULT_FMT);
                updateBannerSlot();
                native.showToast?.("DiscordDevBanner: reset format to default", "info");
                return;
            }
            if (action === "set-format" && typeof value === "string") {
                const next = value.trim();
                if (!next) {
                    formatError = "Format cannot be empty.";
                    native.showToast?.("Format cannot be empty.", "warning");
                    return;
                }
                formatError = null;
                storage.set(FMT_KEY, next);
                updateBannerSlot();
            }
        },
    },
});

definePlugin({
    name: "DiscordDevBanner",
    description: "Enables the Discord developer banner, in which displays the build-ID",
    tags: ["Appearance", "Console", "Developers"],
    authors: [
        { name: "krystalskullofficial", id: "929208515883569182" },
        { name: "thororen", id: "848339671629299742" },
    ],
    settings,

    start() {
        const rendered = formatBanner(storage.get<string>(FMT_KEY, DEFAULT_FMT));
        removeSlot = ui.headerBar.add("discord-dev-banner", {
            icon: "icons/Bug.svg",
            label: rendered.replace(/\n+/g, " | "),
            tooltip: `${rendered}\nClick to copy & inspect build info`,
            color: "muted",
            onClick() {
                const info = native.getDebugInfo?.();
                const currentRendered = formatBanner(storage.get<string>(FMT_KEY, DEFAULT_FMT));
                const details = info
                    ? [
                        currentRendered,
                        `Version: ${info.equicordVersion} (${info.gitHash})`,
                        `Platform: ${info.os}/${info.arch}`,
                        `Plugins: ${info.enabledCount}/${info.totalPlugins} enabled (${info.userplugins.length} userplugins)`,
                        `Commands: ${info.commandCount} | Styles: ${info.styleCount} | Badges: ${info.badgeCount}`,
                    ].join("\n")
                    : currentRendered;
                const copyText = info?.summary || details;
                native.copyToClipboard?.(copyText);
                native.showToast?.("Copied build & debug info to clipboard.", "success");
                ui.modals.alert("Discord Dev Banner — Build Info", details);
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
        formatError = null;
    },
});
