import { saveBytes } from "@api/Files";
import { addHeaderBarButton } from "@api/HeaderBar";
import { showNotification } from "@api/Notifications";
import { definePluginSettings } from "@api/Settings";
import { RelationshipStore, UserStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { EquicordDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { getContextMessage } from "../viewRaw/messageContext";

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
        const saved = await saveBytes(filename, new TextEncoder().encode(content), { openText: settings.store.openFileAfterExport });
        if (!saved) return;
        showNotification({
            title: "Export Messages",
            body: `Message exported successfully as ${filename}`,
        });
    } catch {
        showNotification({
            title: "Export Messages",
            body: "Failed to export message",
        });
    }
}

function syncExportContactsButton(enabled: boolean): void {
    removeContactsBtn?.();
    removeContactsBtn = null;
    if (!enabled) return;

    removeContactsBtn = addHeaderBarButton("export-contacts", {
        location: "channeltoolbar",
        icon: "icons/Contacts.svg",
        label: "Export Contacts",
        tooltip: "Export Contacts to Clipboard",
        onClick() {
            const contacts = [
                ...RelationshipStore.getFriends(),
                ...RelationshipStore.getBlocked(),
                ...RelationshipStore.getPendingRequests(),
            ];
            if (!contacts.length) {
                showToast?.("No contacts loaded.", "critical");
                return;
            }
            const groups = ["friendsAdded", "blockedUsers", "incomingFriendRequests", "outgoingFriendRequests"];
            const payload: Record<string, string[]> = Object.fromEntries(groups.map(key => [key, []]));
            for (const contact of contacts) {
                const group = groups[contact.type - 1];
                if (!group) continue;
                const user = UserStore.getUser(contact.id) ?? contact.user;
                payload[group].push(formatTag(user?.username ?? contact.id, user?.discriminator));
            }
            if (copyToClipboard?.(JSON.stringify(payload))) showToast?.("Contacts copied.", "success");
            else showToast?.("Could not copy contacts.", "critical");
        },
    });
}

const settings = definePluginSettings({
    openFileAfterExport: {
        type: OptionType.BOOLEAN,
        description: "Open exported text files after saving",
        default: true,
    },
    exportContacts: {
        type: OptionType.BOOLEAN,
        description: "Show Export Contacts in the channel toolbar",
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
    contextMenus: {
        "message": (children, context) => {
            if (!context.messageId) return;
            children.push([{
                id: "export-message",
                label: "Export Message",
                async onClick() {
                    const msg = await getContextMessage(context);
                    if (msg) await exportSingleMessage(msg);
                },
            }]);
        },
    },

    start() {
        syncExportContactsButton(Boolean(settings.store.exportContacts));
    },

    stop() {
        removeContactsBtn?.();
        removeContactsBtn = null;
    },
});
