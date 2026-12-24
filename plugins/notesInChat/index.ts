import { refreshMessageDecorations } from "@api/MessageDecorations";
import { RestAPI } from "@api/RestAPI";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

let notes: Record<string, string> = {};

async function loadNotes() {
    const { body } = await RestAPI.get<Record<string, string>>({ url: "/users/@me/notes" });
    notes = body;
    refreshMessageDecorations();
}

definePlugin({
    name: "NotesInChat",
    description: "Shows a note icon next to the name of anyone you have written a Discord note about. Hover it to read the note.",
    tags: ["Chat", "Friends"],
    authors: [DeadboltDevs.K3],
    gateway: {
        READY() {
            notes = {};
            return loadNotes();
        },
        USER_NOTE_UPDATE({ id, note }: { id: string; note: string; }) {
            notes[id] = note;
            refreshMessageDecorations(id);
        },
    },
    async start() {
        if (UserStore.getCurrentUser()) await loadNotes();
    },
    stop() {
        notes = {};
    },
    renderMessageDecoration({ message }) {
        const note = notes[message.author?.id];
        return note ? { type: "icon", icon: "icons/Pencil.svg", size: 16, tooltip: note } : null;
    },
});
