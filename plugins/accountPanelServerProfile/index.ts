import { openContextMenu } from "@api/ContextMenu";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, SelectedChannelStore } from "@api/Stores";
import { addSurfacePropsProvider } from "@api/SurfaceClasses";
import { Devs } from "@utils/constants";
import { openAccountPanelProfile } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const settings = definePluginSettings({
    prioritizeServerProfile: {
        type: OptionType.BOOLEAN,
        description: "Prioritize Server Profile when left clicking your account panel",
        default: false,
    },
});

let removeSurfaceProvider: (() => void) | undefined;

function openPanelMenu(event: Equicord.SurfacePointerEvent) {
    if (event.button !== 2) return;
    const trigger = event.composedPath().find(element => element.nativeId === "account-trigger")?.getBoundingClientRect();
    if (!trigger) return;
    const channelId = SelectedChannelStore.getChannelId();
    const guildId: string | undefined = channelId ? ChannelStore.getChannel(channelId)?.guild_id : undefined;

    openContextMenu(event, "vc-ap-server-profile", () => {
        const { prioritizeServerProfile } = settings.store;
        return [
            {
                id: "vc-ap-view-alternate-popout",
                label: prioritizeServerProfile ? "View Account Profile" : "View Server Profile",
                disabled: guildId == null,
                action: () => openAccountPanelProfile?.(prioritizeServerProfile ? null : guildId ?? null, trigger),
            },
            {
                id: "vc-ap-prioritize-server-profile",
                label: "Prioritize Server Profile",
                checked: prioritizeServerProfile,
                action: () => settings.store.prioritizeServerProfile = !prioritizeServerProfile,
            },
        ];
    });
}

definePlugin({
    name: "AccountPanelServerProfile",
    description: "Right click your account panel in the bottom left to view your profile in the current server",
    tags: ["Appearance", "Servers"],
    authors: [Devs.Nuckyz, Devs.relitrix],
    isVencord: true,
    settings,

    start() {
        removeSurfaceProvider = addSurfacePropsProvider("userArea", () => ({ onMouseDownCapture: openPanelMenu }));
    },

    stop() {
        removeSurfaceProvider?.();
        removeSurfaceProvider = undefined;
    },
});
