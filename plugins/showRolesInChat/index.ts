const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, storage, native } = equicord;

const HIDDEN_ROLES_KEY = "hidden-role-ids";
const MAX_MESSAGE_DECOS = 200;

let running = false;
const cleanups: (() => void)[] = [];
const messageDecoCleanups = new Map<string, () => void>();
const trackedMessages = new Map<string, { guildId: string; authorId: string; isBot: boolean; memberRoles?: string[] }>();

const settings = definePluginSettings({
    showBots: {
        type: OptionType.BOOLEAN,
        description: "Whether to show the highest role on bots.",
        default: false,
        onChange: () => refreshTrackedDecorations(),
    },
    useRoleColor: {
        type: OptionType.BOOLEAN,
        description: "Use the role's color for the icon.",
        default: true,
        onChange: () => refreshTrackedDecorations(),
    },
    excludedRoles: {
        type: OptionType.CUSTOM,
        default: [] as string[],
        hidden: true,
    },
});

function getHiddenRoleIds(): string[] {
    const fromSetting = Array.isArray(settings.store.excludedRoles) ? settings.store.excludedRoles.map(String) : [];
    const fromLegacy = storage.get<string[]>(HIDDEN_ROLES_KEY, []);
    const legacyList = Array.isArray(fromLegacy) ? fromLegacy.map(String) : [];
    if (legacyList.length && !fromSetting.length) {
        settings.store.excludedRoles = legacyList;
        storage.delete(HIDDEN_ROLES_KEY);
        return legacyList;
    }
    return fromSetting;
}

function setHiddenRoleIds(ids: string[]): void {
    settings.store.excludedRoles = [...new Set(ids.map(String))];
    refreshTrackedDecorations();
}

function roleColorHex(color: unknown): string | undefined {
    const num = Number(color);
    if (Number.isFinite(num) && num > 0) {
        return `#${Math.trunc(num).toString(16).padStart(6, "0")}`;
    }
    return undefined;
}

function removeMessageDeco(messageId: string, forget = true): void {
    const dispose = messageDecoCleanups.get(messageId);
    if (dispose) {
        dispose();
        messageDecoCleanups.delete(messageId);
    }
    if (forget) trackedMessages.delete(messageId);
}

function clearAllMessageDecos(): void {
    for (const dispose of messageDecoCleanups.values()) dispose();
    messageDecoCleanups.clear();
    trackedMessages.clear();
}

function renderMessageRole(
    messageId: string,
    guildId: string,
    authorId: string,
    isBot: boolean,
    fallbackMember?: Record<string, any>,
): void {
    if (!running || !messageId || !guildId || !authorId) return;

    const memberRoles = Array.isArray(fallbackMember?.roles) ? fallbackMember.roles.map(String) : undefined;
    if (trackedMessages.has(messageId)) {
        trackedMessages.delete(messageId);
    } else if (trackedMessages.size >= MAX_MESSAGE_DECOS) {
        const oldest = trackedMessages.keys().next().value;
        if (oldest !== undefined) removeMessageDeco(oldest, true);
    }
    trackedMessages.set(messageId, { guildId, authorId, isBot, memberRoles });

    removeMessageDeco(messageId, false);
    if (isBot && !settings.store.showBots) return;

    const { roles } = getGuildMemberRoles(authorId, guildId, memberRoles ? { roles: memberRoles } : fallbackMember);
    const hidden = new Set(getHiddenRoleIds());
    const highest = roles.find(r => !hidden.has(String(r?.id)));
    if (!highest) return;

    while (messageDecoCleanups.size >= MAX_MESSAGE_DECOS) {
        const oldest = messageDecoCleanups.keys().next().value;
        if (oldest !== undefined) removeMessageDeco(oldest, true);
        else break;
    }

    const roleName = String(highest.name || highest.id);
    const color = settings.store.useRoleColor ? (roleColorHex(highest.color) ?? "default") : "default";
    const remove = ui.messageDecorations.add(
        `show-roles-in-chat-${messageId}`,
        {
            icon: "icons/Shield.svg",
            label: roleName,
            text: roleName,
            tooltip: `Role: ${roleName}`,
            color,
            messageId,
            authorId,
        },
        messageId,
    );
    messageDecoCleanups.set(messageId, remove);
}

