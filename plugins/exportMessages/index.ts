import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, files, ui, stores, notifications, messages, native } = equicord;

interface CachedMsg {
    id: string;
    author: { id: string; username: string; discriminator?: string; global_name?: string; };
    content: string;
    timestamp: string;
    attachments: { filename?: string; url?: string; }[];
    embeds: { title?: string; description?: string; url?: string; }[];
}

interface ContactEntry {
    id: string;
    type: number;
    username: string;
    discriminator: string;
}

const MAX_PER_CHANNEL = 200;
const channelHistory = new Map<string, CachedMsg[]>();
const contacts = new Map<string, ContactEntry>();

let removeMessageMenu: (() => void) | null = null;
let removeContactsBtn: (() => void) | null = null;

function formatTag(username: string, discriminator?: string): string {
    return discriminator && discriminator !== "0" ? `${username}#${discriminator}` : username;
}

function formatMessage(message: Record<string, any>): string {
    const author = message.author ?? {};
    const parsedDate = new Date(String(message.timestamp ?? Date.now()));
    const timestamp = Number.isNaN(parsedDate.getTime()) ? String(message.timestamp ?? "") : parsedDate.toLocaleString();

    let content = `[${timestamp}] ${formatTag(String(author.username ?? "Unknown"), author.discriminator ? String(author.discriminator) : "0")}`;
    content += `: ${typeof message.content === "string" ? message.content : ""}`;

    if (Array.isArray(message.attachments) && message.attachments.length > 0) {
        content += "\n  Attachments:";
        for (const attachment of message.attachments) {
            content += `\n    - ${attachment?.filename ?? "attachment"} (${attachment?.url ?? ""})`;
        }
    }

    if (Array.isArray(message.embeds) && message.embeds.length > 0) {
        content += "\n  Embeds:";
        for (const embed of message.embeds) {
            const title = embed?.rawTitle ?? embed?.title;
            const desc = embed?.rawDescription ?? embed?.description;
            if (title) content += `\n    Title: ${title}`;
            if (desc) content += `\n    Description: ${desc}`;
            if (embed?.url) content += `\n    URL: ${embed.url}`;
        }
    }

    return content;
}

async function exportSingleMessage(message: Record<string, any>): Promise<void> {
    const parsed = new Date(String(message.timestamp ?? Date.now()));
    const datePart = Number.isNaN(parsed.getTime()) ? new Date().toISOString().split("T")[0] : parsed.toISOString().split("T")[0];
    const filename = `message-${message.id}-${datePart}.txt`;
    const content = formatMessage(message);

    try {
        const saved = await files.saveJson(filename, content);
        if (!saved) return;
        notifications.show({
            title: "Export Messages",
            body: `Message exported successfully as ${filename}`,
        });
    } catch {
        notifications.show({
            title: "Export Messages",
            body: "Failed to export message",
        });
    }
}

function buildContactsPayload(): {
    friendsAdded: string[];
    blockedUsers: string[];
    incomingFriendRequests: string[];
    outgoingFriendRequests: string[];
} {
    const getUsernames = (type: number): string[] =>
        [...contacts.values()]
            .filter(entry => entry.type === type)
            .map(entry => formatTag(entry.username, entry.discriminator));

    return {
        friendsAdded: getUsernames(1),
        blockedUsers: getUsernames(2),
        incomingFriendRequests: getUsernames(3),
        outgoingFriendRequests: getUsernames(4),
    };
}

function copyContactsToClipboard(): void {
    if (contacts.size === 0) {
        hydrateContactsFromStores();
    }
    if (contacts.size === 0) {
        native.showToast?.("Contact list is empty. Wait for relationships to load before exporting.", "critical");
        return;
    }
    const payload = buildContactsPayload();
    native.copyToClipboard?.(JSON.stringify(payload));
    native.showToast?.("Contacts copied to clipboard successfully.", "success");
}

