const { definePlugin, definePluginSettings, OptionType, dataStore, ui, stores, messages, files, native } = equicord;

const STORE_KEY = "EditUsers_overrides";

const enum OverrideFlags {
    None = 0,
    PreferServerNicks = 1 << 0,
    DisableNicks = 1 << 1,
    KeepServerAvatar = 1 << 2,
    DisableServerAvatars = 1 << 3,
    KeepServerBanner = 1 << 4,
    DisableServerBanners = 1 << 5,
    OverrideRoleColor = 1 << 6,
    UseDefaultAvatar = 1 << 7,
}

type UserTag = "" | "BOT" | "OFFICIAL" | "SERVER" | "ORIGINAL_POSTER" | "NONE";

interface CosmeticOverride {
    skuId: string;
    name?: string;
    asset?: string;
    label?: string;
    palette?: string;
}

interface UserOverride {
    username?: string;
    usernameColor?: string;
    avatarUrl?: string;
    bannerUrl?: string;
    bannerColor?: string;
    pronouns?: string;
    decoration?: string | CosmeticOverride;
    profileEffect?: string | CosmeticOverride;
    nameplate?: string | CosmeticOverride;
    profileFrame?: string | CosmeticOverride;
    tag?: UserTag;
    flags?: OverrideFlags;
}

const FLAG_DEFS: readonly { key: string; flag: OverrideFlags; label: string; }[] = [
    { key: "disableNicks", flag: OverrideFlags.DisableNicks, label: "Hide server nicknames" },
    { key: "preferServerNicks", flag: OverrideFlags.PreferServerNicks, label: "Prefer server nicknames over override" },
    { key: "overrideRoleColor", flag: OverrideFlags.OverrideRoleColor, label: "Override server role colours" },
    { key: "useDefaultAvatar", flag: OverrideFlags.UseDefaultAvatar, label: "Use Discord's default avatar" },
    { key: "disableServerAvatars", flag: OverrideFlags.DisableServerAvatars, label: "Hide server avatars" },
    { key: "keepServerAvatar", flag: OverrideFlags.KeepServerAvatar, label: "Prefer server avatars over override" },
    { key: "disableServerBanners", flag: OverrideFlags.DisableServerBanners, label: "Hide server banners" },
    { key: "keepServerBanner", flag: OverrideFlags.KeepServerBanner, label: "Prefer server banners over override" },
];

const TAG_OPTIONS: readonly { label: string; value: UserTag; }[] = [
    { label: "Default", value: "" },
    { label: "App", value: "BOT" },
    { label: "Official", value: "OFFICIAL" },
    { label: "Server", value: "SERVER" },
    { label: "Original Poster", value: "ORIGINAL_POSTER" },
    { label: "Hide tag", value: "NONE" },
];

let overrides: Record<string, UserOverride> = {};
let editorUserId = "";
let active = false;
let currentRunId = 0;
const cleanups: (() => void)[] = [];

function hasFlag(flags: OverrideFlags | undefined, flag: OverrideFlags): boolean {
    return Boolean((flags ?? 0) & flag);
}

