import { RestAPI } from "@api/RestAPI";
import { ChannelStore, GuildStore, PermissionStore, UserStore } from "@api/Stores";
import { PermissionsBits } from "@utils/constants";

type Entity = Record<string, any>;

function canUpload(channel: Entity, guild?: Entity) {
    if (!channel.guild_id) return channel.type === 1 || channel.type === 3;
    const thread = [10, 11, 12].includes(channel.type);
    if (!thread && ![0, 2, 5, 13].includes(channel.type)) return false;
    if (thread && channel.thread_metadata?.locked) return false;
    const send = thread ? PermissionsBits.SEND_MESSAGES_IN_THREADS : PermissionsBits.SEND_MESSAGES;
    const required = PermissionsBits.VIEW_CHANNEL | PermissionsBits.ATTACH_FILES | send;
    const permissions = PermissionStore.computePermissions(channel, undefined, guild);
    return permissions !== undefined && (permissions & required) === required;
}

function voice(channel: Entity) {
    return channel.type === 2 || channel.type === 13;
}

function resultIcon(channel?: Entity) {
    if (!channel) return "Server";
    if (!channel.guild_id) return "Chat";
    if (channel.type === 13) return "Stage";
    if (voice(channel)) return "VoiceNormal";
    if ([10, 11, 12].includes(channel.type)) return "Thread";
    return "Text";
}

