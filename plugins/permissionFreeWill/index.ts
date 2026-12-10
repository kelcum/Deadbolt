const { OptionType, definePlugin, definePluginSettings, RestAPI, ui, stores, messages, native } = equicord;

const settings = definePluginSettings({
    lockout: {
        type: OptionType.BOOLEAN,
        default: true,
        description: 'Bypass the permission lockout prevention ("Pretty sure you don\'t want to do this")',
        restartNeeded: true,
    },
    onboarding: {
        type: OptionType.BOOLEAN,
        default: true,
        description: 'Bypass the onboarding requirements ("Making this change will make your server incompatible [...]")',
        restartNeeded: true,
    },
});

let removeMenu: (() => void) | null = null;

function applyOverwrite(channelId: string, targetId: string, allow: string, deny: string, type: 0 | 1): void {
    if (!settings.store.lockout && !settings.store.onboarding) {
        native.showToast?.("PermissionFreeWill: enable lockout or onboarding bypass in settings.", "warning");
        return;
    }
    RestAPI.put({
        url: `/channels/${channelId}/permissions/${targetId}`,
        body: { allow, deny, type },
    })
        .then(() => native.showToast?.(`Applied channel overwrite for ${targetId} on #${stores.channel(channelId)?.name ?? channelId}.`, "success"))
        .catch(() => native.showToast?.("Failed to apply channel permission overwrite.", "danger"));
}

definePlugin({
    name: "PermissionFreeWill",
    description: "Disables the client-side restrictions for channel permission management.",
    tags: ["Servers", "Roles"],
    authors: [{ name: "lewisakura", id: "96269247411400704" }],
    settings,

    start() {
        removeMenu?.();
        removeMenu = ui.contextMenus.add("channel-context", {
            id: "vc-permission-free-will",
            label: "Bypass Permission Lockout",
            icon: "icons/Shield.svg",
            onClick(event) {
                const channelId = event.channelId;
                const ch = channelId ? stores.channel(channelId) : undefined;
                if (!channelId || !ch?.guild_id) {
                    native.showToast?.("PermissionFreeWill: select a server channel.", "warning");
                    return;
                }
                const overwrites: Array<{ id?: string; type?: number; allow?: string; deny?: string }> =
                    Array.isArray(ch.permission_overwrites) ? ch.permission_overwrites : [];
                const lines = overwrites.map(o => `${o.type === 1 ? "Member" : "Role"} ${o.id}: allow=${o.allow ?? "0"} deny=${o.deny ?? "0"}`);
                ui.modals.alert(
                    `PermissionFreeWill — #${ch.name ?? channelId}`,
                    [
                        `Lockout bypass: ${settings.store.lockout ? "ON" : "OFF"} | Onboarding bypass: ${settings.store.onboarding ? "ON" : "OFF"}`,
                        `Apply directly without client restrictions:\n/forceperm ${channelId} <roleOrUserId> <allowBits> <denyBits> [role|member]`,
                        lines.length ? `Current overwrites:\n${lines.join("\n")}` : "No permission overwrites on this channel.",
                    ].join("\n\n"),
                );
            },
        });
    },

    stop() {
        removeMenu?.();
        removeMenu = null;
    },

    commands: [
        {
            name: "forceperm",
            description: "Directly update a channel permission overwrite, bypassing client lockout & onboarding checks",
            usage: "/forceperm <channelId> <roleOrUserId> <allowBits> <denyBits> [role|member]",
            execute(ctx) {
                const [channelId, targetId, allow = "0", deny = "0", kind = "role"] = ctx.args;
                if (!channelId || !targetId || !/^\d+$/.test(allow) || !/^\d+$/.test(deny)) {
                    messages.sendBotMessage(
                        ctx.channelId,
                        "Usage: /forceperm <channelId> <roleOrUserId> <allowBits> <denyBits> [role|member]",
                    );
                    return { cancel: true };
                }
                const overwriteType: 0 | 1 = kind.toLowerCase() === "member" || kind === "1" ? 1 : 0;
                applyOverwrite(channelId, targetId, allow, deny, overwriteType);
                return { cancel: true };
            },
        },
    ],
});
