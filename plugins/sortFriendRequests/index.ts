const { OptionType, definePlugin, definePluginSettings, dataStore, stores, messages, styles } = equicord;

const STORE_KEY = "SortFriendRequests_receivedAt";
const SORT_FRIENDS_CSS = `
.vc-sortFriends-wrapper {
    display: flex;
    flex-direction: row;
    justify-content: space-between;
    align-items: center;
    width: 100%;
    margin-right: 0.5em;
}
.vc-sortFriends-tooltip {
    max-width: none;
    white-space: nowrap;
}
.vc-sortFriends-date {
    color: var(--text-muted);
    font-family: var(--font-code);
}
`;

let running = false;
let disposeStyle: (() => void) | null = null;
let receivedAt: Record<string, number> = {};
const pendingTypes = new Map<string, number>();

const settings = definePluginSettings({
    showDates: {
        type: OptionType.BOOLEAN,
        description: "Show dates on friend requests",
        default: false,
        restartNeeded: true,
    },
});

function parseSince(since: unknown): number | null {
    if (typeof since === "number" && Number.isFinite(since)) return since;
    if (typeof since === "string" && since) {
        const ms = Date.parse(since);
        if (Number.isFinite(ms)) return ms;
    }
    return null;
}

function formatDate(ts: number): string {
    const d = new Date(ts);
    if (Number.isNaN(d.getTime())) return "";
    try {
        return new Intl.DateTimeFormat(undefined, {
            month: "numeric",
            day: "numeric",
            year: "numeric",
        }).format(d);
    } catch {
        return d.toISOString().slice(0, 10);
    }
}

definePlugin({
    name: "SortFriends",
    description: "Sorts friend requests by date of receipt",
    tags: ["Friends", "Organisation"],
    authors: [
        { name: "Megumin", id: "545581357812678656" },
        { name: "gii", id: "156481332652802048" },
    ],
    settings,

    async start() {
        running = true;
        disposeStyle = styles.register("sort-friend-requests", SORT_FRIENDS_CSS);
        const saved = await dataStore.get<Record<string, number>>(STORE_KEY);
        if (running && saved && typeof saved === "object") {
            receivedAt = { ...saved, ...receivedAt };
        }
    },

    stop() {
        running = false;
        disposeStyle?.();
        disposeStyle = null;
        receivedAt = {};
        pendingTypes.clear();
    },

    gatewayBefore: {
        READY(data: Record<string, any>) {
            if (!Array.isArray(data?.relationships) || data.relationships.length < 2) return;
            const pending: any[] = [];
            const others: any[] = [];
            for (const rel of data.relationships) {
                const t = Number(rel?.type);
                if (t === 3 || t === 4) pending.push(rel);
                else others.push(rel);
            }
            if (pending.length < 2) return;
            pending.sort((a, b) => {
                const ta = parseSince(a?.since) ?? receivedAt[String(a?.id ?? a?.user_id ?? "")] ?? 0;
                const tb = parseSince(b?.since) ?? receivedAt[String(b?.id ?? b?.user_id ?? "")] ?? 0;
                return tb - ta;
            });
            data.relationships = [...others, ...pending];
            return data;
        },
    },

    gateway: {
        READY(data: Record<string, any>) {
            if (!Array.isArray(data?.relationships)) return;
            let dirty = false;
            const activePending = new Set<string>();
            pendingTypes.clear();
            for (const rel of data.relationships) {
                const id = String(rel?.id ?? rel?.user_id ?? "");
                if (!id) continue;
                const type = Number(rel?.type);
                if (type === 3 || type === 4) {
                    activePending.add(id);
                    pendingTypes.set(id, type);
                    const since = parseSince(rel?.since);
                    if (since && receivedAt[id] !== since) {
                        receivedAt[id] = since;
                        dirty = true;
                    } else if (!receivedAt[id]) {
                        receivedAt[id] = Date.now();
                        dirty = true;
                    }
                } else if (receivedAt[id]) {
                    delete receivedAt[id];
                    dirty = true;
                }
            }
            for (const id of Object.keys(receivedAt)) {
                if (!activePending.has(id)) {
                    delete receivedAt[id];
                    dirty = true;
                }
            }
            if (dirty) void dataStore.set(STORE_KEY, receivedAt);
        },
        RELATIONSHIP_ADD(data: Record<string, any>) {
            const id = String(data?.id ?? data?.user_id ?? "");
            if (!id) return;
            const type = Number(data?.type);
            if (type === 3 || type === 4) {
                pendingTypes.set(id, type);
                const since = parseSince(data?.since);
                if (since) {
                    receivedAt[id] = since;
                    void dataStore.set(STORE_KEY, receivedAt);
                } else if (!receivedAt[id]) {
                    receivedAt[id] = Date.now();
                    void dataStore.set(STORE_KEY, receivedAt);
                }
            } else {
                pendingTypes.delete(id);
                if (receivedAt[id]) {
                    delete receivedAt[id];
                    void dataStore.set(STORE_KEY, receivedAt);
                }
            }
        },
        RELATIONSHIP_REMOVE(data: Record<string, any>) {
            const id = String(data?.id ?? data?.user_id ?? "");
            if (!id) return;
            pendingTypes.delete(id);
            if (receivedAt[id]) {
                delete receivedAt[id];
                void dataStore.set(STORE_KEY, receivedAt);
            }
        },
    },

    commands: [
        {
            name: "pendingreqs",
            description: "List tracked pending friend requests sorted by most recently received",
            usage: "/pendingreqs",
            execute(ctx) {
                const entries = Object.entries(receivedAt).sort((a, b) => b[1] - a[1]);
                if (!entries.length) {
                    messages.sendBotMessage(ctx.channelId, "No tracked pending friend requests.");
                    return { cancel: true };
                }
                const lines = entries.slice(0, 15).map(([id, ts]) => {
                    const u = stores.user(id);
                    const name = u?.global_name || u?.username || id;
                    const relType = pendingTypes.get(id) ?? Number(stores.relationship(id)?.type);
                    const dir = relType === 3 ? "[Incoming] " : relType === 4 ? "[Outgoing] " : "";
                    const date = settings.store.showDates ? ` (${formatDate(ts)})` : "";
                    return `• ${dir}${name}${date}`;
                });
                messages.sendBotMessage(ctx.channelId, `Pending friend requests:\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
