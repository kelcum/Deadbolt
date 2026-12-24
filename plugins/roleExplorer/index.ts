import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import { ChannelStore, GuildStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

const PAGE = 15;
const LIMIT = 30;

interface Member {
    id: string;
    name: string;
}

function rolesOf(guildId: string): Record<string, any>[] {
    return [...GuildStore.getGuild(guildId)?.roles ?? []].sort((a, b) => b.position - a.position);
}

function membersOf(guildId: string, roleId: string): Member[] {
    return (GuildStore.getGuild(guildId)?.members ?? [])
        .filter((member: any) => roleId === guildId || member.roles?.includes(roleId))
        .map((member: any) => {
            const id = member.user?.id ?? member.user_id;
            const user = UserStore.getUser(id) ?? member.user;
            return { id, name: member.nick ?? user?.global_name ?? user?.username ?? "Unknown user" };
        });
}

function openRoleExplorer(guildId: string) {
    let role: Record<string, any> | undefined;
    let query = "";
    let limit = LIMIT;

    const body = (): Equicord.UiNode => {
        const term = query.trim().toLowerCase();
        const items: Member[] = (role ? membersOf(guildId, role.id) : rolesOf(guildId) as Member[]).filter(({ id, name }) => name.toLowerCase().includes(term) || id === term);
        const rows: Equicord.UiNode[] = items.slice(0, limit).map(({ id, name }) => role
            ? { type: "row", gap: 12, align: "center", children: [{ type: "avatar", userId: id, name, size: 24 }, { type: "text", text: name, flexGrow: 1 }, { type: "text", text: id, size: 12, color: "muted" }] }
            : { type: "button", id: `role-${id}`, label: name, action: `role:${id}` });
        return {
            type: "stack",
            gap: 12,
            children: [
                { type: "text", text: GuildStore.getGuild(guildId)?.name ?? "Server unavailable", size: 12, color: "muted" },
                ...(role ? [{ type: "button" as const, id: "role-back", label: "Back", action: "back" }, { type: "text" as const, text: role.name, weight: 600 }] : []),
                { type: "input", id: "role-search", value: query, placeholder: role ? "Search members" : "Search roles", action: "search" },
                { type: "text", text: role ? `${items.length} matching members that Discord has loaded. This is not a full member list.` : `${items.length} matching roles`, size: 12, color: "muted" },
                { type: "scroll", maxHeight: 360, gap: 8, children: rows.length ? rows : [{ type: "text", text: "No results.", color: "muted" }] },
                ...(items.length > limit ? [{ type: "button" as const, id: "role-more", label: "Show more", variant: "secondary" as const, action: "more" }] : []),
            ],
        };
    };

    const modal = openModal({
        title: "Role explorer",
        size: "md",
        body: body(),
        footer: [{ label: "Refresh", action: "refresh", variant: "secondary" }, { label: "Close", action: "close", variant: "primary" }],
        onAction(action, value) {
            if (action === "close") {
                modal.close();
                return;
            }
            if (action === "more") limit += LIMIT;
            else if (action !== "refresh") {
                query = action === "search" ? value ?? "" : "";
                limit = LIMIT;
            }
            if (action === "back") role = undefined;
            if (action.startsWith("role:")) role = rolesOf(guildId).find(r => r.id === action.slice(5));
            modal.update({ body: body() });
        },
    });
}

const guildMenu: Equicord.NavContextMenuPatchCallback = (children, { guildId }) => {
    if (guildId) children.push({ id: "db-role-explorer", label: "Browse roles", onClick: () => openRoleExplorer(guildId) });
};

definePlugin({
    name: "RoleExplorer",
    description: "Browse roles and members already loaded in the current server cache.",
    authors: [DeadboltDevs.Zot],
    tags: ["Roles", "Servers"],
    contextMenus: { "guild-context": guildMenu, "guild-header-popout": guildMenu },

    toolboxActions: {
        "Browse roles"() {
            const channelId = SelectedChannelStore.getChannelId();
            const guildId = channelId && ChannelStore.getChannel(channelId)?.guild_id;
            if (guildId) openRoleExplorer(guildId);
            else showToast?.("Open a server first.", "critical");
        },
    },

    commands: [{
        name: "dbroles",
        description: "Find roles or cached members of a role.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        options: [
            { name: "query", description: "Role name or ID.", type: ApplicationCommandOptionType.STRING },
            { name: "members", description: "List cached members of an exact role.", type: ApplicationCommandOptionType.BOOLEAN },
            { name: "page", description: "Page number.", type: ApplicationCommandOptionType.INTEGER },
        ],
        execute(args, ctx) {
            const reply = (content: string) => { sendBotMessage(ctx.channel.id, { content }); };
            const guildId = ctx.guild?.id;
            if (!guildId) return reply("Open a server channel first.");
            const query = findOption(args, "query", "").trim().toLowerCase();
            const page = Math.max(1, findOption(args, "page", 1));
            const list = (items: Member[]) => items.slice((page - 1) * PAGE, page * PAGE).map(({ id, name }) => `${name.slice(0, 60)} · ${id}`).join("\n") || "No results on this page.";
            const roles = rolesOf(guildId) as Member[];
            if (!findOption(args, "members", false)) {
                const matches = roles.filter(role => role.id === query || role.name.toLowerCase().includes(query));
                return reply(`Matching roles: ${matches.length}\n${list(matches)}`);
            }
            const exact = roles.filter(role => role.id === query || role.name.toLowerCase() === query);
            if (exact.length !== 1) return reply("Enter an exact, unambiguous role name or ID.");
            const members = membersOf(guildId, exact[0].id);
            reply(`Loaded members: ${members.length} (not a complete server count)\n${list(members)}`);
        },
    }],
});
