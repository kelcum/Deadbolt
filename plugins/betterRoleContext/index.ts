const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, native, RestAPI } = equicord;

const settings = definePluginSettings({
    roleIconFileFormat: {
        type: OptionType.SELECT,
        description: "File format to use when viewing role icons",
        options: [
            { label: "png", value: "png", default: true },
            { label: "webp", value: "webp" },
            { label: "jpg", value: "jpg" },
        ],
    },
});

const cleanups: (() => void)[] = [];

interface RoleTarget {
    guild: Record<string, any>;
    guildId: string;
    role: Record<string, any>;
}

function withRoleTarget(
    event: Equicord.UiClickEvent,
    actionTitle: string,
    onRole: (target: RoleTarget) => void | Promise<void>,
): void {
    const guildId = event.guildId || (event.channelId && stores.channel(event.channelId)?.guild_id);
    if (!guildId) {
        native.showToast?.("Open a server first to select a role.", "info");
        return;
    }
    const guild = stores.guild(String(guildId));
    if (!guild) {
        native.showToast?.("Could not load server roles.", "warning");
        return;
    }
    const roles: Record<string, any>[] = Array.isArray(guild.roles)
        ? [...guild.roles]
            .filter(r => r && r.id != null)
            .sort((a, b) => Number(b?.position ?? 0) - Number(a?.position ?? 0))
        : [];
    if (event.value && /^\d+$/.test(event.value)) {
        const role = roles.find(item => String(item.id) === event.value);
        if (!role) {
            native.showToast?.("Could not find the selected role.", "warning");
            return;
        }
        void onRole({ guild, guildId: String(guildId), role });
        return;
    }

    if (!roles.length) {
        native.showToast?.("No roles cached for this server.", "warning");
        return;
    }

    const options = roles.map(r => {
        const hex = formatRoleColor(r);
        return {
            label: `${String(r.name || r.id)}${hex ? ` (${hex})` : ""}`,
            value: String(r.id),
        };
    });
    let selectedRoleId = options[0].value;
    const renderBody = (): Equicord.UiNode => ({
        type: "stack",
        gap: 8,
        children: [
            {
                type: "text",
                text: `Select a role in ${guild.name || guildId}:`,
                color: "muted",
            },
            {
                type: "select",
                id: "brc-role-select",
                value: selectedRoleId,
                options,
                action: "select-role",
            },
        ],
    });

    const modal = ui.modals.open({
        title: actionTitle,
        size: "sm",
        body: renderBody(),
        footer: [
            { id: "brc-cancel", label: "Cancel", variant: "secondary", action: "cancel" },
            { id: "brc-confirm", label: actionTitle, variant: "primary", action: "confirm" },
        ],
        onAction(action, value) {
            if (action === "select-role" && typeof value === "string" && value) {
                selectedRoleId = value;
                modal.update({ body: renderBody() });
                return;
            }
            if (action === "cancel") {
                modal.close();
                return;
            }
            if (action === "confirm") {
                const role = roles.find(r => String(r.id) === selectedRoleId);
                modal.close();
                if (role) {
                    void onRole({ guild, guildId: String(guildId), role });
                }
            }
        },
    });
}

function formatRoleColor(role: Record<string, any>): string | null {
    const num = Number(role?.color || role?.colors?.primary_color || 0);
    if (!Number.isFinite(num) || num <= 0) return null;
    return `#${(num & 0xffffff).toString(16).padStart(6, "0")}`;
}

