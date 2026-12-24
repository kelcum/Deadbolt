import * as DataStore from "@api/DataStore";
import { ChannelStore, GuildStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin from "@utils/types";

const MAX_ALIASES = 100;

type Kind = "user" | "server" | "channel";
interface Alias { name: string; kind: string; id: string; }

let aliases: Alias[] = [];

const storeKey = () => `zot:LocalAliases:${UserStore.getCurrentUser()?.id}`;

async function reload() {
    aliases = (await DataStore.get<Alias[]>(storeKey())) ?? [];
    equicord.ui.messageDecorations.refresh();
}

function realName({ kind, id }: Pick<Alias, "kind" | "id">) {
    if (kind === "user") {
        const user = UserStore.getUser(id);
        return user?.global_name ?? user?.username ?? id;
    }
    return (kind === "server" ? GuildStore.getGuild(id) : ChannelStore.getChannel(id))?.name || id;
}

async function openEditor(target?: { kind: Kind; id: string; }) {
    await reload();
    const existing = aliases.find(({ kind, id }) => kind === target?.kind && id === target.id);
    let name = existing?.name ?? "";
    let status = "";

    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 12,
        children: [
            { type: "text", text: "Aliases are only visible to you. People's aliases show next to their name in chat, and every alias can be found with /dbalias.", size: 12, color: "muted" },
            ...(target ? [{
                type: "row" as const,
                gap: 8,
                align: "center" as const,
                children: [
                    { type: "input" as const, id: "alias-name", value: name, placeholder: `Alias for ${realName(target)}`, action: "name" },
                    { type: "button" as const, id: "alias-save", label: "Save", action: "save" },
                ],
            }] : []),
            ...(status ? [{ type: "text" as const, text: status }] : []),
            {
                type: "scroll",
                maxHeight: 320,
                gap: 8,
                children: aliases.length
                    ? aliases.map(alias => ({
                        type: "row",
                        gap: 8,
                        align: "center",
                        children: [
                            { type: "text", text: `${alias.name}: ${realName(alias)} (${alias.kind})`, flexGrow: 1 },
                            { type: "button", id: `alias-remove-${alias.kind}-${alias.id}`, label: "Remove", variant: "danger_secondary", action: `remove:${alias.name}` },
                        ],
                    }))
                    : [{ type: "text", text: "No aliases yet. Right click a person, channel or server and pick Edit Local Alias.", color: "muted" }],
            },
        ],
    });
    const change = async (next: Alias[]) => {
        await DataStore.set(storeKey(), next);
        await reload();
    };
    const modal = openModal({
        title: "Local Aliases",
        size: "md",
        body: body(),
        footer: [{ label: "Close", action: "close", variant: "primary" }],
        async onAction(action, value) {
            if (action === "close") {
                modal.close();
                return;
            }
            if (action === "name") {
                name = value ?? "";
                return;
            }
            if (action === "save" && target) {
                const wanted = name.trim();
                const rest = aliases.filter(({ kind, id }) => kind !== target.kind || id !== target.id);
                if (!/^[a-zA-Z0-9 _-]{1,32}$/.test(wanted)) status = "Use 1 to 32 letters, numbers, spaces, underscores or dashes.";
                else if (rest.some(alias => alias.name === wanted)) status = "Something else already has that alias.";
                else if (rest.length >= MAX_ALIASES) status = "You can have up to 100 aliases.";
                else {
                    await change([...rest, { name: wanted, ...target }]);
                    status = "Alias saved.";
                }
            } else {
                await change(aliases.filter(alias => `remove:${alias.name}` !== action));
                status = "Alias removed.";
            }
            modal.update({ body: body() });
        },
    });
}

const menu = (kind: Kind, key: "userId" | "channelId" | "guildId"): Equicord.NavContextMenuPatchCallback => (children, context) => {
    const id = context[key];
    if (id) children.push({ id: `db-alias-${kind}`, label: "Edit Local Alias", onClick: () => { openEditor({ kind, id }); } });
};

definePlugin({
    name: "LocalCustomization",
    description: "Manage your private aliases in one place and show people's aliases beside their names in chat.",
    authors: [DeadboltDevs.Zot],
    tags: ["Customisation", "Organisation"],

    contextMenus: {
        "user-context": menu("user", "userId"),
        "guild-context": menu("server", "guildId"),
        "channel-context": menu("channel", "channelId"),
        "thread-context": menu("channel", "channelId"),
        "gdm-context": menu("channel", "channelId"),
    },

    renderMessageDecoration({ message }) {
        const alias = aliases.find(({ kind, id }) => kind === "user" && id === message.author.id);
        return alias ? { type: "badge", text: alias.name } : null;
    },

    toolboxActions: { "Local Aliases": () => { openEditor(); } },
    settingsAboutComponent: () => ({ type: "button", id: "open-aliases", label: "Manage Local Aliases", action: "open" }),
    onAboutAction() { openEditor(); },

    gateway: { READY: reload, "equicord:channel-select": reload },
    start: reload,
});
