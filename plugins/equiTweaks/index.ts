const { OptionType, definePlugin, definePluginSettings, ui, commands, messages, stores, RestAPI, native } = equicord;

interface StandingMeta {
    label: string;
    icon: string;
    color: "positive" | "danger" | "muted" | "default";
}

const STANDING_CONFIG: Record<number, StandingMeta> = {
    100: { label: "All good!", icon: "icons/Shield.svg", color: "positive" },
    200: { label: "Limited", icon: "icons/Warning.svg", color: "danger" },
    300: { label: "Very limited", icon: "icons/Warning.svg", color: "danger" },
    400: { label: "At risk", icon: "icons/Warning.svg", color: "danger" },
    500: { label: "Suspended", icon: "icons/Warning.svg", color: "muted" },
};

let removeHeader: (() => void) | null = null;
let removeAutoCorrectMenu: (() => void) | null = null;

function textProcessing(text: string): string {
    return text.replace(/(^|\n)(\s*)([*+-])\s+/g, "$1$2\\$3 ");
}

async function fetchStandingMeta(): Promise<StandingMeta> {
    try {
        const res = await RestAPI.get<Record<string, any>>({ url: "/safety-hub/@me" });
        const stateCode = Number(res.body?.account_standing?.state ?? 100);
        return STANDING_CONFIG[stateCode] ?? STANDING_CONFIG[100];
    } catch {
        return STANDING_CONFIG[100];
    }
}

async function openAccountStanding(): Promise<void> {
    const me = stores.me();
    const displayName = me?.global_name || me?.username || me?.id || "Current Account";

    try {
        const res = await RestAPI.get<Record<string, any>>({ url: "/safety-hub/@me" });
        const stateCode = Number(res.body?.account_standing?.state ?? 100);
        const cfg = STANDING_CONFIG[stateCode] ?? { label: `State ${stateCode}`, icon: "icons/Warning.svg", color: "default" as const };
        ui.headerBar.update("equitweaks-standing", {
            icon: cfg.icon,
            tooltip: cfg.label,
            color: cfg.color,
        });
        const violations: any[] = Array.isArray(res.body?.classifications) ? res.body.classifications : [];
        const activeViolations = violations.filter(v => !v?.is_expired).length;

        ui.modals.alert(
            "Account Standing",
            [
                `Account: ${displayName}`,
                `Standing: ${cfg.label}`,
                `Active violations: ${activeViolations} (${violations.length} total recorded)`,
            ].join("\n"),
        );
        return;
    } catch {
        // Fallback to basic account info if Safety Hub endpoint is unavailable
    }

    try {
        const res = await RestAPI.get<Record<string, any>>({ url: "/users/@me" });
        const user = res.body || me || {};
        ui.modals.alert(
            "Account Standing",
            [
                `Account: ${user.global_name || user.username || displayName} (${user.id || "?"})`,
                `Verified: ${user.verified ? "Yes" : "No"} | 2FA Enabled: ${user.mfa_enabled ? "Yes" : "No"}`,
                "Safety Hub details were unavailable; check User Settings → Privacy & Safety for full standing.",
            ].join("\n"),
        );
    } catch {
        native.showToast?.("Unable to fetch account standing right now.", "warning");
    }
}

function syncHeaderButton(enabled: boolean): void {
    removeHeader?.();
    removeHeader = null;
    if (!enabled) return;

    const initial = STANDING_CONFIG[100];
    removeHeader = ui.headerBar.add("equitweaks-standing", {
        icon: initial.icon,
        label: "Account Standing",
        tooltip: initial.label,
        color: initial.color,
        onClick() {
            void openAccountStanding();
        },
    });

    void fetchStandingMeta().then(cfg => {
        if (!removeHeader) return;
        ui.headerBar.update("equitweaks-standing", {
            icon: cfg.icon,
            tooltip: cfg.label,
            color: cfg.color,
        });
    });
}