function hydrateContactsFromStores(): void {
    const recordRel = (rel: Record<string, any>, fallbackType: number) => {
        const id = typeof rel?.id === "string" ? rel.id : typeof rel?.user?.id === "string" ? rel.user.id : "";
        if (!id) return;
        const user = rel.user ?? stores.user(id);
        contacts.set(id, {
            id,
            type: Number(rel.type ?? fallbackType),
            username: String(user?.username ?? id),
            discriminator: String(user?.discriminator ?? "0"),
        });
    };
    for (const f of stores.friends()) recordRel(f, 1);
    for (const b of stores.blocked()) recordRel(b, 2);
}

function syncExportContactsButton(enabled: boolean): void {
    removeContactsBtn?.();
    removeContactsBtn = null;
    if (!enabled) return;

    removeContactsBtn = ui.headerBar.add("export-contacts", {
        icon: "icons/Contacts.svg",
        label: "Export Contacts",
        tooltip: "Export Contacts to Clipboard",
        onClick() {
            copyContactsToClipboard();
        },
    });
}

const settings = definePluginSettings({
    openFileAfterExport: {
        type: OptionType.BOOLEAN,
        description: "Open the exported file in the default file handler after export",
        default: true,
    },
    exportContacts: {
        type: OptionType.BOOLEAN,
        description: "Export a list of friends to your clipboard. Adds a new button to the menu bar for the friends tab.",
        default: false,
        onChange: syncExportContactsButton,
    },
});