function normalize(value: string) {
    return value.toLowerCase().replace(/[#_\s-]+/g, " ").trim();
}

export function destinations(originalId: string, redraw: () => void) {
    const guilds = new Map(GuildStore.getGuilds().map(g => [String(g.id), g]));
    const channels = new Map(ChannelStore.getChannels().map(c => [String(c.id), c]));
    const original = ChannelStore.getChannel(originalId);
    if (original) channels.set(originalId, original);
    let selected = originalId;
    let query = "";
    let visible: string[] = [];
    let closed = false;
    let loading = 0;
    let failed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const requested = new Set<string>();
    const indexed = new Set<string>();
    let indexing = false;
    const sourceGuild = original?.guild_id;

    function label(channel: Entity) {
        if (channel.guild_id) {
            const server = guilds.get(channel.guild_id)?.name;
            return server && channel.name ? server + (voice(channel) ? "  ·  Voice: " : "  ·  #") + channel.name : "";
        }
        const user = channel.recipients?.[0] ?? (channel.recipient_ids?.[0] && UserStore.getUser(channel.recipient_ids[0]));
        return channel.name || user?.global_name || user?.username || "";
    }

    function target() {
        if (closed || query || !selected) return;
        const channel = ChannelStore.getChannel(selected) ?? channels.get(selected);
        if (!channel || !label(channel)) return;
        const current = channel.guild_id && GuildStore.getGuild(channel.guild_id);
        const guild = current && PermissionStore.computePermissions(current, undefined, current) !== undefined
            ? current : guilds.get(channel.guild_id);
        if (canUpload(channel, guild)) return channel;
    }

    function schedule() {
        clearTimeout(timer);
        if (!query) return;
        timer = setTimeout(() => {
            if (closed) return;
            const text = normalize(query);
            const matches = [...guilds.values()].filter(g => {
                const name = normalize(g.name || "");
                return name && (text === name || text.startsWith(name + " "));
            });
            const named = matches.sort((a, b) => b.name.length - a.name.length)[0];
            if (named) {
                void loadServer(named);
                return;
            }
            const terms = text.split(" ");
            const matchingGuilds = new Set<string>();
            for (const channel of channels.values()) {
                if (!channel.guild_id || !channel.name) continue;
                const name = normalize(channel.name);
                if (terms.every(term => name.includes(term))) matchingGuilds.add(channel.guild_id);
            }
            // Resolve permission snapshots for cached channel matches even if the query has no server name.
            const candidates = [...matchingGuilds].map(id => guilds.get(id)).filter((guild): guild is Entity =>
                !!guild && !requested.has(guild.id) && PermissionStore.computePermissions(guild, undefined, guild) === undefined);
            void hydrateMatches(candidates, query);
            if (text.length >= 2) void indexChannels();

        }, 250);
    }

    async function hydrateMatches(candidates: Entity[], term: string) {
        for (const guild of candidates) {
            if (closed || query !== term) return;
            await loadServer(guild);
        }
    }

    // Some servers do not have any channel names in the gateway cache until opened.
    // Query only channel lists here. Fetch roles or membership only for actual matches.
    async function indexChannels() {
        if (indexing) return;
        indexing = true;
        loading++;
        try {
            const candidates = [...guilds.values()].filter(guild => !indexed.has(guild.id));
            const scan = async () => {
                while (!closed && normalize(query).length >= 2) {
                    const guild = candidates.shift();
                    if (!guild) return;
                    if (indexed.has(guild.id) || requested.has(guild.id)) continue;
                    try {
                        const { body } = await RestAPI.get<Entity[]>("/guilds/" + guild.id + "/channels");
                        if (closed) return;
                        if (!Array.isArray(body)) throw new Error();
                        indexed.add(guild.id);
                        for (const channel of body) channels.set(channel.id, { ...channel, guild_id: guild.id });
                        const terms = normalize(query).split(" ");
                        if (body.some(channel => channel.name && terms.every(term =>
                            normalize([guild.name, channel.name].join(" ")).includes(term)))) {
                            await loadServer(guild);
                            if (!closed) redraw();
                        }
                    } catch {
                        failed = true;
                    }
                }
            };
            await Promise.all([scan(), scan()]);
        } finally {
            indexing = false;
            loading--;
            if (!closed) redraw();
        }
    }

    // READY may have channel names but lack a complete role or member snapshot.
    async function loadServer(guild: Entity) {
        const id = guild.id;
        const uid = UserStore.getCurrentUser()?.id;
        if (!uid || requested.has(id)) return;
        const cached = [...channels.values()].some(c => c.guild_id === id && c.name && [0, 5].includes(c.type));
        if ((indexed.has(id) || (id !== sourceGuild && cached)) && PermissionStore.computePermissions(guild, undefined, guild) !== undefined) return;
        requested.add(id);
        loading++;
        redraw();
        try {
            const base = "/guilds/" + id;
            const me = guild.members?.find((m: Entity) => (m.user?.id ?? m.user_id) === uid);
            const [details, list, member] = await Promise.all([
                guild.roles?.length ? { body: guild } : RestAPI.get<Entity>(base),
                indexed.has(id) ? { body: [] } : RestAPI.get<Entity[]>(base + "/channels"),
                me?.roles ? { body: me } : RestAPI.get<Entity>(base + "/members/" + uid),
            ]);
            if (closed) return;
            if (!details.body?.roles || !Array.isArray(list.body) || !member.body?.roles) throw new Error();
            guilds.set(id, { ...guild, ...details.body, members: [member.body] });
            indexed.add(id);
            for (const channel of list.body) channels.set(channel.id, { ...channel, guild_id: id });
        } catch {
            failed = true;
            requested.delete(id);
        } finally {
            loading--;
            if (!closed) redraw();
        }
    }

    async function loadNames() {
        if (![...guilds.values()].some(g => !g.name) && guilds.size) return;
        loading++;
        try {
            let after: string | undefined;
            do {
                const { body }: { body: Entity[] } = await RestAPI.get<Entity[]>({ url: "/users/@me/guilds", query: { limit: 200, after } });
                if (closed) return;
                if (!Array.isArray(body)) throw new Error();
                for (const server of body) {
                    if (server.name) guilds.set(server.id, { ...guilds.get(server.id), id: server.id, name: server.name });
                }
                if (body.length < 200 || after === body.at(-1)?.id) break;
                after = body.at(-1)?.id;
            } while (after && !closed);
            schedule();
        } catch {
            failed = true;
        } finally {
            loading--;
            if (!closed) redraw();
        }
    }

    function change(action: string, value?: string) {
        if (action === "search") {
            query = value ?? "";
            schedule();
        } else if (action.startsWith("pick:") && visible.includes(action.slice(5))) {
            selected = action.slice(5);
            query = "";
            clearTimeout(timer);
        } else if (action.startsWith("guild:") && visible.includes(action.slice(6))) {
            const guild = guilds.get(action.slice(6));
            if (guild) {
                query = guild.name + " ";
                schedule();
            }
        }
    }

    function render(): Equicord.UiNode[] {
        const channel = target();
        const rows: Equicord.UiNode[] = [{
            type: "input", id: "destination", action: "search", value: query,
            placeholder: channel ? "Send to " + label(channel) : "Search servers and channels",
        }];
        visible = [];
        if (!query) return rows;
        const text = normalize(query);
        const terms = text.split(" ");
        const results: { id: string; name: string; rank: number; server: boolean }[] = [];
        const found = new Set<string>();
        for (const channel of channels.values()) {
            const name = label(channel);
            const guildName = guilds.get(channel.guild_id)?.name ?? "";
            const key = normalize([guildName, channel.name || name].join(" "));
            if (!name || !terms.every(term => key.includes(term))) continue;
            if (!canUpload(channel, guilds.get(channel.guild_id))) continue;
            found.add(channel.guild_id);
            const exact = normalize(channel.name || "");
            const rank = normalize(name.replace("·", "")) === text ? 0 : exact === text ? 1 : exact === terms.at(-1) ? 2 : 3;
            const context = channel.guild_id ? (channel.guild_id === sourceGuild ? -0.5 : 0) : 3;
            results.push({ id: channel.id, name, rank: rank + context + (voice(channel) ? 4 : 0), server: false });
        }
        for (const guild of guilds.values()) {
            if (guild.name && !found.has(guild.id) && normalize(guild.name).includes(text))
                results.push({ id: guild.id, name: guild.name, rank: 4, server: true });
        }
        results.sort((a, b) => a.rank - b.rank || a.name.localeCompare(b.name));
        const suggestions: Equicord.UiNode[] = [];
        for (const { id, name, server } of results.slice(0, 20)) {
            visible.push(id);
            const action = (server ? "guild:" : "pick:") + id;
            const item = server ? undefined : channels.get(id);
            const guild = item?.guild_id && guilds.get(item.guild_id);
            const parent = item?.parent_id && channels.get(item.parent_id);
            const title: Equicord.UiNode[] = [
                { type: "text", text: item?.name || name, size: 15, weight: 500 },
            ];
            if (parent?.name) title.push({ type: "text", text: parent.name, size: 10, color: "muted" });
            const children: Equicord.UiNode[] = [
                { type: "icon", icon: "icons/" + resultIcon(item) + ".svg", size: 18, color: "muted" },
                { type: "row", gap: 4, align: "center", flexGrow: 1, minWidth: 0, overflowHidden: true, children: title },
            ];
            if (guild) children.push({
                type: "row", maxWidth: 155, overflowHidden: true,
                children: [{ type: "text", text: guild.name, size: 13, color: "muted" }],
            });
            suggestions.push({
                type: "row", action, hover: true, align: "center", gap: 6, paddingX: 10, height: 34, minHeight: 34, flexShrink: 0, radius: 4,
                overflowHidden: true, children,
            });
        }
        if (loading && suggestions.length) rows.push({ type: "text", color: "muted", text: "Checking more channels…" });
        if (suggestions.length) rows.push({ type: "scroll", height: Math.min(204, suggestions.length * 34), gap: 0, children: suggestions });
        if (!visible.length) rows.push({
            type: "text", color: "muted", text: loading ? "Searching…" : failed ? "Could not load all channels." : "No matching channels",
        });
        return rows;
    }

    void loadNames().then(() => {
        if (closed || !original?.guild_id) return;
        const guild = guilds.get(original.guild_id);
        if (guild) void loadServer(guild);
    });
    return { render, change, target, searching: () => !!query, close() { closed = true; clearTimeout(timer); } };
}