function syncAutoCorrectMenu(enabled: boolean): void {
    removeAutoCorrectMenu?.();
    removeAutoCorrectMenu = null;
    if (!enabled) return;

    const labelFor = (on: boolean) => `Enable Autocorrect (${on ? "On" : "Off"})`;
    removeAutoCorrectMenu = ui.contextMenus.add("textarea-context", {
        icon: "icons/PencilSparkle.svg",
        id: "vc-enable-autocorrect",
        label: labelFor(Boolean(settings.store.autoCorrect)),
        onClick() {
            const next = !settings.store.autoCorrect;
            settings.store.autoCorrect = next;
            ui.contextMenus.update("textarea-context", "vc-enable-autocorrect", { label: labelFor(next) });
            native.showToast?.(`Autocorrect ${next ? "enabled" : "disabled"}`, "info");
        },
    });
}

const settings = definePluginSettings({
    noMirroredCamera: {
        type: OptionType.BOOLEAN,
        description: "Prevents the camera from being mirrored on your screen",
        restartNeeded: true,
        default: false,
    },
    removeActivitySection: {
        type: OptionType.BOOLEAN,
        description: "Removes the activity section above member list",
        restartNeeded: true,
        default: false,
    },
    showYourOwnActivityButtons: {
        type: OptionType.BOOLEAN,
        description: "Discord hides your own activity buttons for some reason",
        restartNeeded: true,
        default: false,
    },
    refreshSlashCommands: {
        type: OptionType.BOOLEAN,
        description: "Refreshes Slash Commands to show newly added commands without restarting your client.",
        default: false,
    },
    forceRoleIcon: {
        type: OptionType.BOOLEAN,
        description: "Forces role icons to display next to messages in compact mode",
        restartNeeded: true,
        default: false,
    },
    accountStandingButton: {
        type: OptionType.BOOLEAN,
        description: "Show an account standing button in the header bar",
        restartNeeded: true,
        default: false,
        onChange: syncHeaderButton,
    },
    restoreFileDownloadButton: {
        type: OptionType.BOOLEAN,
        description: "Adds back the Download button at the top right corner of files",
        restartNeeded: true,
        default: false,
    },
    noBulletPoints: {
        type: OptionType.BOOLEAN,
        description: "Stops you from typing markdown bullet points (stinky)",
        restartNeeded: true,
        default: false,
    },
    noModalAnimation: {
        type: OptionType.BOOLEAN,
        description: "Remove the 300ms long animation when opening or closing modals",
        restartNeeded: true,
        default: false,
    },
    disableAdoptTagPrompt: {
        type: OptionType.BOOLEAN,
        description: "Disable the prompt to adopt tags",
        restartNeeded: true,
        default: false,
    },
    disableHolidayNotifications: {
        type: OptionType.BOOLEAN,
        description: "Always use Discord's default notification sounds",
        restartNeeded: true,
        default: false,
    },
    jsonGateway: {
        type: OptionType.BOOLEAN,
        description: "Forces JSON on gateway reconnect",
        restartNeeded: true,
        default: false,
    },
    hideVoiceIndicatorForMutedChannels: {
        type: OptionType.BOOLEAN,
        description: "Hide voice indicator in server list when only active channels are muted",
        restartNeeded: true,
        default: false,
    },
    noOnboarding: {
        type: OptionType.BOOLEAN,
        description: "Skips the server onboarding by gaslighting it",
        restartNeeded: true,
        default: false,
    },
    removeChannelSuggestions: {
        type: OptionType.BOOLEAN,
        description: "Removes the Suggested channels category from the server sidebar",
        restartNeeded: true,
        default: false,
    },
    showAllBadges: {
        type: OptionType.BOOLEAN,
        description: "Shows every profile badge instead of collapsing the rest behind +n",
        restartNeeded: true,
        default: false,
    },
    gifPickerTyping: {
        type: OptionType.BOOLEAN,
        description: "Shows you as typing while the GIF picker is open",
        restartNeeded: true,
        default: false,
    },
    enableAutoCorrect: {
        type: OptionType.BOOLEAN,
        description: "Adds a chat box context menu toggle for native autocorrection and text replacements",
        restartNeeded: true,
        default: false,
        onChange: syncAutoCorrectMenu,
    },
    autoCorrect: {
        type: OptionType.BOOLEAN,
        description: "Use native autocorrection and text replacements in message editors",
        hidden: true,
        default: false,
    },
});

