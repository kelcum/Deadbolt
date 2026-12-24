import { addHeaderBarButton } from "@api/HeaderBar";
import { addKeyListener, type KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { definePluginSettings } from "@api/Settings";
import { registerStyle, unregisterStyle } from "@api/Styles";
import { DeadboltDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const ID = "PrivacyMode";
const CURTAIN = "PrivacyModeCurtain";

const settings = definePluginSettings({
    maskMessages: { type: OptionType.BOOLEAN, description: "Hide message bodies and attachments in the main chat.", default: true, onChange: refresh },
    maskLists: { type: OptionType.BOOLEAN, description: "Hide server, channel, friend and member lists.", default: true, onChange: refresh },
    maskProfiles: { type: OptionType.BOOLEAN, description: "Hide visible avatars, profile names and popouts.", default: true, onChange: refresh },
});

const SELECTORS = {
    maskMessages: "#chat-messages,#chat-messages-document,#chat-messages-section,#message-content-*,#composer-field,#inbox-body,#friends-search-results",
    maskLists: "#rail,#channels,#channel-list-box,#dm-list-box,#friends-list,#friends-active-now,#member-list,#side-panel-members",
    maskProfiles: "#profile-popout,#profile,#dm-profile-aside,#dm-header-avatar,#dm-header-styled-name,#channel-header-avatar,#side-panel-dm-profile,#account-popout,#account-row,#user-panel-avatar,#name,#channel-header-title,#dm-avatar,#friend-avatar,#member-avatar-*,Avatar > div",
} as const;

const HIDE = "{opacity:0 !important;pointer-events:none !important}";

let active = false;
let curtain = false;
let removeButton: (() => void) | undefined;

function refresh() {
    const selectors = active ? Object.entries(SELECTORS).filter(([key]) => settings.store[key as keyof typeof SELECTORS]).map(([, value]) => value) : [];
    if (selectors.length) registerStyle(ID, selectors.join(",") + HIDE);
    else unregisterStyle(ID);
}

function addButton() {
    removeButton = addHeaderBarButton("privacy-mode", () => ({
        icon: "icons/EyeSlash.svg",
        active: active || curtain,
        tooltip: curtain ? "Reveal Discord" : active ? "Turn privacy masking off" : "Turn privacy masking on",
        onClick: () => curtain ? toggleCurtain() : toggle(),
        onContextMenu: toggleCurtain,
    }));
}

function toggle() {
    active = !active;
    refresh();
    showToast?.(active ? "Privacy masking on. Settings, popups and notifications stay visible." : "Privacy masking off.");
}

function toggleCurtain() {
    curtain = !curtain;
    if (curtain) {
        registerStyle(CURTAIN, `#app-body > *,#profile-popout,#account-popout,#emoji-picker-dialog${HIDE}#app-body::before{content:"Privacy curtain on. Press Ctrl + Shift + F12 to reveal.";opacity:1 !important}`);
    } else {
        unregisterStyle(CURTAIN);
    }
}

const isShortcut = (event: KeyboardEvent) => (event.ctrlKey || event.metaKey) && event.shiftKey && event.key === "F12";

function block(event: KeyboardEvent) {
    if (curtain || isShortcut(event)) event.preventDefault();
}

function keydown(event: KeyboardEvent) {
    if (isShortcut(event) && !event.repeat) toggleCurtain();
}

definePlugin({
    name: ID,
    description: "Hides chats, lists and profiles while you share your screen, or covers the main view with a privacy curtain. Settings, popups, notifications and the title bar stay visible.",
    authors: [DeadboltDevs.Zot],
    tags: ["Privacy", "Utility"],
    settings,

    toolboxActions: { "Toggle privacy masking": toggle, "Toggle privacy curtain": toggleCurtain },

    settingsAboutComponent: () => ({
        type: "row",
        gap: 8,
        children: [
            { type: "button", id: "privacy-mask", label: "Toggle masking", size: "small", action: "mask" },
            { type: "button", id: "privacy-curtain", label: "Privacy curtain", size: "small", variant: "secondary", action: "curtain" },
        ],
    }),
    onAboutAction(action: string) {
        if (action === "mask") toggle();
        else toggleCurtain();
    },

    start() {
        addKeyListener("keydown", keydown, { passive: true });
        addKeyListener("keydown", block);
        addButton();
    },

    stop() {
        removeKeyListener("keydown", keydown);
        removeKeyListener("keydown", block);
        removeButton?.();
        if (curtain) toggleCurtain();
        active = false;
        refresh();
    },
});
