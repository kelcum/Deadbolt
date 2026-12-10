const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

const cleanups: (() => void)[] = [];

function copyMemberRoleColor(
    guildId: string | undefined,
    userId: string | undefined,
    fallbackRoleIds?: unknown,
): void {
    const guild = guildId ? stores.guild(String(guildId)) : undefined;
    if (!guild || !userId) {
        native.showToast?.("No server role color is available for this user.", "info");
        return;
    }

    const uid = String(userId);
    const members: any[] = Array.isArray(guild.members) ? guild.members : [];
    const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === uid);
    const rawRoleIds = Array.isArray(member?.roles) && member.roles.length > 0
        ? member.roles
        : Array.isArray(fallbackRoleIds)
            ? fallbackRoleIds
            : [];
    const memberRoleIds = new Set<string>(rawRoleIds.map(String));
    const coloredRole = (Array.isArray(guild.roles) ? guild.roles : [])
        .filter((r: any) => r?.id && memberRoleIds.has(String(r.id)) && Number(r?.color || r?.colors?.primary_color || 0) > 0)
        .sort((a: any, b: any) => Number(b?.position ?? 0) - Number(a?.position ?? 0))[0];

    if (coloredRole) {
        const colorNum = Number(coloredRole.color || coloredRole.colors?.primary_color || 0);
        const hex = `#${(colorNum & 0xffffff).toString(16).padStart(6, "0")}`;
        native.copyToClipboard?.(hex);
        native.showToast?.(`Copied role color ${hex} (${coloredRole.name}).`, "success");
        return;
    }
    native.showToast?.("No colored role found for this member.", "info");
}

const settings = definePluginSettings({
    bothStyles: {
        type: OptionType.BOOLEAN,
        description: "Show both role dot and coloured names",
        restartNeeded: true,
        default: false,
    },
    copyRoleColorInProfilePopout: {
        type: OptionType.BOOLEAN,
        description: "Allow click on role dot in profile popout to copy role color",
        restartNeeded: true,
        default: false,
    },
});

definePlugin({
    name: "BetterRoleDot",
    description: "Copy role colour on RoleDot (accessibility setting) click. Also allows using both RoleDot and coloured names simultaneously",
    tags: ["Roles", "Appearance"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "AutumnVN", id: "393694671383166998" },
    ],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("user-context", {
                id: "vc-better-role-dot-copy",
                icon: "icons/PaintPalette.svg",
                label: "Copy Role Color",
                onClick(event) {
                    const guildId = event.guildId || (event.channelId ? String(stores.channel(event.channelId)?.guild_id ?? "") : undefined);
                    copyMemberRoleColor(guildId, event.userId);
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },
});
