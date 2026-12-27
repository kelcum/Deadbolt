import { MessageStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import definePlugin from "@utils/types";

type Attachment = { id: string; filename: string; url: string; size: number; };

let modal: Equicord.CustomModalHandle | undefined;
let timer: ReturnType<typeof setInterval> | undefined;

function close() {
    if (timer !== undefined) clearInterval(timer);
    timer = undefined;
    modal?.close();
    modal = undefined;
}

function attachments(channelId?: string, messageId?: string): Attachment[] {
    const message = channelId && messageId ? MessageStore.getMessage(channelId, messageId) : undefined;
    return message?.attachments ?? [];
}

function open(files?: Attachment[]) {
    close();
    let status = "";

    function body(): Equicord.UiNode {
        const jobs = equicord.native.listDownloads?.() ?? [];
        const active = jobs.some(job => job.status === "choosing" || job.status === "downloading");
        const children: Equicord.UiNode[] = [
            { type: "text", text: "Save attachments to a chosen new file, with progress and cancellation. Downloads are limited to one active file and 1 GiB per file." },
        ];
        for (const file of files ?? []) children.push({
            type: "row", justify: "between", align: "center", gap: 8,
            children: [
                { type: "text", text: file.filename.startsWith("SPOILER_") ? "Spoiler attachment" : file.filename },
                { type: "button", id: `save-${file.id}`, label: "Save / retry", action: `save:${file.id}`, size: "small", disabled: active },
            ],
        });
        for (const job of jobs) {
            const running = job.status === "choosing" || job.status === "downloading";
            children.push(
                { type: "text", text: job.name, weight: 600 },
                { type: "text", text: `${job.status} · ${Math.round(job.received / 1024)} / ${Math.round(job.total / 1024)} KiB`, size: 12, color: "muted" },
            );
            if (job.error) children.push({ type: "text", text: job.error, size: 12, color: "muted" });
            if (running) children.push({ type: "row", children: [{ type: "button", id: `cancel-${job.id}`, label: "Cancel", action: `cancel:${job.id}`, size: "small", variant: "secondary" }] });
        }
        children.push({ type: "text", size: 12, color: "muted", text: status || (!equicord.native.startDownload ? "Downloads are unavailable." : files ? "Choose a file to save." : "Right-click a message with attachments to start a download.") });
        return { type: "stack", gap: 8, children };
    }

    let last = body();
    modal = openModal({
        title: "Download manager",
        size: "md",
        body: last,
        onAction(action) {
            const [kind, id] = action.split(":");
            if (kind === "cancel") equicord.native.cancelDownload?.(Number(id));
            const file = kind === "save" ? files?.find(file => file.id === id) : undefined;
            if (file) {
                try {
                    equicord.native.startDownload?.(file.url, file.filename, file.size);
                    status = "Choose a save location. Existing files will not be overwritten.";
                } catch (e) {
                    status = e instanceof Error ? e.message : "Could not start download.";
                }
            }
            modal?.update({ body: last = body() });
        },
        onClose() {
            if (timer !== undefined) clearInterval(timer);
            timer = undefined;
            modal = undefined;
        },
    });
    timer = setInterval(() => {
        const next = body();
        if (JSON.stringify(next) !== JSON.stringify(last)) modal?.update({ body: last = next });
    }, 750);
}

definePlugin({
    name: "DownloadManager",
    description: "Save selected Discord attachments with a native save dialog, progress, and cancellation.",
    authors: [DeadboltDevs.Zot],
    tags: ["Media", "Utility"],
    contextMenus: {
        message(children, { channelId, messageId }) {
            const files = attachments(channelId, messageId);
            if (files.length) children.push([{ id: "db-download-manager", label: "Manage attachment downloads", onClick: () => open(files) }]);
        },
    },
    toolboxActions: { "Download manager": () => open() },
    settingsAboutComponent: () => ({ type: "button", id: "download-manager-open", label: "Open download manager", action: "open" }),
    onAboutAction: () => open(),

    stop() {
        close();
        equicord.native.cancelDownload?.();
    },
});