function normalizeHex(raw: string): string {
    const clean = raw.trim().replace(/^#/, "");
    return /^[0-9a-fA-F]{6}$/.test(clean) ? clean.toLowerCase() : "";
}

function isEmptyOverride(ov: UserOverride): boolean {
    return !ov.username &&
        !ov.usernameColor &&
        !ov.avatarUrl &&
        !ov.bannerUrl &&
        !ov.bannerColor &&
        !ov.pronouns &&
        !ov.decoration &&
        !ov.profileEffect &&
        !ov.nameplate &&
        !ov.profileFrame &&
        !ov.tag &&
        !(ov.flags ?? 0);
}

function saveOverrides(): void {
    void dataStore.set(STORE_KEY, overrides);
}

function updateUserOverride(userId: string, updater: (ov: UserOverride) => void): void {
    const next: UserOverride = { ...(overrides[userId] ?? {}) };
    updater(next);
    if (isEmptyOverride(next)) {
        delete overrides[userId];
    } else {
        overrides[userId] = next;
    }
    saveOverrides();
}

function getEffectiveName(userId: string | undefined, nickname?: string | null): string | undefined {
    if (!userId) return nickname ?? undefined;
    const ov = overrides[userId];
    if (!ov) return nickname ?? undefined;
    if (hasFlag(ov.flags, OverrideFlags.DisableNicks)) {
        return ov.username || undefined;
    }
    if (hasFlag(ov.flags, OverrideFlags.PreferServerNicks) && nickname) {
        return nickname;
    }
    return ov.username || nickname || undefined;
}

function applyToUserObject(user: Record<string, any> | undefined): boolean {
    if (!user || typeof user.id !== "string") return false;
    const ov = overrides[user.id];
    if (!ov) return false;
    let changed = false;
    if (ov.username) {
        user.global_name = ov.username;
        user.username = ov.username;
        changed = true;
    }
    if (ov.pronouns && user.pronouns !== ov.pronouns) {
        user.pronouns = ov.pronouns;
        changed = true;
    }
    if (ov.bannerColor) {
        const parsed = parseInt(ov.bannerColor, 16);
        if (!Number.isNaN(parsed) && user.accent_color !== parsed) {
            user.accent_color = parsed;
            changed = true;
        }
    }
    if (ov.decoration) {
        const deco = typeof ov.decoration === "string"
            ? { asset: ov.decoration, sku_id: "" }
            : { asset: ov.decoration.asset ?? "", sku_id: ov.decoration.skuId };
        user.avatar_decoration_data = deco;
        changed = true;
    }
    if (hasFlag(ov.flags, OverrideFlags.UseDefaultAvatar) && user.avatar !== null) {
        user.avatar = null;
        changed = true;
    }
    if (ov.tag === "NONE") {
        if (user.bot) { user.bot = false; changed = true; }
        if (user.system) { user.system = false; changed = true; }
    } else if (ov.tag === "BOT") {
        if (!user.bot) { user.bot = true; changed = true; }
    } else if (ov.tag === "OFFICIAL") {
        if (!user.bot) { user.bot = true; changed = true; }
        if (!user.system) { user.system = true; changed = true; }
    } else if (ov.tag === "SERVER") {
        if (!user.system) { user.system = true; changed = true; }
    }
    return changed;
}

function applyToMember(userId: string | undefined, member: Record<string, any> | undefined): boolean {
    if (!userId || !member || typeof member !== "object") return false;
    const ov = overrides[userId];
    if (!ov) return false;
    let changed = false;
    const nextNick = getEffectiveName(userId, member.nick);
    if (hasFlag(ov.flags, OverrideFlags.DisableNicks)) {
        const target = ov.username ?? null;
        if (member.nick !== target) {
            member.nick = target;
            changed = true;
        }
    } else if (nextNick && nextNick !== member.nick && (!hasFlag(ov.flags, OverrideFlags.PreferServerNicks) || !member.nick)) {
        member.nick = nextNick;
        changed = true;
    }
    if (hasFlag(ov.flags, OverrideFlags.DisableServerAvatars) && member.avatar) {
        member.avatar = null;
        changed = true;
    }
    if (hasFlag(ov.flags, OverrideFlags.DisableServerBanners) && member.banner) {
        member.banner = null;
        changed = true;
    }
    return changed;
}

function applyToMemberList(members: unknown): boolean {
    if (!Array.isArray(members)) return false;
    let changed = false;
    for (const m of members) {
        if (!m || typeof m !== "object") continue;
        if (applyToUserObject(m.user)) changed = true;
        if (applyToMember(m.user?.id, m)) changed = true;
    }
    return changed;
}

function applyToMessage(data: Record<string, any>): boolean {
    if (!data || typeof data !== "object") return false;
    let changed = applyToUserObject(data.author);
    if (applyToMember(data.author?.id, data.member)) changed = true;
    if (data.referenced_message && typeof data.referenced_message === "object") {
        if (applyToUserObject(data.referenced_message.author)) changed = true;
        if (applyToMember(data.referenced_message.author?.id, data.referenced_message.member)) changed = true;
    }
    if (Array.isArray(data.mentions)) {
        for (const mention of data.mentions) {
            if (applyToUserObject(mention)) changed = true;
            if (applyToMember(mention?.id, mention?.member)) changed = true;
        }
    }
    return changed;
}

async function exportOverridesBackup(): Promise<void> {
    const ok = await files.saveJson("edit-users-overrides.json", JSON.stringify(overrides, null, 2));
    if (ok) native.showToast?.(`Exported ${Object.keys(overrides).length} user override(s).`, "success");
}

async function importOverridesBackup(): Promise<void> {
    const raw = await files.pickJson();
    if (!raw) return;
    try {
        const parsed = JSON.parse(raw);
        if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
            native.showToast?.("Backup must be a JSON object mapping user IDs to overrides.", "danger");
            return;
        }
        let count = 0;
        for (const [uid, entry] of Object.entries(parsed)) {
            if (!/^\d{17,20}$/.test(uid) || !entry || typeof entry !== "object" || Array.isArray(entry)) continue;
            overrides[uid] = { ...(overrides[uid] ?? {}), ...(entry as UserOverride) };
            count++;
        }
        saveOverrides();
        native.showToast?.(`Imported overrides for ${count} ${count === 1 ? "user" : "users"}.`, "success");
    } catch {
        native.showToast?.("Failed to parse EditUsers backup JSON.", "danger");
    }
}

