import { addChatBarButton } from "@api/ChatButtons";
import { draftUploads } from "@api/Files";
import { SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

let panel: Equicord.CustomModalHandle | undefined;
let removeButton: (() => void) | undefined;

function safeFilename(value: string) {
    const clean = value.replace(/[\x00-\x1f\x7f<>:"/\\|?*]/g, "_").trim().slice(0, 180).replace(/[. ]+$/g, "");
    return !clean || /^(?:con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(clean) ? `file-${clean.slice(0, 175).replace(/[. ]+$/g, "") || "attachment"}` : clean;
}

function open() {
    const channelId = SelectedChannelStore.getChannelId();
    if (channelId) openQueue(channelId);
    else showToast?.("Open a channel first.");
}

function openQueue(channelId: string) {
    const account = UserStore.getCurrentUser()?.id;
    let uploads: Equicord.DraftUpload[] = [];
    let status = "";
    let busy = false;
    let editing = "";
    let name = "";
    let confirm = "";

    function item({ id, filename }: Equicord.DraftUpload, index: number): Equicord.UiNode {
        const rename: Equicord.UiNode[] = editing === id ? [{
            type: "row",
            gap: 8,
            children: [
                { type: "input", id: `upload-queue-name-${id}`, value: name, placeholder: "New filename", action: "name" },
                { type: "button", id: `upload-queue-save-${id}`, label: "Save", action: `save:${id}`, size: "small", disabled: busy },
                { type: "button", id: `upload-queue-cancel-${id}`, label: "Cancel", action: "cancel", size: "small", variant: "secondary" },
            ],
        }] : [];
        return {
            type: "stack",
            gap: 8,
            children: [
                { type: "text", text: `${index + 1}. ${filename}`, size: 14, weight: 600 },
                ...rename,
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "button", id: `upload-queue-up-${id}`, label: "Up", action: `up:${id}`, size: "small", variant: "secondary", disabled: busy || index === 0 },
                        { type: "button", id: `upload-queue-down-${id}`, label: "Down", action: `down:${id}`, size: "small", variant: "secondary", disabled: busy || index === uploads.length - 1 },
                        { type: "button", id: `upload-queue-rename-${id}`, label: "Rename", action: `rename:${id}`, size: "small", variant: "secondary", disabled: busy },
                        { type: "button", id: `upload-queue-remove-${id}`, label: confirm === id ? "Confirm remove" : "Remove", action: `remove:${id}`, size: "small", variant: "danger_secondary", disabled: busy },
                    ],
                },
            ],
        };
    }

    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 10,
        children: [
            { type: "text", text: "Reorder, rename or remove attachments in the current unsent draft. Sending is always manual.", size: 14 },
            { type: "scroll", id: "upload-queue-list", maxHeight: 360, gap: 12, children: uploads.map(item) },
            { type: "text", text: status || (uploads.length ? `${uploads.length} pending attachments` : "No attachments in this draft."), size: 12, color: "muted" },
        ],
    });

    const redraw = () => modal.update({ body: body() });

    async function refresh() {
        try {
            uploads = await draftUploads.list(channelId);
        } catch (error) {
            uploads = [];
            status = error instanceof Error ? error.message : String(error);
        }
        if (panel === modal) redraw();
    }

    async function mutate(change: () => Promise<boolean>) {
        if (busy) return;
        if (SelectedChannelStore.getChannelId() !== channelId || UserStore.getCurrentUser()?.id !== account) {
            status = "Channel changed. Reopen the queue.";
            redraw();
            return;
        }
        busy = true;
        redraw();
        try {
            await change();
            status = "Draft attachments updated.";
        } catch {
            status = "Could not update the draft. Use Discord's attachment controls.";
        }
        busy = false;
        await refresh();
    }

    const modal = openModal({
        title: "Upload queue",
        size: "md",
        body: body(),
        onAction(action, value) {
            if (action === "name") {
                name = (value ?? "").slice(0, 180);
                return;
            }
            const [kind, id] = action.split(":");
            const index = uploads.findIndex(upload => upload.id === id);
            if (kind !== "remove") confirm = "";
            if (kind === "cancel") editing = "";
            else if (index === -1) return;
            else if (kind === "up" || kind === "down") return void mutate(() => draftUploads.move(channelId, id, index + (kind === "up" ? -1 : 1)));
            else if (kind === "rename") {
                editing = id;
                name = uploads[index].filename;
            } else if (kind === "save") {
                if (!name.trim()) return;
                editing = "";
                return void mutate(() => draftUploads.edit(channelId, id, { filename: safeFilename(name) }));
            } else if (kind === "remove") {
                if (confirm === id) {
                    confirm = "";
                    return void mutate(() => draftUploads.remove(channelId, id));
                }
                confirm = id;
            }
            redraw();
        },
        onClose() {
            if (panel === modal) panel = undefined;
        },
    });
    panel = modal;
    void refresh();
}

definePlugin({
    name: "UploadQueue",
    description: "Manage the current draft's pending attachments, including reorder, rename and remove.",
    authors: [DeadboltDevs.Zot],
    tags: ["Media", "Utility"],
    toolboxActions: { "Upload queue": open },
    start() {
        removeButton = addChatBarButton("upload-queue", { chat: "main", icon: "icons/ClipboardList.svg", tooltip: "Upload queue", onClick: open });
    },
    stop() {
        removeButton?.();
        removeButton = undefined;
        panel?.close();
        panel = undefined;
    },
    settingsAboutComponent: () => ({ type: "button", id: "upload-queue-open", label: "Open upload queue", action: "open" }),
    onAboutAction: open,
});
