import { ApplicationCommandInputType } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import { downloadSettingsBackup, exportSettings, importSettings, uploadSettingsBackup } from "@api/SettingsSync/offline";
import { copyToClipboard } from "@utils/clipboard";
import { DeadboltDevs } from "@utils/constants";
import { confirmAction, openModal } from "@utils/modal";
import { getDebugInfo, relaunch, showToast } from "@utils/native";
import { formatDateTime, fromNow } from "@utils/text";
import definePlugin, { OptionType } from "@utils/types";

const BACKUPS_KEY = "DeadboltDoctor_backups";
const DAY = 86_400_000;

interface Backup {
    at: number;
    data: string;
}

const settings = definePluginSettings({
    autoBackup: {
        type: OptionType.BOOLEAN,
        description: "Save a backup of your settings and QuickCSS once a day, only when something changed.",
        default: true,
    },
    keepBackups: {
        type: OptionType.SLIDER,
        description: "How many automatic backups to keep.",
        markers: [3, 7, 14, 30],
        default: 7,
        disabled: (): boolean => !settings.store.autoBackup,
    },
});

let timer: ReturnType<typeof setInterval> | undefined;

const getBackups = async () => (await DataStore.get<Backup[]>(BACKUPS_KEY)) ?? [];

async function backUp() {
    const backups = await getBackups();
    const data = await exportSettings({ syncDataStore: false, minify: true });
    if (data === backups[0]?.data) return false;
    await DataStore.set(BACKUPS_KEY, [{ at: Date.now(), data }, ...backups].slice(0, settings.store.keepBackups));
    return true;
}

async function daily() {
    if (settings.store.autoBackup && Date.now() - ((await getBackups())[0]?.at ?? 0) >= DAY) await backUp();
}

function restore({ at, data }: Backup) {
    confirmAction({
        title: "Restore this backup?",
        body: `Your settings and QuickCSS go back to how they were on ${formatDateTime(at)}, and Discord restarts.`,
        confirmText: "Restore",
        onConfirm() {
            importSettings(data).then(() => relaunch?.(), () => showToast?.("Couldn't restore that backup.", "critical"));
        },
    });
}

async function openDoctor() {
    const info = getDebugInfo?.();
    let backups = await getBackups();

    const row = (title: string, detail: string): Equicord.UiNode => ({
        type: "stack",
        gap: 4,
        children: [{ type: "text", text: title, weight: 600 }, { type: "text", text: detail, size: 14, color: "muted" }],
    });
    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 16,
        children: [
            row("Deadbolt is running", info ? `Version ${info.equicordVersion}, build ${info.gitHash.slice(0, 9)}` : "Its version isn't available."),
            ...(info ? [row("Plugins", `${info.enabledCount} of ${info.totalPlugins} on, ${info.userplugins.length} of them your own`)] : []),
            row("Backups", backups.length ? `The newest one is from ${fromNow(backups[0].at)}.` : "No backups yet."),
            {
                type: "row",
                gap: 8,
                wrap: true,
                children: [
                    { type: "button", id: "doctor-backup", label: "Back up now", action: "backup", variant: "secondary" },
                    { type: "button", id: "doctor-export", label: "Export", action: "export", variant: "secondary" },
                    { type: "button", id: "doctor-import", label: "Restore from file", action: "import", variant: "secondary" },
                ],
            },
            {
                type: "scroll",
                maxHeight: 220,
                gap: 8,
                children: backups.map(({ at }) => ({
                    type: "row",
                    gap: 12,
                    align: "center",
                    children: [
                        { type: "text", text: formatDateTime(at), flexGrow: 1 },
                        { type: "button", id: `doctor-restore-${at}`, label: "Restore", action: `restore:${at}` },
                    ],
                })),
            },
        ],
    });
    const modal = openModal({
        title: "Deadbolt Doctor",
        size: "md",
        body: body(),
        footer: [
            { label: "Copy report", action: "copy", variant: "secondary" },
            { label: "Restart Discord", action: "restart", variant: "secondary" },
            { label: "Close", action: "close", variant: "primary" },
        ],
        async onAction(action) {
            if (action === "export") await downloadSettingsBackup();
            else if (action === "import") await uploadSettingsBackup();
            else if (action === "backup") {
                showToast?.(await backUp() ? "Backup saved." : "Nothing changed since the last backup.", "success");
                backups = await getBackups();
                modal.update({ body: body() });
            } else if (action === "copy") {
                copyToClipboard?.(info?.summary ?? "");
                showToast?.("Copied.", "success");
            } else if (action === "restart") relaunch?.();
            else {
                modal.close();
                const backup = backups.find(({ at }) => action === `restore:${at}`);
                if (backup) restore(backup);
            }
        },
    });
}

definePlugin({
    name: "DeadboltDoctor",
    description: "Type /deadbolt to check on Deadbolt, and restore one of the daily backups of your settings in one click.",
    tags: ["Utility"],
    authors: [DeadboltDevs.K3],
    enabledByDefault: true,
    settings,

    toolboxActions: {
        "Deadbolt Doctor": () => { openDoctor(); },
    },

    commands: [{
        name: "deadbolt",
        description: "Check on Deadbolt and restore a backup.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        async execute() {
            await openDoctor();
        },
    }],

    async start() {
        timer = setInterval(daily, DAY / 24);
        await daily();
    },

    stop() {
        clearInterval(timer);
    },
});
