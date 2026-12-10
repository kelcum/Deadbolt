const { OptionType, definePlugin, definePluginSettings, dataStore, ui, messages, userSettings, native, styles } = equicord;

interface FolderIconEntry {
    url: string;
    size: number;
}

const STORE_KEY = "CustomFolderIcons_icons";
const DEFAULT_SIZE = 100;
const MIN_SIZE = 25;
const MAX_SIZE = 200;

let folderIconMap: Record<string, FolderIconEntry> = {};
let started = false;
let removeMenu: (() => void) | null = null;
let removeStyle: (() => void) | null = null;

function clampSize(value: number): number {
    if (!Number.isFinite(value)) return DEFAULT_SIZE;
    return Math.min(MAX_SIZE, Math.max(MIN_SIZE, Math.round(value)));
}

function normalizeStore(raw: unknown): Record<string, FolderIconEntry> {
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
    const result: Record<string, FolderIconEntry> = {};
    for (const [id, entry] of Object.entries(raw as Record<string, any>)) {
        if (typeof entry === "string" && entry.trim()) {
            result[id] = { url: entry.trim(), size: DEFAULT_SIZE };
        } else if (entry && typeof entry === "object" && typeof entry.url === "string" && entry.url.trim()) {
            result[id] = { url: entry.url.trim(), size: clampSize(Number(entry.size ?? DEFAULT_SIZE)) };
        }
    }
    return result;
}

