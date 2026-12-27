import { Settings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { relaunch } from "@utils/native";
import definePlugin from "@utils/types";

let modal: Equicord.CustomModalHandle | undefined;

function panel(message: string, restored: boolean): Equicord.UiNode {
    const status = equicord.native.rollbackStatus?.();
    const backup = status?.backup;
    return {
        type: "stack",
        gap: 12,
        children: [
            { type: "text", text: "One previous Deadbolt build, with integrity checks. Your settings and saved data are not changed.", color: "muted" },
            { type: "text", text: backup ? `Checkpoint: ${new Date(backup.created).toLocaleString()} · ${(backup.bytes / 1048576).toFixed(1)} MiB` : "No valid build checkpoint." },
            { type: "button", id: "rollback-save", label: "Save current build checkpoint", size: "small", variant: "secondary", disabled: !status?.supported || restored, action: "save" },
            { type: "button", id: "rollback-restore", label: "Restore previous build", size: "small", variant: "danger_secondary", disabled: !backup || restored, action: "restore" },
            ...restored ? [{ type: "button", id: "rollback-restart", label: "Restart Discord", size: "small", action: "restart" } as const] : [],
            ...message ? [{ type: "text", text: message, color: "muted", size: 12 } as const] : [],
        ],
    };
}

function attempt(operation: () => unknown, done: string, failed: string) {
    try {
        if (operation()) return open(done, done.startsWith("Previous"));
    } catch (error) {
        equicord.log.warn(error);
    }
    open(failed);
}

function open(message = "", restored = false) {
    modal = equicord.ui.modals.open({
        title: "Update rollback",
        body: panel(message, restored),
        onAction(action) {
            if (action === "restart") return relaunch?.();
            if (action === "save") return equicord.ui.modals.confirm({
                title: "Save build checkpoint",
                body: "Replace the previous build checkpoint with the current build? Only the Deadbolt file is saved. Settings and message data are unchanged.",
                confirmText: "Save checkpoint",
                onConfirm: () => attempt(() => equicord.native.rollbackSave?.(), "Checkpoint saved.", "Could not save checkpoint. Check free disk space."),
            });
            equicord.ui.modals.confirm({
                title: "Restore previous Deadbolt build",
                body: "Replace the Deadbolt file with the checkpoint? Restart Discord afterward. Settings and saved data are not rolled back. Automatic updates are turned off so the old build stays.",
                confirmText: "Restore build",
                onConfirm: () => attempt(() => {
                    const ok = equicord.native.rollbackRestore?.();
                    if (ok) Settings.autoUpdate = false;
                    return ok;
                }, "Previous build restored. Restart Discord.", "Could not restore the build. The checkpoint was preserved."),
            });
        },
    });
}

definePlugin({
    name: "UpdateRollback",
    description: "Keep and restore one previous Deadbolt build without resetting settings.",
    authors: [DeadboltDevs.Zot],
    tags: ["Utility"],

    toolboxActions: { "Update rollback": () => open() },
    settingsAboutComponent: () => ({ type: "button", id: "rollback-open", label: "Open build rollback", size: "small", action: "open" }),
    onAboutAction: () => open(),

    stop() {
        modal?.close();
    },
});