definePlugin({
    name: "BetterRoleContext",
    description: "Adds options to copy role color / edit role / view role icon when right clicking roles in the user profile or in the member list",
    tags: ["Roles", "Appearance"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "goodbee", id: "658968552606400512" },
        { name: "NightmareSan", id: "304239816466235392" },
    ],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("dev-context", {
                icon: "icons/Pencil.svg",
                id: "vc-edit-role",
                label: "Edit Role",
                onClick(event) {
                    withRoleTarget(event, "Edit Role", target => {
                        native.openExternal?.(`discord://-/guilds/${target.guildId}/roles/${target.role.id}`);
                    });
                },
            }),
            ui.contextMenus.add("dev-context", {
                icon: "icons/PaintPalette.svg",
                id: "vc-copy-role-color",
                label: "Copy Role Color",
                onClick(event) {
                    withRoleTarget(event, "Copy Role Color", target => {
                        const { role } = target;
                        const hex = formatRoleColor(role);
                        if (!hex) {
                            native.showToast?.("This role has no custom color.", "info");
                            return;
                        }
                        if (native.copyToClipboard?.(hex)) {
                            native.showToast?.(`Copied role color ${hex} (${role.name}).`, "success");
                        }
                    });
                },
            }),
            ui.contextMenus.add("dev-context", {
                icon: "icons/Image.svg",
                id: "vc-view-role-icon",
                label: "View Role Icon",
                onClick(event) {
                    withRoleTarget(event, "View Role Icon", target => {
                        const { role: withIcon } = target;
                        if (!withIcon.icon) {
                            native.showToast?.("This role has no icon.", "info");
                            return;
                        }
                        const fmt = settings.store.roleIconFileFormat || "png";
                        const iconUrl = `https://cdn.discordapp.com/role-icons/${withIcon.id}/${withIcon.icon}.${fmt}?size=512`;
                        native.copyToClipboard?.(iconUrl);
                        native.showToast?.(`Copied icon URL for role ${withIcon.name || withIcon.id}.`, "success");
                        ui.modals.confirm({
                            title: `Role Icon — ${withIcon.name || withIcon.id}`,
                            body: `Role icon URL (${fmt}) copied to clipboard:\n${iconUrl}`,
                            confirmText: "Open in Browser",
                            onConfirm() {
                                native.openExternal?.(iconUrl);
                            },
                        });
                    });
                },
            }),
            ui.contextMenus.add("dev-context", {
                icon: "icons/User.svg",
                id: "vc-view-role-members",
                label: "View Role Members",
                onClick(event) {
                    withRoleTarget(event, "View Role Members", async target => {
                        const members: Record<string, any>[] = Array.isArray(target.guild.members) ? target.guild.members : [];
                        const cachedById = new Map<string, string>();
                        for (const m of members) {
                            const uid = String(m?.user?.id ?? m?.user_id ?? "");
                            if (!uid) continue;
                            const label = m.nick || m.user?.global_name || m.user?.username || uid;
                            if (String(target.role.id) === target.guildId || (Array.isArray(m.roles) && m.roles.map(String).includes(String(target.role.id)))) {
                                cachedById.set(uid, label);
                            }
                        }

                        try {
                            const res = await RestAPI.get<string[]>({
                                url: `/guilds/${target.guildId}/roles/${target.role.id}/member-ids`,
                            });
                            if (res.ok && Array.isArray(res.body)) {
                                for (const rawId of res.body) {
                                    const uid = String(rawId);
                                    if (!cachedById.has(uid)) {
                                        const u = stores.user(uid);
                                        cachedById.set(uid, u?.global_name || u?.username || uid);
                                    }
                                }
                            }
                        } catch {
                            // Fall back to locally cached guild members.
                        }

                        const names = [...cachedById.values()].sort((a, b) => a.localeCompare(b));
                        const shown = names.slice(0, 100);
                        const suffix = names.length > 100 ? `\n...and ${names.length - 100} more` : "";
                        ui.modals.alert(
                            `Role Members — ${target.role.name} (${names.length})`,
                            shown.length ? `${shown.join("\n")}${suffix}` : "No members found for this role.",
                        );
                    });
                },
            }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "roleinfo",
            description: "Inspect and copy a role's hex color and icon URL",
            usage: "/roleinfo <roleNameOrId> [guildId]",
            execute(ctx) {
                const args = [...ctx.args];
                let guildId = String(stores.channel(ctx.channelId)?.guild_id ?? "");
                if (args.length > 1 && /^\d{17,20}$/.test(args[args.length - 1])) {
                    guildId = args.pop()!;
                }
                const query = args.join(" ").trim().toLowerCase();
                const guild = guildId ? stores.guild(guildId) : undefined;
                if (!query || !guild) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /roleinfo <roleNameOrId> [guildId]");
                    return { cancel: true };
                }
                const roles: any[] = Array.isArray(guild.roles) ? guild.roles : [];
                const role = roles.find(r => String(r?.id) === query || String(r?.name ?? "").toLowerCase() === query)
                    ?? roles.find(r => String(r?.name ?? "").toLowerCase().includes(query));
                if (!role) {
                    messages.sendBotMessage(ctx.channelId, `Role "${query}" not found in server ${guildId}.`);
                    return { cancel: true };
                }
                const hex = formatRoleColor(role);
                const iconUrl = role.icon
                    ? `https://cdn.discordapp.com/role-icons/${role.id}/${role.icon}.${settings.store.roleIconFileFormat || "png"}`
                    : "none";
                if (hex) native.copyToClipboard?.(hex);
                messages.sendBotMessage(
                    ctx.channelId,
                    `Role ${role.name} (${role.id}) | Color: ${hex ? `${hex} (copied)` : "none"} | Icon: ${iconUrl}`,
                );
                return { cancel: true };
            },
        },
    ],
});
