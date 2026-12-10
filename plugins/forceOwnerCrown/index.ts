const { definePlugin, ui, stores, messages, native } = equicord;

let removeSlot: (() => void) | null = null;
const crownCleanups: Array<() => void> = [];
let started = false;

function showOwnerModal(guildId: string, channelId?: string): void {
    const channel = channelId ? stores.channel(channelId) : undefined;
    if (channel?.type === 3 && channel.owner_id) {
        const ownerId = String(channel.owner_id);
        const owner = stores.user(ownerId);
        const label = owner?.global_name || owner?.username || ownerId;
        native.copyToClipboard?.(ownerId);
        ui.modals.alert(
            "ForceOwnerCrown — Group Owner",
            `${channel.name || "Group DM"}\nOwner: ${label} (${ownerId})\n\nOwner ID copied to clipboard.`,
        );
        return;
    }
    const gid = guildId || channel?.guild_id || "";
    const guild = gid ? stores.guild(gid) : undefined;
    if (!guild?.owner_id) {
        native.showToast?.("ForceOwnerCrown: server owner not cached (use /owner [guildId])", "warning");
        return;
    }
    const ownerId = String(guild.owner_id);
    const owner = stores.user(ownerId);
    const label = owner?.global_name || owner?.username || ownerId;
    native.copyToClipboard?.(ownerId);
    ui.modals.alert(
        "ForceOwnerCrown — Server Owner",
        `${guild.name || gid}\nOwner: ${label} (${ownerId})\n\nOwner ID copied to clipboard.`,
    );
}

function syncOwnerCrowns(): void {
    while (crownCleanups.length) crownCleanups.pop()?.();
    if (!started) return;

    const ownerGuilds = new Map<string, string[]>();
    for (const guild of stores.guilds()) {
        if (!guild?.owner_id) continue;
        const ownerId = String(guild.owner_id);
        const gName = typeof guild.name === "string" && guild.name ? guild.name : String(guild.id ?? "");
        const list = ownerGuilds.get(ownerId) ?? [];
        if (gName && !list.includes(gName)) list.push(gName);
        ownerGuilds.set(ownerId, list);
    }

    for (const [ownerId, guildNames] of ownerGuilds.entries()) {
        const tooltip = guildNames.length
            ? `Server Owner (${guildNames.slice(0, 3).join(", ")}${guildNames.length > 3 ? ` +${guildNames.length - 3}` : ""})`
            : "Server Owner";
        crownCleanups.push(
            ui.nicknameIcons.add(
                `force-owner-crown-${ownerId}`,
                {
                    icon: "icons/Crown.svg",
                    tooltip,
                    color: "brand",
                    iconOnly: true,
                    onClick(event) {
                        showOwnerModal(event.guildId || "", event.channelId);
                    },
                },
                ownerId,
            ),
        );
    }
}

definePlugin({
    name: "ForceOwnerCrown",
    description: "Force the owner crown next to usernames even if the server is large.",
    tags: ["Roles", "Appearance", "Servers"],
    authors: [
        { name: "D3SOX", id: "201052085641281538" },
        { name: "Nickyux", id: "427146305651998721" },
    ],

    start() {
        started = true;
        removeSlot = ui.memberList.add("force-owner-crown", {
            header: true,
            icon: "icons/Crown.svg",
            label: "Owner Crown",
            tooltip: "Show or copy the current server owner",
            color: "brand",
            onClick(event) {
                showOwnerModal(event.guildId || "", event.channelId);
            },
        });
        syncOwnerCrowns();
    },

    stop() {
        started = false;
        removeSlot?.();
        removeSlot = null;
        while (crownCleanups.length) crownCleanups.pop()?.();
    },

    gateway: {
        READY() {
            syncOwnerCrowns();
        },
        GUILD_CREATE() {
            syncOwnerCrowns();
        },
        GUILD_UPDATE() {
            syncOwnerCrowns();
        },
        GUILD_DELETE() {
            syncOwnerCrowns();
        },
    },

    commands: [
        {
            name: "owner",
            description: "Show the owner of the current (or specified) server",
            usage: "/owner [guildId]",
            execute(ctx) {
                const ch = stores.channel(ctx.channelId);
                if (!ctx.args[0] && ch?.type === 3 && ch.owner_id) {
                    const owner = stores.user(String(ch.owner_id));
                    const label = owner?.global_name || owner?.username || String(ch.owner_id);
                    messages.sendBotMessage(ctx.channelId, `Owner of ${ch.name || "Group DM"}: ${label} (<@${ch.owner_id}>)`);
                    return { cancel: true };
                }
                const gid = ctx.args[0] || ch?.guild_id || "";
                const guild = gid ? stores.guild(gid) : undefined;
                if (!guild?.owner_id) {
                    messages.sendBotMessage(ctx.channelId, "ForceOwnerCrown: server owner not cached.");
                    return { cancel: true };
                }
                const owner = stores.user(String(guild.owner_id));
                const label = owner?.global_name || owner?.username || String(guild.owner_id);
                messages.sendBotMessage(ctx.channelId, `Owner of ${guild.name || gid}: ${label} (<@${guild.owner_id}>)`);
                return { cancel: true };
            },
        },
    ],
});
