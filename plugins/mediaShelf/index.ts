import { addChatBarButton, removeChatBarButton } from "@api/ChatButtons";
import * as DataStore from "@api/DataStore";
import { pickFiles } from "@api/Files";
import { RestAPI } from "@api/RestAPI";
import { SelectedChannelStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

interface Entry { id: string; name: string; size: number; data?: string; }

const LIMIT = 48 * 1024 * 1024;

let shelfStore: ReturnType<typeof DataStore.createStore> | undefined;
const store = () => shelfStore ??= DataStore.createStore("DeadboltMediaShelf", "files");
const fileStore = (id: string) => DataStore.createStore("DeadboltMediaShelf", id);
let modal: Equicord.CustomModalHandle | undefined;

async function send(channelId: string, name: string, bytes: Uint8Array) {
    const userId = UserStore.getCurrentUser()?.id;
    const { body } = await RestAPI.post({
        url: `/channels/${channelId}/attachments`,
        body: { files: [{ filename: name, file_size: bytes.length, id: "0", is_clip: false }] },
    });
    const [{ upload_url, upload_filename }] = body.attachments;
    const uploaded = await fetch(upload_url, { method: "PUT", body: bytes });
    if (!uploaded.ok) throw new Error(`Upload failed with status ${uploaded.status}`);
    if (UserStore.getCurrentUser()?.id !== userId) throw new Error("Account changed");
    await RestAPI.post({
        url: `/channels/${channelId}/messages`,
        body: {
            content: "",
            attachments: [{ id: "0", filename: name, uploaded_filename: upload_filename }],
            nonce: equicord.commands.generateId(),
            enforce_nonce: true,
        },
    });
}

async function open() {
    const userId = UserStore.getCurrentUser()?.id;
    if (!userId) return;
    const key = `zot:MediaShelf:${userId}`;
    const channelId = SelectedChannelStore.getChannelId();
    let entries: Entry[] = [];
    let query = "";
    let busy = false;
    let status = "";
    let confirm = "";

    const body = (): Equicord.UiNode => {
        const used = entries.reduce((total, entry) => total + entry.size, 0);
        return {
            type: "stack",
            gap: 12,
            children: [
                { type: "text", text: "Keep frequently used local files here. Nothing is uploaded until you send a file yourself.", size: 14 },
                { type: "button", id: "shelf-add", label: "Add files", variant: "secondary", disabled: busy, action: "add" },
                { type: "input", id: "shelf-query", value: query, placeholder: "Find saved files", action: "query" },
                { type: "text", text: `${entries.length} files · ${(used / 1048576).toFixed(1)} of 48 MiB`, size: 12, color: "muted" },
                {
                    type: "scroll",
                    maxHeight: 300,
                    gap: 8,
                    children: entries.filter(entry => entry.name.toLowerCase().includes(query.toLowerCase())).map(entry => ({
                        type: "row",
                        gap: 8,
                        align: "center",
                        children: [
                            { type: "text", text: `${entry.name} (${Math.ceil(entry.size / 1024)} KiB)`, size: 14, flexGrow: 1 },
                            { type: "button", id: `shelf-send-${entry.id}`, label: confirm === `send:${entry.id}` ? "Confirm send" : "Send", size: "small", disabled: busy, action: `send:${entry.id}` },
                            { type: "button", id: `shelf-remove-${entry.id}`, label: confirm === `remove:${entry.id}` ? "Confirm remove" : "Remove", size: "small", variant: "danger_secondary", disabled: busy, action: `remove:${entry.id}` },
                        ],
                    })),
                },
                ...(busy || status ? [{ type: "text" as const, text: busy ? "Working…" : status, size: 12, color: "muted" }] : []),
            ],
        };
    };
    let handle: Equicord.CustomModalHandle | undefined;
    const draw = () => handle?.update({ body: body() });

    async function change(update: (old: Entry[]) => Entry[] | Promise<Entry[]>) {
        try {
            await DataStore.update<Entry[]>(key, old => update(old ?? []), store());
            entries = await DataStore.get<Entry[]>(key, store()) ?? [];
            status = "Shelf updated.";
        } catch (error) {
            status = error instanceof Error ? error.message : "Could not update shelf.";
        }
    }

    async function add() {
        let files;
        try {
            files = await pickFiles({ multiple: true });
        } catch {
            status = "Could not read those files. Pick at most 32 MiB at a time.";
            return;
        }
        if (!files?.length) return;
        const added = files.map(file => ({ id: equicord.commands.generateId(), name: file.name, size: file.bytes.length }));
        await change(async old => {
            const items = [...old, ...added];
            if (items.length > 40 || items.some(item => item.size > 12 * 1024 * 1024) || items.reduce((total, item) => total + item.size, 0) > LIMIT) {
                throw new Error("Shelf limit: 40 files, 12 MiB per file and 48 MiB total.");
            }
            for (const [i, { id }] of added.entries()) await DataStore.set("data", files[i].bytes.toBase64(), fileStore(id));
            return items;
        });
    }

    async function sendEntry(entry: Entry) {
        if (!channelId || SelectedChannelStore.getChannelId() !== channelId) {
            status = "Select an accessible channel and reopen the shelf.";
            return;
        }
        try {
            const data = entry.data ?? await DataStore.get<string>("data", fileStore(entry.id));
            if (!data) throw new Error("File is missing");
            await send(channelId, entry.name, Uint8Array.fromBase64(data));
            handle?.close();
            showToast?.("File sent.", "success");
        } catch {
            status = "Could not send the file. Check the chat before trying again.";
            showToast?.(status, "critical");
        }
    }

    modal?.close();
    busy = true;
    modal = handle = openModal({
        title: "Media shelf",
        size: "md",
        body: body(),
        async onAction(action, value) {
            if (action === "query") {
                query = value ?? "";
                return draw();
            }
            if (busy) return;
            if (UserStore.getCurrentUser()?.id !== userId) {
                status = "Account changed. Reopen the shelf.";
                return draw();
            }
            const [kind, id] = action.split(":");
            if (id && confirm !== action) {
                confirm = action;
                return draw();
            }
            confirm = "";
            busy = true;
            draw();
            const entry = entries.find(item => item.id === id);
            if (kind === "add") await add();
            else if (kind === "remove") {
                await change(old => old.filter(item => item.id !== id));
                if (!entries.some(item => item.id === id)) await DataStore.del("data", fileStore(id));
            }
            else if (entry) await sendEntry(entry);
            busy = false;
            draw();
        },
    });
    try {
        entries = await DataStore.get<Entry[]>(key, store()) ?? [];
    } catch {
        status = "Could not load shelf.";
    }
    busy = false;
    draw();
}

definePlugin({
    name: "MediaShelf",
    description: "Save frequently used local files and send them on demand.",
    authors: [DeadboltDevs.Zot],
    tags: ["Media", "Organisation"],
    toolboxActions: { "Media shelf": open },

    settingsAboutComponent: () => ({ type: "button", id: "shelf-open", label: "Open media shelf", action: "open" }),
    onAboutAction: open,

    start() {
        addChatBarButton("MediaShelf", { icon: "icons/Folder.svg", tooltip: "Media shelf", onClick: open });
    },

    stop() {
        removeChatBarButton("MediaShelf");
        modal?.close();
    },
});
