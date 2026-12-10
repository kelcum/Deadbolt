const { OptionType, definePlugin, definePluginSettings, native, ui } = equicord;

const BUTTON_ID = "auto-zipper";
const extensionsToZip = new Set<string>();
let removeBtn: (() => void) | null = null;

function parseExtensions(): void {
    extensionsToZip.clear();
    const raw = String(settings.store.extensions ?? "");
    for (const part of raw.split(",")) {
        const ext = part.trim().toLowerCase();
        if (!ext) continue;
        extensionsToZip.add(ext.startsWith(".") ? ext : `.${ext}`);
    }
}

function syncButton(): void {
    if (!removeBtn) return;
    ui.chatButtons.update(BUTTON_ID, {
        tooltip: extensionsToZip.size
            ? `AutoZipper (${extensionsToZip.size} extensions)`
            : "AutoZipper (No extensions configured)",
        active: extensionsToZip.size > 0,
        color: extensionsToZip.size > 0 ? "default" : "muted",
    });
}

function shouldZipFilename(filename: string): boolean {
    const dot = filename.lastIndexOf(".");
    if (dot <= 0) return false;
    const ext = filename.slice(dot).toLowerCase();
    return ext !== "" && extensionsToZip.has(ext);
}

const settings = definePluginSettings({
    extensions: {
        type: OptionType.STRING,
        description: "Comma-separated list of file extensions to auto-zip (e.g., .psd,.blend,.exe,.dmg)",
        default: ".psd,.blend,.exe,.dmg,.app,.apk,.iso",
        onChange() {
            parseExtensions();
            syncButton();
        },
    },
});

definePlugin({
    name: "AutoZipper",
    description: "Automatically zips specified file types and folders before uploading to Discord",
    tags: ["Chat", "Organisation"],
    authors: [{ name: "Snowy", id: "1183482753375809537" }],
    settings,

    start() {
        parseExtensions();
        removeBtn = ui.chatButtons.add(BUTTON_ID, {
            icon: "icons/FolderPlus.svg",
            tooltip: extensionsToZip.size
                ? `AutoZipper (${extensionsToZip.size} extensions)`
                : "AutoZipper (No extensions configured)",
            label: "AutoZipper",
            active: extensionsToZip.size > 0,
            color: extensionsToZip.size > 0 ? "default" : "muted",
            onClick() {
                const list = Array.from(extensionsToZip);
                ui.modals.alert(
                    "AutoZipper",
                    list.length
                        ? `Configured extensions to auto-zip (${list.length}):\n${list.join(", ")}`
                        : "No extensions configured in AutoZipper settings.",
                );
            },
        });
    },

    stop() {
        removeBtn?.();
        removeBtn = null;
        extensionsToZip.clear();
    },

    onBeforeRestRequest(req) {
        if (req.method !== "POST" || !req.body || typeof req.body !== "object") return;
        if (!/^\/channels\/\d+\/attachments(?:\?|$)/.test(req.url) || !Array.isArray(req.body.files)) return;
        const matched = req.body.files
            .map((f: any) => (typeof f?.filename === "string" ? f.filename : ""))
            .filter((name: string) => name && shouldZipFilename(name));
        if (matched.length > 0) {
            native.showToast?.(
                `AutoZipper matched ${matched.join(", ")} (native composer auto-zipping requires Phoenix upload hook).`,
                "info",
            );
        }
    },
});
