import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, native } = equicord;

let running = false;

function syncSlotMeta() {
    if (!running) return;
    ui.memberList.update("role-color-everywhere", {
        memberList: settings.store.memberList,
        voiceUsers: settings.store.voiceUsers,
        reactorsList: settings.store.reactorsList,
        pollResults: settings.store.pollResults,
    });
}

const settings = definePluginSettings({
    chatMentions: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in chat mentions (including in the message box)",
        restartNeeded: true,
        onChange: syncSlotMeta,
    },
    memberList: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in member list role headers",
        restartNeeded: true,
        onChange: syncSlotMeta,
    },
    voiceUsers: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the voice chat user list",
        restartNeeded: true,
        onChange: syncSlotMeta,
    },
    reactorsList: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the reactors list",
        restartNeeded: true,
        onChange: syncSlotMeta,
    },
    pollResults: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Show role colors in the poll results",
        restartNeeded: true,
        onChange: syncSlotMeta,
    },
    colorChatMessages: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Color chat messages based on the author's role color",
        restartNeeded: true,
        onChange: syncSlotMeta,
    },
    messageSaturation: {
        type: OptionType.SLIDER,
        description: "Intensity of message coloring.",
        markers: [0, 10, 20, 30, 40, 50, 60, 70, 80, 90, 100],
        default: 30,
        onChange: syncSlotMeta,
    },
});

const cleanups: (() => void)[] = [];

function toHexColor(color: number): string {
    return `#${(color >>> 0).toString(16).padStart(6, "0").slice(-6)}`;
}

function getTopColoredRole(
    guildId: string | undefined,
    userId: string | undefined,
    fallbackRoleIds?: string[],
): { name: string; hex: string; } | null {
    if (!guildId) return null;
    const guild = stores.guild(guildId);
    if (!guild) return null;

    const roleIds = new Set<string>();
    if (Array.isArray(fallbackRoleIds)) {
        for (const id of fallbackRoleIds) roleIds.add(String(id));
    }
    if (roleIds.size === 0 && userId) {
        const members: any[] = Array.isArray(guild.members) ? guild.members : [];
        const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === userId);
        if (Array.isArray(member?.roles)) {
            for (const id of member.roles) roleIds.add(String(id));
        }
    }
    if (roleIds.size === 0) return null;

    const roles: any[] = Array.isArray(guild.roles) ? guild.roles : [];
    const colored = roles
        .filter(r => roleIds.has(String(r?.id)) && (Number(r?.color) > 0 || Number(r?.colors?.primary_color) > 0))
        .sort((a, b) => Number(b?.position ?? 0) - Number(a?.position ?? 0));
    if (!colored.length) return null;
    const primaryNum = Number(colored[0].colors?.primary_color || colored[0].color);
    const secondaryNum = Number(colored[0].colors?.secondary_color || 0);
    const hex = secondaryNum > 0
        ? `${toHexColor(primaryNum)} -> ${toHexColor(secondaryNum)}`
        : toHexColor(primaryNum);
    return { name: String(colored[0].name || colored[0].id), hex };
}

definePlugin({
    name: "RoleColorEverywhere",
    description: "Adds the top role color anywhere possible",
    tags: ["Roles", "Appearance"],
    authors: [
        { name: "King Fish", id: "499400512559382538" },
        { name: "lewisakura", id: "96269247411400704" },
        { name: "AutumnVN", id: "393694671383166998" },
        { name: "Kyuuhachi", id: "236588665420251137" },
        { name: "jamesbt365", id: "158567567487795200" },
    ],
    settings,

    start() {
        running = true;
        cleanups.push(
            ui.memberList.add("role-color-everywhere", {
                header: true,
                icon: "icons/PaintPalette.svg",
                label: "Role Color Headers",
                tooltip: "View or copy server role colors",
                memberList: settings.store.memberList,
                voiceUsers: settings.store.voiceUsers,
                reactorsList: settings.store.reactorsList,
                pollResults: settings.store.pollResults,
                onClick(event) {
                    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined);
                    if (event.userId && guildId) {
                        const topRole = getTopColoredRole(guildId, event.userId);
                        if (topRole) {
                            native.copyToClipboard?.(topRole.hex);
                            native.showToast?.(`Member role "${topRole.name}": ${topRole.hex} (copied)`, "success");
                            return;
                        }
                    }
                    const guild = guildId ? stores.guild(guildId) : undefined;
                    if (guild && Array.isArray(guild.roles)) {
                        const colored = guild.roles
                            .filter((r: any) => Number(r?.color) > 0)
                            .sort((a: any, b: any) => Number(b?.position ?? 0) - Number(a?.position ?? 0))
                            .slice(0, 20)
                            .map((r: any) => `• ${r.name}: ${toHexColor(Number(r.color))}`);
                        if (colored.length) {
                            ui.modals.alert(`Role Colors — ${guild.name || guildId}`, colored.join("\n"));
                            return;
                        }
                    }
                    native.showToast?.("No role colors are available for this member.", "info");
                },
            }),
        );
    },

    stop() {
        running = false;
        while (cleanups.length) cleanups.pop()?.();
    },
});