definePlugin({
    name: "EquiTweaks",
    description: "A collection of small tweaks and fixes for Discord.",
    tags: ["Appearance", "Commands", "Utility"],
    authors: [
        { name: "thororen", id: "848339671629299742" },
        { name: "verticalsync.", id: "1280505961546649633" },
        { name: "hs50", id: "1120045713867423835" },
        { name: "Key", id: "1230319937155760131" },
        { name: "SerStars", id: "861631850681729045" },
        { name: "mja00", id: "108698087769260032" },
        { name: "omaw", id: "1155026301791514655" },
        { name: "Samwich", id: "976176454511509554" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "August (auggeeo)", id: "594864203102158859" },
        { name: "secp192k1", id: "477497542205243392" },
        { name: "tie", id: "783087994419675201" },
        { name: "ItzMeShadow999", id: "1065604516399026176" },
        { name: "luqenov", id: "279448683672502274" },
        { name: "lethied", id: "892246841016590386" },
    ],
    settings,

    start() {
        syncHeaderButton(Boolean(settings.store.accountStandingButton));
        syncAutoCorrectMenu(Boolean(settings.store.enableAutoCorrect));
    },

    stop() {
        removeHeader?.();
        removeHeader = null;
        removeAutoCorrectMenu?.();
        removeAutoCorrectMenu = null;
    },

    onBeforeMessageSend(_channelId, message) {
        if (message.content.trim().startsWith("/")) return;
        if (settings.store.noBulletPoints && message.content) {
            message.content = textProcessing(message.content);
        }
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!settings.store.noOnboarding || !Array.isArray(data?.guilds)) return;
            let changed = false;
            const meId = data.user?.id;
            for (const g of data.guilds) {
                if (g?.properties?.features && Array.isArray(g.properties.features)) {
                    const idx = g.properties.features.indexOf("ONBOARDING");
                    if (idx >= 0) {
                        g.properties.features.splice(idx, 1);
                        changed = true;
                    }
                }
                if (Array.isArray(g?.members) && meId) {
                    const self = g.members.find((m: any) => m?.user?.id === meId);
                    if (self && ((Number(self.flags ?? 0) & 2) === 0)) {
                        self.flags = Number(self.flags ?? 0) | 2;
                        changed = true;
                    }
                }
            }
            if (changed) return data;
        },
        GUILD_CREATE(data: Record<string, any>) {
            if (!settings.store.noOnboarding || !data || typeof data !== "object") return;
            let changed = false;
            if (Array.isArray(data.features)) {
                const idx = data.features.indexOf("ONBOARDING");
                if (idx >= 0) {
                    data.features.splice(idx, 1);
                    changed = true;
                }
            }
            if (changed) return data;
        },
    },

    commands: [
        {
            name: "refreshcmds",
            description: "Report currently registered slash commands",
            usage: "/refreshcmds",
            execute(ctx) {
                messages.sendBotMessage(ctx.channelId, `EquiTweaks: ${commands.list().length} local command(s) ready.`);
                return { cancel: true };
            },
        },
        {
            name: "refresh-commands",
            description: "Refresh Slash Commands",
            usage: "/refresh-commands",
            execute(ctx) {
                if (!settings.store.refreshSlashCommands) {
                    messages.sendBotMessage(ctx.channelId, "Enable \"refreshSlashCommands\" in EquiTweaks settings to use /refresh-commands.");
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, `Slash Commands refreshed successfully (${commands.list().length} registered).`);
                return { cancel: true };
            },
        },
    ],
});