const settings = definePluginSettings({
    userOverridesEditor: {
        type: OptionType.COMPONENT,
        description: "Manage local user appearance overrides and import/export backups.",
        render(): Equicord.UiNode {
            const entries = Object.entries(overrides);
            const selectedId = editorUserId.trim();
            const current: UserOverride = selectedId ? (overrides[selectedId] ?? {}) : {};

            const children: Equicord.UiNode[] = [
                {
                    type: "heading",
                    title: "Edit Users",
                    description: `${entries.length} user override(s) saved locally. Back up or edit overrides below.`,
                },
                {
                    type: "row",
                    gap: 8,
                    wrap: true,
                    children: [
                        { type: "button", id: "eu-import", label: "Import Backup", icon: "icons/Download.svg", variant: "secondary", action: "import" },
                        { type: "button", id: "eu-export", label: "Export Backup", icon: "icons/CloudUpload.svg", variant: "secondary", action: "export" },
                    ],
                },
                { type: "divider" },
                {
                    type: "input",
                    id: "eu-user-id",
                    value: editorUserId,
                    placeholder: "Target User ID (snowflake)",
                    action: "set-user-id",
                },
            ];

            if (entries.length > 0) {
                children.push({
                    type: "select",
                    id: "eu-pick-existing",
                    value: overrides[selectedId] ? selectedId : "",
                    options: [
                        { label: "Select an edited user...", value: "" },
                        ...entries.map(([id, ov]) => ({
                            label: `${ov.username || stores.user(id)?.username || id} (${id})`,
                            value: id,
                        })),
                    ],
                    action: "select-existing",
                });
            }

            if (/^\d{1,20}$/.test(selectedId)) {
                children.push(
                    { type: "input", id: "eu-name", value: current.username ?? "", placeholder: "Display Name override", action: "set-username" },
                    { type: "input", id: "eu-color", value: current.usernameColor ? `#${current.usernameColor}` : "", placeholder: "Username Colour (#rrggbb)", action: "set-color" },
                    { type: "input", id: "eu-pronouns", value: current.pronouns ?? "", placeholder: "Pronouns override", action: "set-pronouns" },
                    { type: "input", id: "eu-banner-color", value: current.bannerColor ? `#${current.bannerColor}` : "", placeholder: "Banner Colour (#rrggbb)", action: "set-banner-color" },
                    { type: "input", id: "eu-avatar-url", value: current.avatarUrl ?? "", placeholder: "Optional Avatar URL (https://...)", action: "set-avatar-url" },
                    { type: "input", id: "eu-banner-url", value: current.bannerUrl ?? "", placeholder: "Optional Banner URL (https://...)", action: "set-banner-url" },
                    {
                        type: "select",
                        id: "eu-tag",
                        value: current.tag ?? "",
                        options: TAG_OPTIONS.map(t => ({ label: `Message Tag: ${t.label}`, value: t.value })),
                        action: "set-tag",
                    },
                    ...FLAG_DEFS.map<Equicord.UiNode>(f => ({
                        type: "switch",
                        id: `eu-flag-${f.key}`,
                        label: f.label,
                        value: hasFlag(current.flags, f.flag),
                        action: `toggle-flag:${f.key}`,
                    })),
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "button", id: "eu-reset-user", label: "Reset All", variant: "danger_secondary", action: "reset-user" },
                        ],
                    },
                );
            }

            return { type: "stack", gap: 8, children };
        },
        onAction(action, value) {
            if (action === "import") { void importOverridesBackup(); return; }
            if (action === "export") { void exportOverridesBackup(); return; }
            if (action === "set-user-id" || action === "select-existing") {
                editorUserId = (value ?? "").replace(/\D/g, "");
                return;
            }
            const uid = editorUserId.trim();
            if (!uid) return;
            if (action === "reset-user") {
                delete overrides[uid];
                saveOverrides();
                native.showToast?.(`Cleared overrides for ${uid}.`, "info");
                return;
            }
            if (action === "set-username") {
                updateUserOverride(uid, ov => { ov.username = (value ?? "").trim() || undefined; });
            } else if (action === "set-color") {
                const hex = normalizeHex(value ?? "");
                updateUserOverride(uid, ov => { ov.usernameColor = hex || undefined; });
            } else if (action === "set-pronouns") {
                updateUserOverride(uid, ov => { ov.pronouns = (value ?? "").trim() || undefined; });
            } else if (action === "set-banner-color") {
                const hex = normalizeHex(value ?? "");
                updateUserOverride(uid, ov => { ov.bannerColor = hex || undefined; });
            } else if (action === "set-avatar-url") {
                const url = (value ?? "").trim();
                if (!url || /^https?:\/\//i.test(url)) {
                    updateUserOverride(uid, ov => { ov.avatarUrl = url || undefined; });
                }
            } else if (action === "set-banner-url") {
                const url = (value ?? "").trim();
                if (!url || /^https?:\/\//i.test(url)) {
                    updateUserOverride(uid, ov => { ov.bannerUrl = url || undefined; });
                }
            } else if (action === "set-tag") {
                const tag = (value ?? "") as UserTag;
                updateUserOverride(uid, ov => { ov.tag = tag || undefined; });
            } else if (action.startsWith("toggle-flag:")) {
                const key = action.slice("toggle-flag:".length);
                const def = FLAG_DEFS.find(f => f.key === key);
                if (!def) return;
                const enabled = value === "true";
                updateUserOverride(uid, ov => {
                    const prev = ov.flags ?? OverrideFlags.None;
                    ov.flags = enabled ? (prev | def.flag) : (prev & ~def.flag);
                });
            }
        },
    },
});

