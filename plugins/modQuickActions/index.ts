import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { GuildStore, PermissionStore, UserStore } from "@api/Stores";
import { DeadboltDevs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const UNITS: Record<string, [number, string]> = { s: [1000, "second"], m: [60_000, "minute"], h: [3_600_000, "hour"], d: [86_400_000, "day"], w: [604_800_000, "week"] };
const MAX_TIMEOUT = 28 * 86_400_000;
const DELETE_OPTIONS = [
    { label: "Don't delete any", value: "0" },
    { label: "Previous hour", value: "3600" },
    { label: "Previous 24 hours", value: "86400" },
    { label: "Previous 7 days", value: "604800" },
];

const settings = definePluginSettings({
    timeouts: {
        type: OptionType.STRING,
        description: "Timeout lengths shown in the menu, separated by commas. Use s, m, h, d or w, up to 28 days.",
        default: "60s, 5m, 10m, 1h, 1d, 1w",
    },
    reasons: {
        type: OptionType.STRING,
        description: "Saved reasons you can pick before acting, one per line.",
        multiline: true,
        default: "Spam\nHarassment\nOff topic\nBreaking the server rules",
    },
});

interface Action {
    title: string;
    about: string;
    confirm: string;
    done: string;
    ban?: boolean;
    run(headers: Record<string, string>, deleteSeconds: number): Promise<unknown>;
}

function parseLengths(text: string) {
    return text.split(/[\s,]+/).flatMap(part => {
        const match = /^(\d+)([smhdw])$/i.exec(part);
        if (!match) return [];
        const count = Number(match[1]);
        const [unit, name] = UNITS[match[2].toLowerCase()];
        const ms = count * unit;
        return ms > 0 && ms <= MAX_TIMEOUT ? [{ ms, label: `${count} ${name}${count === 1 ? "" : "s"}` }] : [];
    });
}

const errorText = (error: any): string => error.body?.message ?? "Discord refused that action.";

function openAction({ title, about, confirm, done, ban, run }: Action) {
    const reasons = settings.store.reasons.split("\n").map(r => r.trim()).filter(Boolean);
    let reason = "";
    let deleteSeconds = "0";
    let busy = false;
    let error = "";

    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 12,
        children: [
            ...(error ? [{ type: "notice" as const, color: "danger" as const, text: error }] : []),
            { type: "text", text: about },
            { type: "text", text: "Reason", weight: 600 },
            ...(reasons.length ? [{
                type: "select" as const,
                id: "mod-saved-reason",
                value: reasons.includes(reason) ? reason : "",
                options: [{ label: "Pick a saved reason", value: "" }, ...reasons.map(r => ({ label: r, value: r }))],
                action: "pick",
            }] : []),
            { type: "input", id: "mod-reason", value: reason, placeholder: "Shown in the audit log", action: "reason" },
            ...(ban ? [
                { type: "text" as const, text: "Delete their messages", weight: 600 },
                { type: "select" as const, id: "mod-delete", value: deleteSeconds, options: DELETE_OPTIONS, action: "delete" },
            ] : []),
        ],
    });
    const footer = (): Equicord.CustomModalFooterButton[] => [
        { label: "Cancel", action: "cancel", variant: "secondary" },
        { label: confirm, action: "confirm", variant: "danger", disabled: busy },
    ];
    const refresh = () => modal.update({ body: body(), footer: footer() });

    async function act() {
        if (busy) return;
        busy = true;
        refresh();
        const audit = reason.trim().slice(0, 512);
        try {
            await run(audit ? { "X-Audit-Log-Reason": encodeURIComponent(audit) } : {}, Number(deleteSeconds));
            modal.close();
            showToast?.(done, "success");
        } catch (e) {
            error = errorText(e);
            busy = false;
            refresh();
        }
    }

    const modal = openModal({
        title,
        size: "sm",
        body: body(),
        footer: footer(),
        onAction(action, value) {
            if (action === "cancel") modal.close();
            else if (action === "confirm") act();
            else if (action === "reason") reason = value ?? "";
            else {
                if (action === "pick") reason = value ?? "";
                else deleteSeconds = value ?? "0";
                refresh();
            }
        },
    });
}

definePlugin({
    name: "ModQuickActions",
    description: "Time out, kick or ban someone from their right click menu with your own timeout lengths and saved reasons.",
    tags: ["Servers", "Utility"],
    authors: [DeadboltDevs.K3],
    settings,

    contextMenus: {
        "user-context"(children, { userId, guildId }) {
            const guild = guildId && GuildStore.getGuild(guildId);
            if (!userId || !guild || userId === UserStore.getCurrentUser()?.id || userId === guild.owner_id) return;

            const name = UserStore.getUser(userId)?.username ?? "this member";
            const member = `/guilds/${guildId}/members/${userId}`;
            const items: Equicord.ContextMenuChildItem[] = [];
            const lengths = parseLengths(settings.store.timeouts);
            if (PermissionStore.can(PermissionsBits.MODERATE_MEMBERS, guild)) items.push(
                ...(lengths.length ? [{
                    id: "vc-modquick-timeout",
                    label: "Timeout",
                    children: lengths.map(({ ms, label }) => ({
                        id: `vc-modquick-timeout-${ms}`,
                        label,
                        onClick: () => openAction({
                            title: `Timeout ${name} for ${label}`,
                            about: `${name} won't be able to chat, react or join voice until it ends.`,
                            confirm: "Timeout",
                            done: `Timed out ${name}.`,
                            run: headers => RestAPI.patch({ url: member, headers, body: { communication_disabled_until: new Date(Date.now() + ms).toISOString() } }),
                        }),
                    })),
                }] : []),
                {
                    id: "vc-modquick-untimeout",
                    label: "Remove Timeout",
                    onClick() {
                        RestAPI.patch({ url: member, body: { communication_disabled_until: null } })
                            .then(() => showToast?.(`Removed the timeout from ${name}.`, "success"), error => showToast?.(errorText(error), "critical"));
                    },
                },
            );
            if (PermissionStore.can(PermissionsBits.KICK_MEMBERS, guild)) items.push({
                id: "vc-modquick-kick",
                label: "Kick",
                danger: true,
                onClick: () => openAction({
                    title: `Kick ${name}`,
                    about: `${name} is removed from this server and can join again with an invite.`,
                    confirm: "Kick",
                    done: `Kicked ${name}.`,
                    run: headers => RestAPI.del({ url: member, headers }),
                }),
            });
            if (PermissionStore.can(PermissionsBits.BAN_MEMBERS, guild)) items.push({
                id: "vc-modquick-ban",
                label: "Ban",
                danger: true,
                onClick: () => openAction({
                    title: `Ban ${name}`,
                    about: `${name} is removed from this server and can't join again until unbanned.`,
                    confirm: "Ban",
                    done: `Banned ${name}.`,
                    ban: true,
                    run: (headers, delete_message_seconds) => RestAPI.put({ url: `/guilds/${guildId}/bans/${userId}`, headers, body: { delete_message_seconds } }),
                }),
            });
            if (items.length) children.push({ id: "vc-modquick", label: "Quick Mod", children: items });
        },
    },
});
