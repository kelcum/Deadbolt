import { ApplicationCommandInputType, sendBotMessage } from "@api/Commands";
import { findGroupChildrenByChildId, NavContextMenuPatchCallback } from "@api/ContextMenu";
import { isPluginEnabled } from "@api/PluginManager";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { PresenceStore, UserStore } from "@api/Stores";
import { registerStyle } from "@api/Styles";
import { Devs, EquicordDevs } from "@utils/constants";
import { showAlert } from "@utils/modal";
import { openExternal, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

interface StandingMeta {
    label: string;
    icon: string;
    color: "positive" | "danger" | "muted" | "default";
}

interface OwnActivityButton {
    id: string;
    label: string;
    url?: string;
    metadataPath?: string;
    index: number;
}

const STANDING_CONFIG: Record<number, StandingMeta> = {
    100: { label: "All good!", icon: "icons/Shield.svg", color: "positive" },
    200: { label: "Limited", icon: "icons/Warning.svg", color: "danger" },
    300: { label: "Very limited", icon: "icons/Warning.svg", color: "danger" },
    400: { label: "At risk", icon: "icons/Warning.svg", color: "danger" },
    500: { label: "Suspended", icon: "icons/Warning.svg", color: "muted" },
};

let standing = STANDING_CONFIG[100];
let soundpackToClassic: Record<string, string> | null = null;
let removeStyle: (() => void) | undefined;
const ownButtonLookup = new Map<string, OwnActivityButton>();

function textProcessing(text: string): string {
    return text.replace(/(^|\n)(\s*)([*+-])\s+/g, "$1$2\\$3 ");
}

function isHttpUrl(value: unknown): value is string {
    return typeof value === "string" && /^https?:\/\//i.test(value) && URL.canParse(value);
}

function getSoundpackToClassic(): Record<string, string> {
    if (soundpackToClassic) return soundpackToClassic;
    const map: Record<string, string> = {};
    for (const pack of equicord.audio.soundpacks()) {
        if (pack === "classic") continue;
        const variants = equicord.audio.getSoundpackMap(pack);
        for (const [classicName, variantName] of Object.entries(variants)) {
            if (variantName && variantName !== classicName) {
                map[variantName] = classicName;
            }
        }
    }
    soundpackToClassic = map;
    return map;
}

function getOwnActivityButtons(userId: string): OwnActivityButton[] {
    const activities = PresenceStore.getPresence(userId)?.activities
        ?? PresenceStore.getStatus()?.activities;
    if (!Array.isArray(activities)) return [];
    const out: OwnActivityButton[] = [];
    for (let aIdx = 0; aIdx < activities.length; aIdx++) {
        const activity = activities[aIdx];
        const buttons = Array.isArray(activity?.buttons) ? activity.buttons : [];
        const urls = Array.isArray(activity?.metadata?.button_urls) ? activity.metadata.button_urls : [];
        const metadataPath = [userId, activity?.session_id, activity?.id].every(
            id => typeof id === "string" && /^[\w-]+$/.test(id),
        )
            ? `/users/${userId}/sessions/${activity.session_id}/activities/${activity.id}/metadata`
            : undefined;
        for (let idx = 0; idx < buttons.length; idx++) {
            const btn = buttons[idx];
            const label = typeof btn === "string" ? btn : typeof btn?.label === "string" ? btn.label : "";
            const url = isHttpUrl(urls[idx]) ? urls[idx] : isHttpUrl(btn?.url) ? btn.url : undefined;
            if (!label || (!url && !metadataPath)) continue;
            out.push({
                id: `own-activity-btn-${aIdx}-${idx}`,
                label,
                url,
                metadataPath,
                index: idx,
            });
        }
    }
    return out;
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
    const me = UserStore.getCurrentUser();
    const displayName = me?.global_name || me?.username || me?.id || "Current Account";

    try {
        const res = await RestAPI.get<Record<string, any>>({ url: "/safety-hub/@me" });
        const stateCode = Number(res.body?.account_standing?.state ?? 100);
        const cfg = STANDING_CONFIG[stateCode] ?? { label: `State ${stateCode}`, icon: "icons/Warning.svg", color: "default" as const };
        standing = cfg;
        const violations: any[] = Array.isArray(res.body?.classifications) ? res.body.classifications : [];
        const activeViolations = violations.filter(v => !v?.is_expired).length;

        showAlert(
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
        showAlert(
            "Account Standing",
            [
                `Account: ${user.global_name || user.username || displayName} (${user.id || "?"})`,
                `Verified: ${user.verified ? "Yes" : "No"} | 2FA Enabled: ${user.mfa_enabled ? "Yes" : "No"}`,
                "Safety Hub details were unavailable; check User Settings -> Privacy & Safety for full standing.",
            ].join("\n"),
        );
    } catch {
        showToast?.("Unable to fetch account standing right now.", "warning");
    }
}

const addAutoCorrectMenuItem: NavContextMenuPatchCallback = children => {
    if (!settings.store.enableAutoCorrect) return;

    const row = {
        id: "vc-enable-autocorrect",
        label: "Enable Autocorrect",
        checked: Boolean(settings.store.autoCorrect),
        onClick() {
            settings.store.autoCorrect = !settings.store.autoCorrect;
        },
    };
    const group = findGroupChildrenByChildId("spellcheck", children, true);
    if (group) {
        group.splice(group.findIndex(c => c?.id?.includes("spellcheck")) + 1, 0, row);
    } else {
        children.push([row]);
    }
};

function updateStyles() {
    const hidden = [
        settings.store.removeActivitySection && "#member-activity-section",
        settings.store.disableAdoptTagPrompt && "#guild-tag-available-coachmark, #guild-tag-available-coachmark-card",
        settings.store.removeChannelSuggestions && "#favorites-suggestions",
    ].filter(Boolean);
    removeStyle?.();
    removeStyle = hidden.length ? registerStyle("equi-tweaks", hidden.join(", ") + " { display: none; }") : undefined;
}

const settings = definePluginSettings({
    noMirroredCamera: {
        hidden: true,
        type: OptionType.BOOLEAN,
        description: "Prevents the camera from being mirrored on your screen",
        restartNeeded: true,
        default: false,
    },
    removeActivitySection: {
        type: OptionType.BOOLEAN,
        description: "Removes the activity section above member list",
        onChange: updateStyles,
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
        hidden: true,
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
    },
    restoreFileDownloadButton: {
        hidden: true,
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
        hidden: true,
        type: OptionType.BOOLEAN,
        description: "Remove the 300ms long animation when opening or closing modals",
        restartNeeded: true,
        default: false,
    },
    disableAdoptTagPrompt: {
        type: OptionType.BOOLEAN,
        description: "Disable the prompt to adopt tags",
        onChange: updateStyles,
        default: false,
    },
    disableHolidayNotifications: {
        type: OptionType.BOOLEAN,
        description: "Always use Discord's default notification sounds",
        restartNeeded: true,
        default: false,
    },
    jsonGateway: {
        hidden: true,
        type: OptionType.BOOLEAN,
        description: "Forces JSON on gateway reconnect",
        restartNeeded: true,
        default: false,
    },
    hideVoiceIndicatorForMutedChannels: {
        hidden: true,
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
        description: "Hide suggested channels in Favorites",
        onChange: updateStyles,
        default: false,
    },
    showAllBadges: {
        hidden: true,
        type: OptionType.BOOLEAN,
        description: "Shows every profile badge instead of collapsing the rest behind +n",
        restartNeeded: true,
        default: false,
    },
    gifPickerTyping: {
        hidden: true,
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
    authors: [Devs.thororen, Devs.nyx, EquicordDevs.Naibuu, EquicordDevs.keircn, Devs.SerStars, EquicordDevs.mart, EquicordDevs.omaw, Devs.Samwich, Devs.AutumnVN, EquicordDevs.auggeeo, EquicordDevs.secp192k1, EquicordDevs.tie, EquicordDevs.itzmeshadow999, EquicordDevs.luqenov, EquicordDevs.lethied],
    settings,
    contextMenus: {
        "textarea-context": addAutoCorrectMenuItem,
    },
    headerBarButton: {
        icon: "icons/Shield.svg",
        render: () => settings.store.accountStandingButton ? {
            icon: standing.icon,
            label: "Account Standing",
            tooltip: standing.label,
            color: standing.color,
            onClick() {
                void openAccountStanding();
            },
        } : null,
    },

    renderProfileSection: {
        render({ userId }) {
            if (!settings.store.showYourOwnActivityButtons || isPluginEnabled("CustomRPC")) return null;
            if (userId !== UserStore.getCurrentUser()?.id) return null;
            const buttons = getOwnActivityButtons(userId);
            ownButtonLookup.clear();
            if (!buttons.length) return null;
            for (const btn of buttons) ownButtonLookup.set(btn.id, btn);
            return {
                type: "row",
                wrap: true,
                gap: 6,
                children: buttons.map(btn => ({
                    type: "button",
                    id: btn.id,
                    label: btn.label,
                    action: btn.id,
                    size: "small",
                })),
            };
        },
    },

    audioProcessor(data) {
        if (!settings.store.disableHolidayNotifications || data.type !== equicord.audio.AudioType.DISCORD) return;
        const classic = getSoundpackToClassic()[data.audio];
        if (classic) data.audio = classic;
    },

    start() {
        updateStyles();
        soundpackToClassic = null;
        if (settings.store.accountStandingButton) void fetchStandingMeta().then(cfg => standing = cfg);
    },

    stop() {
        removeStyle?.();
        removeStyle = undefined;
        soundpackToClassic = null;
        ownButtonLookup.clear();
    },

    onBeforeMessageSend(_channelId, message) {
        if (message.content.trim().startsWith("/")) return;
        if (settings.store.noBulletPoints && message.content) {
            message.content = textProcessing(message.content);
        }
    },

    gateway: {
        async "equicord:extension-click"({ owner, slot, action }: Equicord.UiClickEvent) {
            if (owner !== "EquiTweaks" || slot !== "profile_section" || !action) return;
            const btn = ownButtonLookup.get(action);
            if (!btn) return;
            let url = btn.url;
            if (!isHttpUrl(url) && btn.metadataPath) {
                const res = await RestAPI.get<{ button_urls?: string[]; }>({ url: btn.metadataPath }).catch(() => null);
                const fetched = res?.body?.button_urls?.[btn.index];
                if (isHttpUrl(fetched)) url = fetched;
            }
            if (isHttpUrl(url)) openExternal?.(url);
            else showToast?.("Could not resolve activity button URL.", "danger");
        },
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
            if (Array.isArray(data.features)) {
                const idx = data.features.indexOf("ONBOARDING");
                if (idx >= 0) {
                    data.features.splice(idx, 1);
                    return data;
                }
            }
        },
        GUILD_UPDATE(data: Record<string, any>) {
            if (!settings.store.noOnboarding || !data || typeof data !== "object") return;
            if (Array.isArray(data.features)) {
                const idx = data.features.indexOf("ONBOARDING");
                if (idx >= 0) {
                    data.features.splice(idx, 1);
                    return data;
                }
            }
        },
    },

    commands: [
        {
            name: "refresh-commands",
            description: "Refresh Slash Commands",
            inputType: ApplicationCommandInputType.BUILT_IN,
            predicate: () => settings.store.refreshSlashCommands,
            async execute(_args, ctx) {
                try {
                    const requests = [
                        RestAPI.get({ url: `/channels/${ctx.channel.id}/application-command-index` }),
                        RestAPI.get({ url: "/users/@me/application-command-index" }),
                    ];
                    if (ctx.guild?.id) {
                        requests.push(RestAPI.get({ url: `/guilds/${ctx.guild.id}/application-command-index` }));
                    }
                    await Promise.all(requests);
                    sendBotMessage(ctx.channel.id, { content: "Slash Commands refreshed successfully." });
                } catch (err) {
                    console.error("[EquiTweaks] Failed to refresh commands:", err);
                    sendBotMessage(ctx.channel.id, { content: "Failed to refresh commands. Check console for details." });
                }
            },
        },
    ],
});