function formatOverrideSummary(ov: UserOverride): string {
    const parts = [
        ov.username ? `Name: "${ov.username}"` : null,
        ov.usernameColor ? `Colour: #${ov.usernameColor.toUpperCase()}` : null,
        ov.pronouns ? `Pronouns: ${ov.pronouns}` : null,
        ov.bannerColor ? `Banner: #${ov.bannerColor.toUpperCase()}` : null,
        ov.tag ? `Tag: ${ov.tag}` : null,
        ov.flags ? `Flags: ${FLAG_DEFS.filter(f => hasFlag(ov.flags, f.flag)).map(f => f.key).join(", ")}` : null,
    ].filter(Boolean);
    return parts.join("\n");
}

function handleEditUserClick(event: Equicord.UiClickEvent): void {
    const userId = event.userId || "";
    if (!userId) {
        const entries = Object.entries(overrides);
        ui.modals.alert(
            "Edit Users",
            entries.length
                ? entries.slice(0, 15).map(([id, ov]) => `• ${id} → "${ov.username || "(custom)"}"${ov.pronouns ? ` (${ov.pronouns})` : ""}`).join("\n")
                : "No local user overrides set. Use /edituser <userId> <newName|clear> or EditUsers settings.",
        );
        return;
    }

    editorUserId = userId;
    const user = stores.user(userId);
    const realName = user?.global_name || user?.username || userId;
    const current = overrides[userId];
    const clip = (native.readClipboard?.() ?? "").trim();
    const hasClipboardName = clip.length > 0 && clip.length <= 32 && !/[\r\n]/.test(clip);

    if (hasClipboardName && clip !== current?.username) {
        ui.modals.confirm({
            title: `Edit User ${realName}`,
            body: `Locally rename ${realName} (${userId}) to "${clip}"?${current?.username ? `\nCurrent override: "${current.username}"` : ""}`,
            confirmText: "Save",
            onConfirm() {
                updateUserOverride(userId, ov => { ov.username = clip; });
                native.showToast?.("User edits saved.", "success");
            },
        });
        return;
    }

    if (current && !isEmptyOverride(current)) {
        ui.modals.confirm({
            title: `Edit User ${realName}`,
            body: `Current local override for ${realName}:\n${formatOverrideSummary(current)}\n\nOpen EditUsers settings to edit all fields, copy a new name (<=32 chars) to clipboard, or confirm to reset all.`,
            confirmText: "Reset All",
            onConfirm() {
                delete overrides[userId];
                saveOverrides();
                native.showToast?.(`EditUsers: cleared local override for ${realName}.`, "info");
            },
        });
        return;
    }

    const cmd = `/edituser ${userId} `;
    native.copyToClipboard?.(cmd);
    native.showToast?.("Copied /edituser command template to clipboard.", "info");
    ui.modals.alert(
        `Edit User ${realName}`,
        `No local override is set for ${realName} (${userId}).\nOpen EditUsers settings to edit name, colour, pronouns, tags, and flags, or paste "${cmd}<newName>" in chat.`,
    );
}