function refreshTrackedDecorations(): void {
    if (!running) return;
    for (const [messageId, info] of [...trackedMessages.entries()]) {
        renderMessageRole(
            messageId,
            info.guildId,
            info.authorId,
            info.isBot,
            info.memberRoles ? { roles: info.memberRoles } : undefined,
        );
    }
}

function toggleRole(roleId: string): boolean {
    const hidden = getHiddenRoleIds();
    const isHidden = hidden.includes(roleId);
    if (isHidden) {
        setHiddenRoleIds(hidden.filter(id => id !== roleId));
        return false;
    }
    setHiddenRoleIds([...hidden, roleId]);
    return true;
}

function compareRoles(a: any, b: any): number {
    const posDiff = Number(b?.position ?? 0) - Number(a?.position ?? 0);
    if (posDiff !== 0) return posDiff;
    try {
        const aId = BigInt(a?.id ?? 0);
        const bId = BigInt(b?.id ?? 0);
        return aId < bId ? -1 : aId > bId ? 1 : 0;
    } catch {
        return 0;
    }
}

function getGuildMemberRoles(
    userId: string,
    guildId?: string,
    fallbackMember?: Record<string, any>,
): { guild?: Record<string, any>; roles: any[]; } {
    const guild = guildId ? stores.guild(guildId) : undefined;
    if (!guild) return { roles: [] };
    const members: any[] = Array.isArray(guild.members) ? guild.members : [];
    const member = members.find(m => String(m?.user?.id ?? m?.user_id ?? "") === userId) ?? fallbackMember;
    const roleIds = new Set<string>(Array.isArray(member?.roles) ? member.roles.map(String) : []);
    const roles = (Array.isArray(guild.roles) ? guild.roles : [])
        .filter((r: any) => roleIds.has(String(r?.id)) && String(r?.id) !== String(guildId))
        .sort(compareRoles);
    return { guild, roles };
}

function openGuildRolePickerModal(guild: Record<string, any>): void {
    const guildId = String(guild.id ?? "");
    const guildRoles = (Array.isArray(guild.roles) ? guild.roles : [])
        .filter((r: any) => r?.id && String(r.id) !== guildId)
        .sort(compareRoles);

    if (!guildRoles.length) {
        native.showToast?.("ShowRolesInChat: no roles found for this server.", "info");
        return;
    }

    const buildView = () => {
        const hiddenSet = new Set(getHiddenRoleIds());
        const rows: Equicord.UiNode[] = guildRoles.map((role: any) => {
            const rid = String(role.id);
            const rname = String(role.name || rid);
            const isHidden = hiddenSet.has(rid);
            return {
                type: "row",
                gap: 8,
                align: "center",
                justify: "between",
                paddingX: 8,
                paddingY: 5,
                radius: 6,
                hover: true,
                children: [
                    {
                        type: "text",
                        text: isHidden ? `${rname} (hidden)` : rname,
                        size: 13,
                        weight: isHidden ? 400 : 600,
                        color: isHidden ? "muted" : "text",
                        flexGrow: 1,
                    },
                    {
                        type: "button",
                        id: `sric-role-${rid}`,
                        label: isHidden ? "Show" : "Hide",
                        variant: isHidden ? "secondary" : "danger_secondary",
                        size: "small",
                        action: `toggle:${rid}`,
                    },
                ],
            };
        });

        const anyHiddenInGuild = guildRoles.some((r: any) => hiddenSet.has(String(r.id)));
        return {
            body: {
                type: "scroll",
                id: "sric-role-picker-scroll",
                height: 340,
                gap: 4,
                paddingY: 4,
                children: rows,
            } as Equicord.UiNode,
            footer: [
                {
                    id: "sric-unhide-all",
                    label: "Unhide All",
                    variant: "secondary" as const,
                    disabled: !anyHiddenInGuild && hiddenSet.size === 0,
                    action: "clear",
                },
                {
                    id: "sric-close",
                    label: "Close",
                    variant: "primary" as const,
                    action: "__eq_close__",
                },
            ],
        };
    };

    const initial = buildView();
    const modal = ui.modals.open({
        title: `Hide / Show Roles — ${String(guild.name || guildId)}`,
        size: "md",
        body: initial.body,
        footer: initial.footer,
        onAction(action) {
            if (action === "clear") {
                setHiddenRoleIds([]);
                native.showToast?.("ShowRolesInChat: unhid all roles.", "success");
                modal.update(buildView());
                return;
            }
            if (action.startsWith("toggle:")) {
                const rid = action.slice("toggle:".length);
                const found = guildRoles.find((r: any) => String(r.id) === rid);
                const rname = String(found?.name || rid);
                const nowHidden = toggleRole(rid);
                native.showToast?.(
                    nowHidden
                        ? `ShowRolesInChat: hid role "${rname}" in chat.`
                        : `ShowRolesInChat: showing role "${rname}" in chat.`,
                    nowHidden ? "info" : "success",
                );
                modal.update(buildView());
            }
        },
    });
}

