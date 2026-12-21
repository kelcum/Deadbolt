import { definePluginSettings, PlainSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { registerStyle } from "@api/Styles";
import { Devs, EquicordDevs } from "@utils/constants";
import { getDebugInfo } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

function isDecorEnabled(): boolean {
    try {
        return Boolean(getDebugInfo?.()?.enabledPlugins?.includes("Decor"));
    } catch {
        return false;
    }
}

function sectionHeader(title: string): Equicord.UiNode {
    return {
        type: "stack",
        gap: 4,
        children: [
            { type: "divider" },
            { type: "heading", title },
        ],
    };
}

const settings = definePluginSettings({
    userProfileHeader: {
        type: OptionType.COMPONENT,
        description: "User Profile",
        render(): Equicord.UiNode { return sectionHeader("User Profile"); },
    },
    removeAvatarDecoration: {
        type: OptionType.BOOLEAN,
        description: "Remove avatar decorations. This is/will be disabled if Decor is enabled.",
        default: false,
        restartNeeded: false,
        disabled: () => isDecorEnabled(),
    },
    removeNameplate: {
        type: OptionType.BOOLEAN,
        description: "Hide other users' nameplates.",
        default: true,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeOwnNameplate: {
        type: OptionType.BOOLEAN,
        description: "Hide my nameplate in the user area.",
        default: true,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeProfileEffect: {
        type: OptionType.BOOLEAN,
        description: "Remove profile animation effects on open.",
        default: true,
        restartNeeded: false,
    },
    removeProfileFrame: {
        type: OptionType.BOOLEAN,
        description: "Remove profile frames.",
        default: true,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeClanTag: {
        type: OptionType.BOOLEAN,
        description: "Remove clan tags.",
        default: true,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeDisplayNameStyles: {
        type: OptionType.BOOLEAN,
        description: "Hide custom display name fonts, effects and colours across Discord.",
        default: true,
        restartNeeded: false,
    },
    alwaysShowUsername: {
        type: OptionType.BOOLEAN,
        description: "Always show username instead of status.",
        default: true,
        restartNeeded: false,
        onChange: updateStyles,
    },
    accessibilityNotice: {
        type: OptionType.COMPONENT,
        description: "Accessibility notice",
        render(): Equicord.UiNode {
            return {
                type: "notice",
                icon: "icons/CircleInformation.svg",
                color: "info",
                text: "Discord already has a built-in username style option in Accessibility settings.",
            };
        },
    },
    friendsListHeader: {
        type: OptionType.COMPONENT,
        description: "Above Friends/DMs List",
        render(): Equicord.UiNode { return sectionHeader("Above Friends/DMs List"); },
    },
    removeShopAboveDms: {
        type: OptionType.BOOLEAN,
        description: "Hide Nitro and Shop above the DM list.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeQuestsAboveDms: {
        type: OptionType.BOOLEAN,
        description: "Remove quests above DMs list.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeLibraryAboveDms: {
        type: OptionType.BOOLEAN,
        description: "Remove library above DMs list.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeFamilyCenterAboveDms: {
        type: OptionType.BOOLEAN,
        description: "Remove family center above DMs list.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
    miscHeader: {
        type: OptionType.COMPONENT,
        description: "Misc",
        render(): Equicord.UiNode { return sectionHeader("Misc"); },
    },
    removeServerBoostInfo: {
        type: OptionType.BOOLEAN,
        description: "Remove server boost info above channel list.",
        default: true,
        restartNeeded: false,
    },
    removeBillingSettings: {
        type: OptionType.BOOLEAN,
        description: "Remove billing settings.",
        default: true,
        restartNeeded: false,
    },
    removeGiftButton: {
        type: OptionType.BOOLEAN,
        description: "Remove gift button.",
        default: true,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeUnavailableEmojiPicker: {
        type: OptionType.BOOLEAN,
        description: "Remove unavailable categories from the emoji picker.",
        default: true,
        restartNeeded: true,
    },
    removeAudioMenus: {
        type: OptionType.BOOLEAN,
        description: "Remove menus next to mute and deafen buttons.",
        default: true,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeButtonTooltips: {
        type: OptionType.BOOLEAN,
        description: "Remove button tooltips.",
        default: false,
        restartNeeded: true,
    },
    removeAccountPopoutBadges: {
        type: OptionType.BOOLEAN,
        description: "Remove badges from the account popout.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeAccountPopoutOrbs: {
        type: OptionType.BOOLEAN,
        description: "Remove orbs from the account popout.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
    removeInvisibleWarning: {
        type: OptionType.BOOLEAN,
        description: "Remove the invisible status warning from the account popout.",
        default: false,
        restartNeeded: false,
        onChange: updateStyles,
    },
});

let removeStyle: (() => void) | undefined;

function updateStyles() {
    const options = settings.store;
    const hidden = [
        options.removeNameplate && "#dm-plate",
        options.removeClanTag && "#dm-tag, #friend-tag, #mf-tag",
        options.removeShopAboveDms && "#dm-nitro-row, #dm-shop-row, #dm-shop-row-item",
        options.removeQuestsAboveDms && "#dm-quests",
        options.removeLibraryAboveDms && "#dm-library-link",
        options.removeFamilyCenterAboveDms && "#dm-family-center-link",
        options.removeInvisibleWarning && "#acct-status-caution",
        options.removeAudioMenus && "#mute-chevron, #deafen-chevron",
        options.removeAccountPopoutBadges && options.removeAccountPopoutOrbs && "#account-inventory-menu",
        options.removeAccountPopoutBadges && "#account-badges-list-item",
        options.removeAccountPopoutOrbs && "#account-orbs-list-item",
    ].filter(Boolean);
    removeStyle?.();
    const rules = hidden.length ? [hidden.join(", ") + " { display: none; }"] : [];
    // Keep native layout nodes mounted. Removing the gift node breaks composer prepaint.
    const collapsed = "{ opacity: 0; width: 0px; max-width: 0px; pointer-events: none; }";
    if (options.removeGiftButton) rules.push("#composer-scroller > * > * > * > * > #mana-node " + collapsed);
    if (options.removeProfileFrame) {
        // The full profile draws a separate frame over the banner and outside the card.
        rules.push("#profile-modal #profile-frame-overlay { transform: translateY(-200%); }");
        rules.push("#profile-modal > * > * > #el > #el > #el { overflow: hidden; }");
    }
    if (options.removeClanTag) {
        rules.push("#member-tag, #profile-tag " + collapsed);
        for (const parent of ["#msg", "#profile-modal #el > * >"]) {
            rules.push(`${parent} #mana-tracked-hover, ${parent} #el[data-native-hover-content] ` + collapsed);
        }
    }
    if (options.removeNameplate) rules.push("#member-list #el[data-native-absolute] { opacity: 0; }");
    if (options.removeOwnNameplate) rules.push("#account-row > #el[data-native-absolute] { opacity: 0; }");
    if (options.alwaysShowUsername) {
        const username = UserStore.getCurrentUser()?.username;
        if (username) rules.push(`#account-trigger #mana-node { content: ${JSON.stringify(username)}; }`);
    }
    removeStyle = rules.length ? registerStyle("declutter", rules.join("\n")) : undefined;
}

definePlugin({
    name: "Declutter",
    description: "Cleans up Discord by removing non-essential UI elements like profile effects, shop tabs, boosts, and more.",
    tags: ["Appearance", "Customisation"],
    authors: [EquicordDevs.Leon135, Devs.prism, Devs.Kyuuhachi, Devs.SomeAspy],
    settings,

    start() {
        if (PlainSettings.plugins.Declutter?.removeOwnNameplate === undefined) {
            settings.plain.removeOwnNameplate = settings.store.removeNameplate;
        }
        updateStyles();
    },

    stop() {
        removeStyle?.();
        removeStyle = undefined;
    },

    gateway: {
        READY: updateStyles,
        USER_UPDATE: updateStyles,
    },
});