definePlugin({
    name: "EditUsers",
    description: "Customize how users appear in your Discord client.",
    tags: ["Appearance", "Customisation"],
    authors: [{ name: "V", id: "343383572805058560" }],
    settings,

    async start() {
        active = true;
        const runId = ++currentRunId;
        const saved = await dataStore.get<Record<string, UserOverride>>(STORE_KEY);
        if (!active || runId !== currentRunId) return;
        if (saved && typeof saved === "object") overrides = { ...saved };

        const menuItem = {
            icon: "icons/Pencil.svg",
            id: "vc-edit-user",
            label: "Edit User",
            onClick: handleEditUserClick,
        };
        cleanups.push(
            ui.contextMenus.add("user-context", menuItem),
            ui.contextMenus.add("user-profile-overflow-menu", menuItem),
        );
    },

    stop() {
        active = false;
        currentRunId++;
        while (cleanups.length) cleanups.pop()?.();
        overrides = {};
        editorUserId = "";
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!data || typeof data !== "object") return;
            let changed = applyToUserObject(data.user);
            if (Array.isArray(data.users)) {
                for (const u of data.users) {
                    if (applyToUserObject(u)) changed = true;
                }
            }
            if (Array.isArray(data.guilds)) {
                for (const g of data.guilds) {
                    if (applyToMemberList(g?.members)) changed = true;
                }
            }
            if (Array.isArray(data.private_channels)) {
                for (const ch of data.private_channels) {
                    if (Array.isArray(ch?.recipients)) {
                        for (const u of ch.recipients) {
                            if (applyToUserObject(u)) changed = true;
                        }
                    }
                }
            }
            if (changed) return data;
        },
        GUILD_CREATE(data: Record<string, any>) {
            if (applyToMemberList(data?.members)) return data;
        },
        GUILD_MEMBERS_CHUNK(data: Record<string, any>) {
            if (applyToMemberList(data?.members)) return data;
        },
        MESSAGE_CREATE(data: Record<string, any>) {
            if (applyToMessage(data)) return data;
        },
        MESSAGE_UPDATE(data: Record<string, any>) {
            if (applyToMessage(data)) return data;
        },
        GUILD_MEMBER_UPDATE(data: Record<string, any>) {
            if (!data || typeof data !== "object") return;
            let changed = applyToUserObject(data.user);
            if (applyToMember(data.user?.id, data)) changed = true;
            if (changed) return data;
        },
        GUILD_MEMBER_ADD(data: Record<string, any>) {
            if (!data || typeof data !== "object") return;
            let changed = applyToUserObject(data.user);
            if (applyToMember(data.user?.id, data)) changed = true;
            if (changed) return data;
        },
        TYPING_START(data: Record<string, any>) {
            if (!data?.member) return;
            let changed = applyToUserObject(data.member.user);
            if (applyToMember(data.user_id ?? data.member.user?.id, data.member)) changed = true;
            if (changed) return data;
        },
        VOICE_STATE_UPDATE(data: Record<string, any>) {
            if (!data?.member) return;
            let changed = applyToUserObject(data.member.user);
            if (applyToMember(data.user_id ?? data.member.user?.id, data.member)) changed = true;
            if (changed) return data;
        },
        MESSAGE_REACTION_ADD(data: Record<string, any>) {
            if (!data?.member) return;
            let changed = applyToUserObject(data.member.user);
            if (applyToMember(data.user_id ?? data.member.user?.id, data.member)) changed = true;
            if (changed) return data;
        },
        USER_UPDATE(data: Record<string, any>) {
            if (applyToUserObject(data)) return data;
        },
    },

    commands: [
        {
            name: "edituser",
            description: "Set, list, import/export, or clear local display overrides for a user",
            usage: "/edituser <userId> <newName|clear|color #hex|pronouns text|bannercolor #hex|tag BOT/OFFICIAL/SERVER/NONE|flag name> | /edituser <list|export|import>",
            execute(ctx) {
                const sub = (ctx.args[0] || "").toLowerCase();
                if (sub === "list") {
                    const entries = Object.entries(overrides);
                    messages.sendBotMessage(
                        ctx.channelId,
                        entries.length
                            ? entries.map(([id, ov]) => `${id} -> "${ov.username || "(custom)"}"${ov.pronouns ? ` (${ov.pronouns})` : ""}${ov.usernameColor ? ` #${ov.usernameColor}` : ""}`).join("\n")
                            : "EditUsers: no local user overrides set.",
                    );
                    return { cancel: true };
                }
                if (sub === "export") {
                    void exportOverridesBackup();
                    return { cancel: true };
                }
                if (sub === "import") {
                    void importOverridesBackup();
                    return { cancel: true };
                }

                const userId = ctx.args[0]?.replace(/\D/g, "") || "";
                const field = (ctx.args[1] || "").toLowerCase();
                const rest = ctx.args.slice(1).join(" ").trim();
                if (!userId || !rest) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /edituser <userId> <newName|clear>");
                    return { cancel: true };
                }
                if (rest.toLowerCase() === "clear") {
                    delete overrides[userId];
                    saveOverrides();
                    messages.sendBotMessage(ctx.channelId, `EditUsers: cleared override for ${userId}.`);
                    return { cancel: true };
                }
                if (ctx.args.length >= 3 && (field === "color" || field === "colour" || field === "bannercolor")) {
                    const rawVal = ctx.args[2];
                    const hex = rawVal.toLowerCase() === "clear" ? "" : normalizeHex(rawVal);
                    if (rawVal.toLowerCase() !== "clear" && !hex) {
                        return { reply: "Provide a 6-digit hex colour like #ff5500 or 'clear'." };
                    }
                    updateUserOverride(userId, ov => {
                        if (field === "bannercolor") ov.bannerColor = hex || undefined;
                        else ov.usernameColor = hex || undefined;
                    });
                    messages.sendBotMessage(ctx.channelId, `EditUsers: updated ${field} for ${userId}.`);
                    return { cancel: true };
                }
                if (ctx.args.length >= 3 && field === "pronouns") {
                    const val = ctx.args.slice(2).join(" ").trim();
                    updateUserOverride(userId, ov => { ov.pronouns = val.toLowerCase() === "clear" ? undefined : val; });
                    messages.sendBotMessage(ctx.channelId, `EditUsers: updated pronouns for ${userId}.`);
                    return { cancel: true };
                }
                if (ctx.args.length >= 3 && field === "tag") {
                    const rawTag = ctx.args[2].toUpperCase();
                    const valid = TAG_OPTIONS.find(t => t.value === rawTag || (rawTag === "CLEAR" && t.value === ""));
                    if (!valid) {
                        return { reply: "Valid tags: BOT, OFFICIAL, SERVER, ORIGINAL_POSTER, NONE, clear." };
                    }
                    updateUserOverride(userId, ov => { ov.tag = valid.value || undefined; });
                    messages.sendBotMessage(ctx.channelId, `EditUsers: set tag for ${userId} to ${valid.label}.`);
                    return { cancel: true };
                }
                if (ctx.args.length >= 3 && field === "flag") {
                    const flagName = ctx.args[2].toLowerCase();
                    const def = FLAG_DEFS.find(f => f.key.toLowerCase() === flagName);
                    if (!def) {
                        return { reply: `Valid flags: ${FLAG_DEFS.map(f => f.key).join(", ")}` };
                    }
                    let nowOn = false;
                    updateUserOverride(userId, ov => {
                        const prev = ov.flags ?? OverrideFlags.None;
                        nowOn = !hasFlag(prev, def.flag);
                        ov.flags = nowOn ? (prev | def.flag) : (prev & ~def.flag);
                    });
                    messages.sendBotMessage(ctx.channelId, `EditUsers: ${def.label} = ${nowOn} for ${userId}.`);
                    return { cancel: true };
                }

                if (rest.length > 32 || /[\r\n]/.test(rest)) {
                    return { reply: "Enter a single-line name of up to 32 characters." };
                }
                updateUserOverride(userId, ov => { ov.username = rest; });
                messages.sendBotMessage(ctx.channelId, `EditUsers: locally renamed ${userId} to "${rest}".`);
                return { cancel: true };
            },
        },
    ],
});
