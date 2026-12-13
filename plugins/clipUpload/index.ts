import { DISCORD_EPOCH } from "../shared/snowflake";

const { definePlugin, ui, RestAPI, native } = equicord;

let removeMenu: (() => void) | null = null;
let active = false;

function createNonce(): string {
    return ((BigInt(Date.now()) - DISCORD_EPOCH) << 22n).toString();
}

function getClipTitleFromUrl(rawUrl: string): string {
    try {
        const parsed = new URL(rawUrl);
        const segment = decodeURIComponent(parsed.pathname.split("/").pop() || "clip");
        const dot = segment.lastIndexOf(".");
        return dot > 0 ? segment.slice(0, dot) : segment;
    } catch {
        return "clip";
    }
}

function getErrorMessage(error: unknown): string {
    if (error instanceof Error && error.message) return error.message;
    if (typeof error === "string" && error) return error;
    if (error && typeof error === "object") {
        const obj = error as { body?: { message?: unknown; }; text?: unknown; message?: unknown; };
        if (typeof obj.body?.message === "string" && obj.body.message) return obj.body.message;
        if (typeof obj.message === "string" && obj.message) return obj.message;
        if (typeof obj.text === "string" && obj.text) return obj.text;
    }
    return "Failed to upload clip.";
}

definePlugin({
    name: "ClipUpload",
    description: "Adds a button to upload a local video file as a Discord clip.",
    tags: ["Media", "Utility"],
    authors: [
        { name: "qdnx", id: "1374803023506702508" },
        { name: "BachLe2000", id: "624091967625625610" },
        { name: "pandaptable", id: "97153209843335168" },
        { name: "zeyno36", id: "1325431712406179962" },
        { name: "jahsohsani", id: "806442568564604968" },
    ],

    start() {
        active = true;
        removeMenu = ui.contextMenus.add("channel-attach", {
            icon: "icons/CloudUpload.svg",
            id: "vc-upload-clip-file",
            label: "Upload Clip File",
            onClick(event) {
                const { channelId } = event;
                if (!channelId) {
                    native.showToast?.("Open a channel before uploading a clip.", "warning");
                    return;
                }
                const clip = (native.readClipboard?.() ?? "").trim();
                if (!/^https?:\/\/[^\s?]+\.(?:mp4|m4v|webm|mov)(?:\?\S*)?$/i.test(clip)) {
                    ui.modals.alert(
                        "Upload Clip File",
                        "Local binary MP4/M4V clip stamping requires native file-picker & binary upload support in Phoenix.\n\nCopy a direct video/clip URL (https://...mp4, .m4v, .webm, or .mov) to your clipboard, then click \"Upload Clip File\" again to share it in this channel.",
                    );
                    return;
                }
                const title = getClipTitleFromUrl(clip);
                ui.modals.confirm({
                    title: "Upload Clip File",
                    body: `Send clip "${title}" to <#${channelId}>?\n\n${clip}`,
                    confirmText: "Upload",
                    onConfirm() {
                        if (!active) return;
                        void RestAPI.post({
                            url: `/channels/${channelId}/messages`,
                            body: {
                                content: clip,
                                nonce: createNonce(),
                                channel_id: channelId,
                                sticker_ids: [],
                                type: 0,
                            },
                        })
                            .then(() => {
                                if (!active) return;
                                native.showToast?.("Clip uploaded.", "success");
                            })
                            .catch((err: unknown) => {
                                if (!active) return;
                                native.showToast?.(getErrorMessage(err), "danger");
                            });
                    },
                });
            },
        });
    },

    stop() {
        active = false;
        removeMenu?.();
        removeMenu = null;
    },
});
