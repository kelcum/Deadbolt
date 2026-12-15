import { files } from "@api/Files";
import { native } from "@api/Native";
import { notifications } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { stores } from "@api/Stores";
import { ui } from "@api/UI";
import { EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { getContextMessage } from "../viewRaw/messageContext";

interface ContactEntry {
    id: string;
    type: number;
    username: string;
    discriminator: string;
}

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
        location: "channeltoolbar",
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
    authors: [EquicordDevs.veygax, EquicordDevs.dat_insanity],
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
    },
});
