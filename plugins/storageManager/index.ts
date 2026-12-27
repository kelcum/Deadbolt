import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

let modal: Equicord.CustomModalHandle | undefined;

const mb = (bytes: number) => `${(bytes / 1048576).toFixed(1)} MiB`;

function panel(inspect: boolean, status = ""): Equicord.UiNode {
    const report = inspect ? equicord.native.storageInspect?.() : undefined;
    return {
        type: "stack",
        gap: 10,
        children: [
            { type: "text", text: "Inspect Deadbolt's folders without opening your data. Only its temporary files can be cleared. Everything else is read only.", color: "muted" },
            {
                type: "row",
                gap: 8,
                children: [
                    { type: "button", id: "storage-inspect", label: "Inspect storage", size: "small", action: "inspect" },
                    { type: "button", id: "storage-clear", label: "Clear temporary files", size: "small", variant: "danger_secondary", action: "clear" },
                ],
            },
            ...report ? [
                { type: "text", text: `Temporary files: ${mb(report.temporaryBytes)}`, weight: 600 } as const,
                ...report.rows.map((row): Equicord.UiNode => ({ type: "row", justify: "between", children: [{ type: "text", text: row.name }, { type: "text", text: mb(row.bytes) }] })),
                { type: "text", text: report.partial ? "Scan limit reached, estimates are partial." : "All cache includes the theme and emoji caches.", color: "muted", size: 12 } as const,
            ] : [],
            ...status ? [{ type: "text", text: status, color: "muted" } as const] : [],
        ],
    };
}

function open(inspect = false, status = "") {
    modal = equicord.ui.modals.open({
        title: "Storage manager",
        body: panel(inspect, status),
        onAction(action) {
            if (action === "inspect") return modal?.update({ body: panel(true) });
            equicord.ui.modals.confirm({
                title: "Clear temporary files",
                body: "Delete notification pictures, leftover video files and lookup caches? Settings, themes, QuickCSS, plugins and account data stay. Discord may start slower once.",
                confirmText: "Clear files",
                onConfirm() {
                    const removed = equicord.native.storageClear?.();
                    open(true, removed === undefined ? "Cache cleanup failed." : `Temporary files cleared: ${removed}.`);
                },
            });
        },
    });
}

definePlugin({
    name: "StorageManager",
    description: "Inspect local cache usage and clear only temporary files with confirmation.",
    authors: [DeadboltDevs.Zot],
    tags: ["Utility"],

    toolboxActions: { "Storage manager": () => open() },
    settingsAboutComponent: () => ({ type: "button", id: "storage-open", label: "Open storage manager", size: "small", action: "open" }),
    onAboutAction: () => open(),

    stop() {
        modal?.close();
    },
});