definePlugin({
    name: "ExportMessages",
    description: "Allows you to export any message to a file",
    authors: [
        { name: "veygax", id: "1119938236245094521" },
        { name: "dat_insanity", id: "0" },
    ],
    tags: ["Chat", "Utility"],
    settings,

    start() {
        hydrateContactsFromStores();
        syncExportContactsButton(Boolean(settings.store.exportContacts));
        removeMessageMenu = ui.contextMenus.add("message", {
            icon: "icons/File.svg",
            id: "export-message",
            label: "Export Message",
            async onClick(event) {
                const msg = await getContextMessage(event);
                if (!msg) {
                    native.showToast?.("ExportMessages: could not load message.", "warning");
                    return;
                }
                await exportSingleMessage(msg);
            },
        });
    },

    stop() {
        removeMessageMenu?.();
        removeMessageMenu = null;
        removeContactsBtn?.();
        removeContactsBtn = null;
        channelHistory.clear();
        contacts.clear();
    },

    gateway: {
        READY(data: { relationships?: any[]; users?: any[]; }) {
            contacts.clear();
            const userMap = new Map<string, { username: string; discriminator: string; }>();
            if (Array.isArray(data?.users)) {
                for (const u of data.users) {
                    if (typeof u?.id === "string" && typeof u?.username === "string") {
                        userMap.set(u.id, { username: u.username, discriminator: String(u.discriminator ?? "0") });
                    }
                }
            }
            if (Array.isArray(data?.relationships)) {
                for (const r of data.relationships) {
                    if (typeof r?.id !== "string" || typeof r?.type !== "number") continue;
                    const u = r.user ?? userMap.get(r.id);
                    contacts.set(r.id, {
                        id: r.id,
                        type: r.type,
                        username: String(u?.username ?? r.id),
                        discriminator: String(u?.discriminator ?? "0"),
                    });
                }
            }
        },
        RELATIONSHIP_ADD(r: Record<string, any>) {
            if (typeof r?.id !== "string" || typeof r?.type !== "number") return;
            const u = r.user ?? stores.user(r.id);
            contacts.set(r.id, {
                id: r.id,
                type: r.type,
                username: String(u?.username ?? r.id),
                discriminator: String(u?.discriminator ?? "0"),
            });
        },
        RELATIONSHIP_UPDATE(r: Record<string, any>) {
            if (typeof r?.id !== "string" || typeof r?.type !== "number") return;
            const existing = contacts.get(r.id);
            const u = r.user ?? stores.user(r.id);
            contacts.set(r.id, {
                id: r.id,
                type: r.type,
                username: String(u?.username ?? existing?.username ?? r.id),
                discriminator: String(u?.discriminator ?? existing?.discriminator ?? "0"),
            });
        },
        RELATIONSHIP_REMOVE(r: Record<string, any>) {
            if (typeof r?.id === "string") contacts.delete(r.id);
        },
        MESSAGE_CREATE(msg: Record<string, any>) {
            if (typeof msg?.channel_id !== "string" || typeof msg?.id !== "string") return;
            let list = channelHistory.get(msg.channel_id);
            if (!list) {
                list = [];
                channelHistory.set(msg.channel_id, list);
            }
            list.push({
                id: msg.id,
                author: {
                    id: String(msg.author?.id ?? ""),
                    username: String(msg.author?.username ?? "Unknown"),
                    discriminator: String(msg.author?.discriminator ?? "0"),
                    global_name: typeof msg.author?.global_name === "string" ? msg.author.global_name : undefined,
                },
                content: typeof msg.content === "string" ? msg.content : "",
                timestamp: typeof msg.timestamp === "string" ? msg.timestamp : new Date().toISOString(),
                attachments: Array.isArray(msg.attachments) ? msg.attachments : [],
                embeds: Array.isArray(msg.embeds) ? msg.embeds : [],
            });
            if (list.length > MAX_PER_CHANNEL) list.shift();
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            if (typeof msg?.channel_id !== "string" || typeof msg?.id !== "string") return;
            const list = channelHistory.get(msg.channel_id);
            if (!list) return;
            const existing = list.find(m => m.id === msg.id);
            if (!existing) return;
            if (typeof msg.content === "string") existing.content = msg.content;
            if (Array.isArray(msg.attachments)) existing.attachments = msg.attachments;
            if (Array.isArray(msg.embeds)) existing.embeds = msg.embeds;
        },
        MESSAGE_DELETE(msg: Record<string, any>) {
            if (typeof msg?.channel_id !== "string" || typeof msg?.id !== "string") return;
            const list = channelHistory.get(msg.channel_id);
            if (!list) return;
            const idx = list.findIndex(m => m.id === msg.id);
            if (idx >= 0) list.splice(idx, 1);
        },
    },

    commands: [
        {
            name: "export",
            description: "Export recent cached messages in this channel to a file",
            usage: "/export [limit]",
            execute(ctx) {
                const limit = Math.max(1, Math.min(MAX_PER_CHANNEL, Number(ctx.args[0]) || 50));
                const byId = new Map<string, Record<string, any>>();
                for (const m of stores.messages(ctx.channelId, limit)) {
                    if (typeof m?.id === "string") byId.set(m.id, m);
                }
                for (const m of channelHistory.get(ctx.channelId) ?? []) {
                    byId.set(m.id, m);
                }
                const list = [...byId.values()].slice(-limit);
                if (!list.length) {
                    messages.sendBotMessage(ctx.channelId, "ExportMessages: no cached messages in this channel.");
                    return { cancel: true };
                }
                const payload = list.map(formatMessage).join("\n\n");
                void files
                    .saveJson(`channel-${ctx.channelId}-messages.txt`, payload)
                    .then(saved => {
                        if (saved) {
                            notifications.show({
                                title: "Export Messages",
                                body: `Exported ${list.length} message(s).`,
                            });
                        }
                    })
                    .catch(() => {
                        native.showToast?.("Failed to export messages.", "critical");
                    });
                return { cancel: true };
            },
        },
        {
            name: "exportcontacts",
            description: "Copy your contacts (friends, blocked, pending requests) to clipboard and optionally save JSON",
            usage: "/exportcontacts [file]",
            execute(ctx) {
                if (contacts.size === 0) hydrateContactsFromStores();
                const payload = buildContactsPayload();
                const serialized = JSON.stringify(payload, null, 2);
                if ((ctx.args[0] || "").toLowerCase() === "file") {
                    void files
                        .saveJson("discord-contacts.json", serialized)
                        .then(saved => {
                            if (saved) native.showToast?.(`Exported ${contacts.size} contact(s).`, "success");
                        })
                        .catch(() => {});
                } else {
                    native.copyToClipboard?.(JSON.stringify(payload));
                    messages.sendBotMessage(
                        ctx.channelId,
                        `ExportMessages: copied ${payload.friendsAdded.length} friend(s), ${payload.blockedUsers.length} blocked, ${payload.incomingFriendRequests.length} incoming, ${payload.outgoingFriendRequests.length} outgoing to clipboard.`,
                    );
                }
                return { cancel: true };
            },
        },
    ],
});