function handleToggleRoleMenuClick(event: Equicord.UiClickEvent): void {
    const guildId = event.guildId || (event.channelId ? stores.channel(event.channelId)?.guild_id : undefined);
    const guild = guildId ? stores.guild(String(guildId)) : undefined;
    let roleId = event.target && /^\d{17,20}$/.test(event.target) ? event.target : "";
    let roleName = "";
    if (roleId && guild && Array.isArray(guild.roles)) {
        const found = guild.roles.find((r: any) => String(r?.id) === roleId);
        if (found) roleName = String(found.name || roleId);
        else roleId = "";
    }
    if (!roleId && event.userId && guildId) {
        const { roles } = getGuildMemberRoles(event.userId, String(guildId));
        if (roles.length) {
            roleId = String(roles[0].id);
            roleName = String(roles[0].name || roleId);
        }
    }
    if (!roleId) {
        if (guild && Array.isArray(guild.roles)) {
            openGuildRolePickerModal(guild);
            return;
        }
        const hidden = getHiddenRoleIds();
        if (hidden.length) {
            ui.modals.confirm({
                title: "Hidden Roles in Chat",
                body: `${hidden.length} role(s) are currently hidden:\n${hidden.join(", ")}`,
                confirmText: "Unhide All Roles",
                onConfirm() {
                    setHiddenRoleIds([]);
                    native.showToast?.("ShowRolesInChat: unhid all roles.", "success");
                },
            });
        } else {
            native.showToast?.("ShowRolesInChat: right-click a role or member in a server to hide/show it.", "info");
        }
        return;
    }
    const nowHidden = toggleRole(roleId);
    if (nowHidden) {
        native.showToast?.(`ShowRolesInChat: hid role "${roleName || roleId}" in chat.`, "info");
    } else {
        native.showToast?.(`ShowRolesInChat: showing role "${roleName || roleId}" in chat.`, "success");
    }
}

