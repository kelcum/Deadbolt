import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, RestAPI, native } = equicord;

const URL_RE = /https?:\/\/[^\s<>()[\]"']+/i;

let running = false;
let removeOpenMenu: (() => void) | null = null;
let removeDeleteMenu: (() => void) | null = null;

function deleteGuild(guildId: string, guildName: string): void {
    void RestAPI.post({
        url: `/guilds/${guildId}/delete`,
        body: {},
    })
        .then(() => {
            native.showToast?.(`Deleted server ${guildName}.`, "success");
        })
        .catch(() => {
            native.showToast?.(`Failed to delete server ${guildName}.`, "danger");
        });
}

function syncMenus(): void {
    removeOpenMenu?.();
    removeOpenMenu = null;
    removeDeleteMenu?.();
    removeDeleteMenu = null;

    if (!running) return;

    if (settings.store.domain || settings.store.file) {
        removeOpenMenu = ui.contextMenus.add("message", {
            id: "vc-always-trust-open",
            icon: "icons/LinkExternalSmall.svg",
            label: "Open Link / Attachment Directly",
            async onClick(event) {
                const msg = await getContextMessage(event);
                if (!msg) return;

                let targetUrl: string | undefined;
                if (settings.store.file && Array.isArray(msg.attachments)) {
                    const firstAtt = msg.attachments.find((a: any) => typeof a?.url === "string" && a.url);
                    if (firstAtt) targetUrl = firstAtt.url;
                }
                if (!targetUrl && settings.store.domain && typeof msg.content === "string") {
                    const match = msg.content.match(URL_RE);
                    if (match) targetUrl = match[0].replace(/[.,;!?]+$/, "");
                }
                if (!targetUrl && settings.store.domain && Array.isArray(msg.embeds)) {
                    const firstEmbed = msg.embeds.find((e: any) => typeof e?.url === "string" && /^https?:\/\//i.test(e.url));
                    if (firstEmbed) targetUrl = firstEmbed.url;
                }
                if (!targetUrl) {
                    native.showToast?.("No link or attachment found in this message.", "info");
                    return;
                }
                native.openExternal?.(targetUrl);
            },
        });
    }

    if (settings.store.noDeleteSafety) {
        removeDeleteMenu = ui.contextMenus.add("guild-context", {
            id: "vc-always-trust-delete-guild",
            icon: "icons/Trash.svg",
            label: "Delete Server",
            danger: true,
            onClick(event) {
                const guildId = event.guildId;
                if (!guildId) return;
                const guild = stores.guild(guildId);
                const meId = stores.me()?.id;
                if (!guild || !meId || String(guild.owner_id ?? "") !== String(meId)) {
                    native.showToast?.("Only the server owner can delete this server.", "warning");
                    return;
                }
                const guildName = String(guild.name || guildId);
                if (settings.store.confirmModal) {
                    ui.modals.confirm({
                        title: "Delete server?",
                        body: "It's permanent, if that wasn't obvious.",
                        confirmText: "Delete",
                        onConfirm() {
                            deleteGuild(guildId, guildName);
                        },
                    });
                } else {
                    deleteGuild(guildId, guildName);
                }
            },
        });
    }
}

const settings = definePluginSettings({
    domain: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Remove the untrusted domain popup when opening links",
        restartNeeded: true,
        onChange: syncMenus,
    },
    file: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Remove the 'Potentially Dangerous Download' popup when opening links",
        restartNeeded: true,
        onChange: syncMenus,
    },
    noDeleteSafety: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Removes the enter server name requirement when deleting a server",
        restartNeeded: true,
        onChange: syncMenus,
    },
    confirmModal: {
        type: OptionType.BOOLEAN,
        description: 'Should a "are you sure you want to delete" modal be shown?',
        default: true,
    },
});

definePlugin({
    name: "AlwaysTrust",
    description: "Removes the annoying untrusted domain and suspicious file popup",
    authors: [
        { name: "zt", id: "289556910426816513" },
        { name: "trey", id: "354427199023218689" },
    ],
    tags: ["Utility"],
    settings,

    start() {
        running = true;
        syncMenus();
    },

    stop() {
        running = false;
        syncMenus();
    },
});