function escapeCssUrl(url: string): string {
    return url.replace(/["\\()\r\n]/g, "");
}

function syncFolderStyles(): void {
    if (!started) return;
    const alpha = settings.store.solidIcon ? 1 : 0.4;
    const rules: string[] = [`:root { --vc-cfi-bg-alpha: ${alpha}; }`];
    for (const [folderId, entry] of Object.entries(folderIconMap)) {
        if (!/^[a-zA-Z0-9_-]+$/.test(folderId) || !entry?.url) continue;
        const safeUrl = escapeCssUrl(entry.url);
        const size = clampSize(entry.size);
        rules.push(
            `[data-list-item-id="guildsnav___folder-${folderId}"] [class*="folderIconWrapper"] { background-image: url("${safeUrl}"); background-size: ${size}%; background-position: center; background-repeat: no-repeat; }`,
        );
    }
    removeStyle?.();
    removeStyle = styles.register("custom-folder-icons", rules.join("\n"));
}

function persistIcons(): void {
    void dataStore.set(STORE_KEY, folderIconMap);
    syncFolderStyles();
}

const settings = definePluginSettings({
    solidIcon: {
        type: OptionType.BOOLEAN,
        default: false,
        description: "Use a solid background on the background of the image",
        onChange: () => syncFolderStyles(),
    },
    folderIcons: {
        type: OptionType.COMPONENT,
        hidden: true,
        description: "folder icon settings",
        render(): Equicord.UiNode {
            return {
                type: "text",
                text: `${Object.keys(folderIconMap).length} custom folder icon(s) saved.`,
                color: "muted",
            };
        },
    },
});

function resolveFolderKey(event: Equicord.UiClickEvent): string {
    if (event.guildId) {
        const folders = userSettings.get<any[]>("guild_folders", []);
        if (Array.isArray(folders)) {
            const match = folders.find(
                f => f?.id != null && Array.isArray(f.guild_ids) && f.guild_ids.map(String).includes(String(event.guildId)),
            );
            if (match?.id != null) return String(match.id);
        }
        return "";
    }
    return event.value && /^[a-zA-Z0-9_-]+$/.test(event.value) ? event.value : "";
}

definePlugin({
    name: "CustomFolderIcons",
    description: "Customize folder icons with any png",
    tags: ["Appearance", "Customisation", "Organisation"],
    authors: [{ name: "sadan", id: "521819891141967883" }],
    settings,

    async start() {
        started = true;
        removeMenu = ui.contextMenus.add("guild-context", {
            icon: "icons/Folder.svg",
            id: "custom-folder-icons",
            label: "Change Icon",
            onClick(event) {
                const folderKey = resolveFolderKey(event);
                if (!folderKey) {
                    native.showToast?.("Select a server in a folder or use /foldericon <folderId> <url> [size].", "info");
                    return;
                }
                const clip = (native.readClipboard?.() ?? "").trim();
                const isUrl = /^https?:\/\/\S+$/i.test(clip);

                if (isUrl) {
                    const existing = folderIconMap[folderKey];
                    const nextSize = existing?.size ?? DEFAULT_SIZE;
                    ui.modals.confirm({
                        title: "Set a New Icon.",
                        body: `Set custom icon for folder ${folderKey} (size: ${nextSize}%)?\n\nNew URL: ${clip}${existing ? `\nCurrent URL: ${existing.url}` : ""}`,
                        confirmText: "Save",
                        onConfirm() {
                            if (!started) return;
                            folderIconMap[folderKey] = { url: clip, size: nextSize };
                            persistIcons();
                            native.showToast?.(`Saved custom folder icon for ${folderKey}.`, "success");
                        },
                    });
                    return;
                }

                if (folderIconMap[folderKey]) {
                    const current = folderIconMap[folderKey];
                    ui.modals.confirm({
                        title: "Set a New Icon.",
                        body: `Current icon for folder ${folderKey} (${current.size}%):\n${current.url}\n\nCopy a new https:// image URL to clipboard to replace it, or confirm to unset.`,
                        confirmText: "Unset",
                        onConfirm() {
                            if (!started) return;
                            delete folderIconMap[folderKey];
                            persistIcons();
                            native.showToast?.(`Cleared custom folder icon for ${folderKey}.`, "info");
                        },
                    });
                    return;
                }

                const savedEntries = Object.entries(folderIconMap);
                const list = savedEntries.length
                    ? `\n\nSaved icons (${savedEntries.length}):\n${savedEntries.slice(0, 10).map(([k, v]) => `• ${k} (${v.size}%): ${v.url}`).join("\n")}`
                    : "";
                ui.modals.alert(
                    "Set a New Icon.",
                    `Copy an https:// PNG/image URL to your clipboard and click "Change Icon" again, or use /foldericon <folderId> <url|clear> [size].${list}`,
                );
            },
        });

        const saved = await dataStore.get<unknown>(STORE_KEY);
        if (!started) return;
        folderIconMap = { ...normalizeStore(saved), ...folderIconMap };
        syncFolderStyles();
    },

    stop() {
        started = false;
        removeMenu?.();
        removeMenu = null;
        removeStyle?.();
        removeStyle = null;
        folderIconMap = {};
    },

    commands: [
        {
            name: "foldericon",
            description: "Set or clear a custom icon URL (and optional size 25-200%) for a server folder ID",
            usage: "/foldericon <folderId> <url|clear> [size] | /foldericon list",
            execute(ctx) {
                const folderId = (ctx.args[0] || "").trim();
                const url = (ctx.args[1] || "").trim();
                const rawSize = ctx.args[2];

                if (!folderId || folderId.toLowerCase() === "list") {
                    const entries = Object.entries(folderIconMap);
                    messages.sendBotMessage(
                        ctx.channelId,
                        entries.length
                            ? `Custom Folder Icons (${entries.length}, solid=${settings.store.solidIcon}):\n${entries.map(([k, v]) => `• ${k} (${v.size}%): ${v.url}`).join("\n")}`
                            : "No custom folder icons configured. Usage: /foldericon <folderId> <url|clear> [size]",
                    );
                    return { cancel: true };
                }

                if (!/^[a-zA-Z0-9_-]+$/.test(folderId) || !url) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /foldericon <folderId> <url|clear> [size]");
                    return { cancel: true };
                }
                if (url.toLowerCase() === "clear" || url.toLowerCase() === "unset") {
                    delete folderIconMap[folderId];
                    persistIcons();
                    messages.sendBotMessage(ctx.channelId, `Cleared custom folder icon for ${folderId}.`);
                } else {
                    if (!/^https?:\/\/\S+$/i.test(url)) return { reply: "Enter an HTTP or HTTPS image URL." };
                    const size = rawSize !== undefined ? clampSize(Number(rawSize)) : (folderIconMap[folderId]?.size ?? DEFAULT_SIZE);
                    folderIconMap[folderId] = { url, size };
                    persistIcons();
                    messages.sendBotMessage(ctx.channelId, `Set custom folder icon for ${folderId} (${size}%): ${url}`);
                }
                return { cancel: true };
            },
        },
    ],
});