definePlugin({
    name: "ShowRolesInChat",
    description: "Shows a user's highest role next to their name in chat messages. Hide/show specific roles in their context menu (right-click).",
    tags: ["Appearance", "Chat", "Roles", "Servers"],
    authors: [{ name: "luca.beyer", id: "405090676771127317" }],
    settings,

    start() {
        running = true;
        cleanups.push(
            ui.contextMenus.add("dev-context", {
                icon: "icons/EyeSlash.svg",
                id: "vc-toggle-role-chat",
                label: "Hide Role in Chat",
                onClick: handleToggleRoleMenuClick,
            }),
            ui.contextMenus.add("guild-settings-role-context", {
                icon: "icons/EyeSlash.svg",
                id: "vc-toggle-role-chat-settings",
                label: "Hide Role in Chat",
                onClick: handleToggleRoleMenuClick,
            }),
        );
    },

    stop() {
        running = false;
        clearAllMessageDecos();
        while (cleanups.length) cleanups.pop()?.();
    },

    gateway: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            const messageId = typeof msg?.id === "string" ? msg.id : "";
            const authorId = typeof msg?.author?.id === "string" ? msg.author.id : "";
            const guildId = typeof msg?.guild_id === "string"
                ? msg.guild_id
                : (typeof msg?.channel_id === "string" ? stores.channel(msg.channel_id)?.guild_id : undefined);
            if (!messageId || !authorId || !guildId) return;
            renderMessageRole(messageId, String(guildId), authorId, Boolean(msg?.author?.bot), msg?.member);
        },
        MESSAGE_DELETE(data: { id?: string }) {
            if (typeof data?.id === "string") removeMessageDeco(data.id, true);
        },
        MESSAGE_DELETE_BULK(data: { ids?: string[] }) {
            if (!Array.isArray(data?.ids)) return;
            for (const id of data.ids) {
                if (typeof id === "string") removeMessageDeco(id, true);
            }
        },
    },

    commands: [
        {
            name: "chatroles",
            description: "Show a user's highest role in the current server, or hide/show a role ID",
            usage: "/chatroles [userId | hide <roleId> | show <roleId> | clear] [guildId]",
            execute(ctx) {
                const sub = ctx.args[0]?.toLowerCase() ?? "";
                if (sub === "hide" || sub === "show") {
                    const roleId = ctx.args[1]?.replace(/\D/g, "") ?? "";
                    if (!roleId) {
                        messages.sendBotMessage(ctx.channelId, `Usage: /chatroles ${sub} <roleId>`);
                        return { cancel: true };
                    }
                    const hidden = getHiddenRoleIds();
                    if (sub === "hide") setHiddenRoleIds([...hidden, roleId]);
                    else setHiddenRoleIds(hidden.filter(id => id !== roleId));
                    messages.sendBotMessage(ctx.channelId, `${sub === "hide" ? "Hid" : "Unhid"} role ${roleId} in chat.`);
                    return { cancel: true };
                }
                if (sub === "clear") {
                    setHiddenRoleIds([]);
                    messages.sendBotMessage(ctx.channelId, "Unhid all roles in chat.");
                    return { cancel: true };
                }

                const userId = ctx.args[0]?.replace(/\D/g, "") || stores.me()?.id || "";
                const guildId = ctx.args[1] || stores.channel(ctx.channelId)?.guild_id;
                const { guild, roles } = getGuildMemberRoles(userId, guildId ? String(guildId) : undefined);
                if (!userId || !guild) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /chatroles <userId> [guildId]");
                    return { cancel: true };
                }
                const user = stores.user(userId);
                if (user?.bot && !settings.store.showBots) {
                    messages.sendBotMessage(ctx.channelId, `Bot roles are hidden (enable showBots in settings).`);
                    return { cancel: true };
                }
                const hidden = new Set(getHiddenRoleIds());
                const visible = roles.filter(r => !hidden.has(String(r.id)));
                if (!visible.length) {
                    messages.sendBotMessage(ctx.channelId, `No visible roles cached for user ${userId} in ${guild.name || guildId}.`);
                } else {
                    const hiddenCount = roles.length - visible.length;
                    const suffix = hiddenCount > 0 ? `, ${hiddenCount} hidden` : "";
                    messages.sendBotMessage(ctx.channelId, `Highest role for ${userId}: ${visible[0].name} (${roles.length} role(s) total${suffix}).`);
                }
                return { cancel: true };
            },
        },
    ],
});
