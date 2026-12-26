import { isPluginEnabled } from "@api/PluginManager";
import { definePluginSettings, migratePluginSetting, PlainSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { registerStyle } from "@api/Styles";
import { Devs, EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

migratePluginSetting("Declutter", "removeShopAboveDms", "removeShopAboveDM");
migratePluginSetting("Declutter", "removeQuestsAboveDms", "removeQuestsAboveDM");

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
        render(): Equicord.UiNode { return sectionHeader("User Profile"); },
    },
    removeAvatarDecoration: {
        type: OptionType.BOOLEAN,
        description: "Remove avatar decorations. This is/will be disabled if Decor is enabled.",
        default: false,
        disabled: () => isPluginEnabled("Decor"),
        onChange: updateStyles,
    },
    removeNameplate: {
        type: OptionType.BOOLEAN,
        description: "Hide other users' nameplates.",
        default: true,
        onChange: updateStyles,
    },
    removeOwnNameplate: {
        type: OptionType.BOOLEAN,
        description: "Hide my nameplate in the user area.",
        default: true,
        onChange: updateStyles,
    },
    removeProfileEffect: {
        type: OptionType.BOOLEAN,
        description: "Remove profile animation effects on open.",
        default: true,
    },
    removeProfileFrame: {
        type: OptionType.BOOLEAN,
        description: "Remove profile frames.",
        default: true,
        onChange: updateStyles,
    },
    removeClanTag: {
        type: OptionType.BOOLEAN,
        description: "Remove clan tags.",
        default: true,
        onChange: updateStyles,
    },
    removeDisplayNameStyles: {
        type: OptionType.BOOLEAN,
        description: "Remove animated/styled display names in the member list.",
        default: true,
    },
    alwaysShowUsername: {
        type: OptionType.BOOLEAN,
        description: "Always show username instead of status.",
        default: true,
        onChange: updateStyles,
    },
    accessibilityNotice: {
        type: OptionType.COMPONENT,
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
        render(): Equicord.UiNode { return sectionHeader("Above Friends/DMs List"); },
    },
    removeShopAboveDms: {
        type: OptionType.BOOLEAN,
        description: "Remove shops above DMs list.",
        default: false,
        onChange: updateStyles,
    },
    removeQuestsAboveDms: {
        type: OptionType.BOOLEAN,
        description: "Remove quests above DMs list.",
        default: false,
        onChange: updateStyles,
    },
    removeLibraryAboveDms: {
        type: OptionType.BOOLEAN,
        description: "Remove library above DMs list.",
        default: false,
        onChange: updateStyles,
    },
    removeFamilyCenterAboveDms: {
        type: OptionType.BOOLEAN,
        description: "Remove family center above DMs list.",
        default: false,
        onChange: updateStyles,
    },
    miscHeader: {
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode { return sectionHeader("Misc"); },
    },
    removeServerBoostInfo: {
        type: OptionType.BOOLEAN,
        description: "Remove server boost info above channel list.",
        default: true,
        onChange: updateStyles,
    },
    removeBillingSettings: {
        type: OptionType.BOOLEAN,
        description: "Remove billing settings.",
        default: true,
    },
    removeGiftButton: {
        type: OptionType.BOOLEAN,
        description: "Remove gift button.",
        default: false,
        onChange: updateStyles,
    },
    removeUnavailableEmojiPicker: {
        type: OptionType.BOOLEAN,
        description: "Remove unavailable categories from the emoji picker.",
        default: true,
    },
    removeAudioMenus: {
        type: OptionType.BOOLEAN,
        description: "Remove menus next to mute and deafen buttons.",
        default: true,
        onChange: updateStyles,
    },
    removeButtonTooltips: {
        type: OptionType.BOOLEAN,
        description: "Remove button tooltips.",
        default: false,
    },
    removeAccountPopoutBadges: {
        type: OptionType.BOOLEAN,
        description: "Remove badges from the account popout.",
        default: false,
        onChange: updateStyles,
    },
    removeAccountPopoutOrbs: {
        type: OptionType.BOOLEAN,
        description: "Remove orbs from the account popout.",
        default: false,
        onChange: updateStyles,
    },
    removeInvisibleWarning: {
        type: OptionType.BOOLEAN,
        description: "Remove the invisible status warning from the account popout.",
        default: false,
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
        options.removeServerBoostInfo && "#boost-goal-row",
        options.removeInvisibleWarning && "#acct-status-caution",
        options.removeAudioMenus && "#mute-chevron, #deafen-chevron",
        options.removeAccountPopoutBadges && options.removeAccountPopoutOrbs && "#account-inventory-menu",
        options.removeAccountPopoutBadges && "#account-badges-list-item, #acct-badges-item, #acct-badges-row",
        options.removeAccountPopoutOrbs && "#account-orbs-list-item, #acct-orbs-item, #acct-orbs-row",
    ].filter(Boolean);
    const rules = hidden.length ? [hidden.join(", ") + " { display: none; }"] : [];
    // The inventory has two named rows with an anonymous divider between them.
    if (options.removeAccountPopoutBadges !== options.removeAccountPopoutOrbs) {
        rules.push("#account-inventory-menu > div:nth-child(2):nth-last-child(2):not([id]) { display: none; }");
    }
    // Composer prepaint needs the gift mount even when hidden. Exclude it from layout and tab order.
    if (options.removeGiftButton) {
        rules.push("#composer-scroller > div > div:nth-child(3) > div:first-child:nth-last-child(5) { position: absolute; transform: translateY(200%); visibility: hidden; pointer-events: none; }");
    }
    if (options.removeProfileFrame) {
        // The full profile draws a separate frame over the banner and outside the card.
        rules.push("#profile-modal #profile-frame-overlay { transform: translateY(-200%); }");
        rules.push("#profile-modal > * > * > #el > #el > #el { overflow: hidden; }");
    }
    if (options.removeClanTag) {
        // Native visibility skips tab registration. Keep opacity for older builds.
        const hiddenTag = "{ visibility: hidden; opacity: 0; pointer-events: none; }";
        rules.push("#member-tag " + hiddenTag);
        rules.push("#profile-tag " + hiddenTag);
        for (const parent of ["#msg", "#profile-modal #el > * >"]) {
            rules.push(`${parent} #mana-tracked-hover, ${parent} #el[data-native-hover-content] ` + hiddenTag);
        }
    }
    if (options.removeNameplate) rules.push("#member-list #el[data-native-absolute] { height: 0px; }");
    if (options.removeOwnNameplate) rules.push("#account-row > #el[data-native-absolute] { height: 0px; }");
    if (options.removeAvatarDecoration && !isPluginEnabled("Decor")) rules.push("#decoration-sprite { opacity: 0; }");
    if (options.alwaysShowUsername) {
        const username = UserStore.getCurrentUser()?.username;
        // A nameplate adds wrappers around the status. The avatar has a named parent.
        if (username) rules.push(`#account-trigger div:not([id]) > #mana-node { content: ${JSON.stringify(username)}; }`);
    }
    if (!rules.length) {
        removeStyle?.();
        removeStyle = undefined;
        return;
    }
    // Registering the same id replaces the sheet in one redraw.
    removeStyle = registerStyle("declutter", rules.join("\n"));
}

definePlugin({
    name: "Declutter",
    description: "Cleans up Discord by removing non-essential UI elements like profile effects, shop tabs, boosts, and more.",
    tags: ["Appearance", "Customisation"],
    authors: [EquicordDevs.Leon135, Devs.prism, Devs.Kyuuhachi, Devs.SomeAspy],
    settings,

    start() {
        if (isPluginEnabled("Decor") && settings.store.removeAvatarDecoration) settings.store.removeAvatarDecoration = false;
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
