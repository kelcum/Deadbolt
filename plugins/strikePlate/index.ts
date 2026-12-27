import { definePluginSettings } from "@api/Settings";
import { ChannelStore } from "@api/Stores";
import { registerStyle, unregisterStyle } from "@api/Styles";
import { DeadboltDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const ID = "strike-plate";
const PREVIEW_MS = 30_000;

const LOOK = `
.theme-dark {
    --background-primary: #111317;
    --background-secondary: #0d0f12;
    --background-tertiary: #07080a;
    --background-floating: #171a21;
    --background-base-low: #111317;
    --background-base-lower: #0d0f12;
    --background-base-lowest: #07080a;
    --background-surface-high: #171a21;
    --background-surface-higher: #1b1e25;
    --background-surface-highest: #22262e;
    --background-surface-overlay: #171a21;
    --background-message-hover: #15181d;
    --background-mod-subtle: #1b1e25;
    --background-mod-normal: #22262e;
    --background-mod-strong: #272b31;
    --background-modifier-hover: #1b1e25;
    --background-modifier-active: #22262e;
    --background-modifier-selected: #22262e;
    --interactive-background-hover: #1b1e25;
    --interactive-background-active: #22262e;
    --interactive-background-selected: #22262e;
    --chat-background: #111317;
    --chat-background-default: #111317;
    --channeltextarea-background: #1c2026;
    --input-background: #1c2026;
    --input-background-default: #1c2026;
    --card-background-default: #171a21;
    --card-primary-bg: #171a21;
    --card-secondary-bg: #14171d;
    --modal-background: #14171d;
    --modal-footer-background: #0d0f12;
    --border-subtle: #272b31;
    --border-normal: #333941;
    --brand-500: #66717e;
    --header-primary: #f4f6fa;
    --header-secondary: #a4aab5;
    --text-strong: #f4f6fa;
    --text-normal: #d9dde4;
    --text-default: #d9dde4;
    --text-primary: #d9dde4;
    --text-secondary: #a4aab5;
    --text-subtle: #a4aab5;
    --text-muted: #939ba8;
    --channels-default: #a4aab5;
    --channel-text-area-placeholder: #939ba8;
    --input-placeholder-text-default: #939ba8;
    --interactive-text-default: #a4aab5;
    --interactive-text-hover: #d9dde4;
    --interactive-text-active: #f4f6fa;
    --control-secondary-background-default: #171a21;
    --control-secondary-background-hover: #1b1e25;
    --control-secondary-background-active: #22262e;
    --control-secondary-border-default: #333941;
    --status-online: #57c990;
    --status-idle: #e4b462;
    --status-dnd: #e46c72;
    --status-offline: #626b7a;
    --scrollbar-auto-thumb: #333941;
    --scrollbar-auto-track: #111317;
    --scrollbar-thin-thumb: #333941;
    --scrollbar-thin-track: #0d0f12;

    #workspace, #app-title, #rail-nav, #rail { background: #07080a; }
    #sidebar-nav, #channels, #side-panel-members, #member-list-aside, #member-list, #user-panels-host { background: #0d0f12; }
    #chat-pane, #channel-header { background: #111317; }
    #composer-backing { background: #1c2026; border: 1px solid #333941; }
    #composer-area:focus-within #composer-backing { border-color: #b6c0cb; }
    #profile-popout, #account-popout { border: 1px solid #333941; }
}

#composer-backing { border-radius: 10px; }
#profile-popout, #account-popout { border-radius: 14px; }
#ch, #dm-item, #member { border-radius: 7px; }
#ch, #dm-item, #member, #composer-backing { transition: background-color .12s ease, border-color .12s ease; }
`;

let active = false;
let previewing: ReturnType<typeof setTimeout> | undefined;

const settings = definePluginSettings({
    look: {
        type: OptionType.COMPONENT,
        description: "Preview, apply or restore the look.",
        render(): Equicord.UiNode {
            const { applied } = settings.store;
            return {
                type: "stack",
                gap: 8,
                children: [
                    { type: "heading", title: "Strike Plate", description: "Graphite and silver. Your own themes and QuickCSS stay on top of it, and light mode keeps Discord's colors." },
                    {
                        type: "row",
                        gap: 8,
                        children: applied
                            ? [{ type: "button", id: "restore", label: "Restore previous look", variant: "secondary", action: "restore" }]
                            : [
                                { type: "button", id: "preview", label: previewing ? "Previewing" : "Preview for 30 seconds", variant: "secondary", disabled: !!previewing, action: "preview" },
                                { type: "button", id: "apply", label: "Apply", variant: "primary", action: "apply" },
                                { type: "button", id: "cancel", label: "Cancel", variant: "secondary", disabled: !previewing, action: "cancel" },
                            ],
                    },
                ],
            };
        },
        onAction(action) {
            clearTimeout(previewing);
            previewing = action === "preview" ? setTimeout(endPreview, PREVIEW_MS) : undefined;
            settings.store.applied = action === "apply";
            paint();
        },
    },
}).withPrivateSettings<{ applied?: boolean; }>();

function endPreview() {
    previewing = undefined;
    paint();
}

function paint() {
    if (!active || !settings.store.applied && !previewing) return void unregisterStyle(ID);
    const channel = equicord.stores.activeChannelId();
    const guild = channel && ChannelStore.getChannel(channel)?.guild_id;
    const marks = [
        channel && `:is(#ch, #dm-item)[data-native-key="${channel}"]::before { content: ""; position: absolute; left: 0px; top: 6px; bottom: 6px; width: 2px; border-radius: 1px; background: #b6c0cb; }`,
        guild && `#guild[data-native-key="${guild}"] { border: 1px solid #b6c0cb; border-radius: 14px; }`,
    ].filter(Boolean);
    registerStyle(ID, `${LOOK}${marks.length ? `.theme-dark {\n${marks.join("\n")}\n}` : ""}`);
}

definePlugin({
    name: "StrikePlate",
    description: "Gives Discord a graphite and silver look that you can preview, apply and undo.",
    tags: ["Appearance", "Customisation"],
    authors: [DeadboltDevs.K3],
    settings,

    gateway: {
        "equicord:channel-select": paint,
    },

    start() {
        active = true;
        paint();
    },

    stop() {
        active = false;
        clearTimeout(previewing);
        previewing = undefined;
        unregisterStyle(ID);
    },
});
