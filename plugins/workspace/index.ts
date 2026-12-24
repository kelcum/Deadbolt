import { generateId } from "@api/Commands";
import * as DataStore from "@api/DataStore";
import { migratePluginSettings } from "@api/Settings";
import { UserStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { openChannel } from "@utils/native";
import definePlugin from "@utils/types";

const TABS = {
    notes: ["Notes", "QuickNotes"],
    tasks: ["Tasks", "PersonalChecklist"],
    templates: ["Templates", "MessageTemplates"],
    pins: ["Bookmarks", "PersonalPins"],
    workspaces: ["Workspaces", "WorkspaceProfiles"],
    reminders: ["Reminders", "MessageReminders"],
    attachments: ["Attachments", "AttachmentOrganizer"],
} as const;

type Tab = keyof typeof TABS;
type Snapshot = Record<Tab, Record<string, any>[]>;

const ICON = "icons/Folder.svg";
const LINK = /^https:\/\/discord\.com\/channels\/(@me|\d{17,20})\/(\d{17,20})(?:\/(\d{17,20}))?\/?$/;

let modal: Equicord.CustomModalHandle | undefined;
let modalUser: string | undefined;

const button = (id: string, label: string, action: string, disabled = false): Equicord.UiNode => ({ type: "button", id, label, action, disabled, size: "small", variant: "secondary" });
const input = (id: string, value: string, placeholder: string, multiline = false): Equicord.UiNode => ({ type: "input", id, value, placeholder, multiline, action: id });
const muted = (text: string): Equicord.UiNode => ({ type: "text", text, size: 12, color: "muted" });
const clip = (text: string) => text.length > 160 ? text.slice(0, 160) + "…" : text;

function openWorkspace() {
    const userId = UserStore.getCurrentUser()?.id;
    modalUser = userId;
    if (!userId) {
        modal = openModal({ title: "Workspace", body: muted("Sign in to use your workspace."), footer: [{ label: "Close", action: "close", variant: "primary" }], onAction: () => modal?.close() });
        return;
    }

    const key = (tab: Tab) => `zot:${TABS[tab][1]}:${userId}`;
    const owns = () => UserStore.getCurrentUser()?.id === userId;
    const fields: Record<string, string> = { search: "", "note-name": "", "note-text": "", task: "", reminder: "", minutes: "15" };
    let data: Snapshot | undefined;
    let tab: Tab = "notes";
    let status = "";
    let busy = false;
    let editing = false;

    const item = (title: string, detail: string, buttons: Equicord.UiNode[]): Equicord.UiNode => ({
        type: "card",
        children: [{
            type: "row",
            gap: 8,
            align: "center",
            children: [
                { type: "stack", gap: 4, flexGrow: 1, children: [{ type: "text", text: title, size: 14, weight: 600 }, ...detail ? [muted(detail)] : []] },
                ...buttons,
            ],
        }],
    });

    const rows = (): Equicord.UiNode[] => {
        if (!data) return [muted("Loading…")];
        if (!data[tab].length) return [muted("No saved items.")];
        const query = fields.search.trim().toLowerCase();
        const matches = (...values: string[]) => values.some(value => value.toLowerCase().includes(query));
        return data[tab].flatMap((e, i): Equicord.UiNode[] => {
            switch (tab) {
                case "notes":
                    return matches(e.name, e.text) ? [item(e.name, clip(e.text), [button(`a${i}`, "Edit", `edit:${i}`), button(`b${i}`, "Copy", `copy:${i}`)])] : [];
                case "tasks":
                    return matches(e.text) ? [{ type: "checkbox", label: e.text, value: e.done, action: `toggle:${e.id}` }] : [];
                case "templates":
                    return matches(e.name, e.text) ? [item(e.name, clip(e.text), [button(`a${i}`, "Copy", `copy:${i}`)])] : [];
                case "pins":
                    return matches(e.folder, e.link) ? [item(e.folder || "Bookmark", e.link, [button(`a${i}`, "Open", `open:${i}`)])] : [];
                case "workspaces":
                    return matches(e.name, e.link) ? [item(e.name, "", [button(`a${i}`, "Open", `open:${i}`)])] : [];
                case "attachments":
                    return matches(...e.names, e.link) ? [item(clip(e.names.join(", ")), `${e.names.length} attachment(s)`, [button(`a${i}`, "Open", `open:${i}`)])] : [];
                case "reminders":
                    return matches(e.text) ? [{
                        type: "card",
                        children: [
                            { type: "text", text: e.text, size: 14, weight: 600 },
                            { type: "markdown", text: `<t:${Math.floor(e.due / 1000)}:f> · ${e.notified ? "Notified" : "Pending"}`, size: 12, color: "muted" },
                        ],
                    }] : [];
            }
        });
    };

    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 12,
        children: [
            { type: "select", id: "section", value: tab, action: "section", options: Object.entries(TABS).map(([value, [label]]) => ({ value, label: data ? `${label} (${data[value as Tab].length})` : label })) },
            input("search", fields.search, "Search"),
            ...tab !== "notes" ? [] : !editing ? [button("new", "New note", "new")] : [
                input("note-name", fields["note-name"], "Title"),
                input("note-text", fields["note-text"], "Write a note…", true),
                { type: "row" as const, gap: 8, children: [button("save", "Save", "save", busy), button("cancel", "Cancel", "cancel", busy)] },
            ],
            ...tab === "tasks" ? [input("task", fields.task, "New task"), button("add-task", "Add", "add-task", busy)] : [],
            ...tab === "reminders" ? [
                input("reminder", fields.reminder, "Remind me to…"),
                { type: "row" as const, gap: 8, align: "center" as const, children: [input("minutes", fields.minutes, "Minutes until reminder"), muted("minutes"), button("add-reminder", "Add", "add-reminder", busy)] },
            ] : [],
            { type: "scroll", id: "items", gap: 6, maxHeight: 340, children: rows() },
            ...status ? [muted(status)] : [],
        ],
    });

    const render = () => handle.update({ body: body() });
    const say = (text: string) => {
        status = text;
        render();
    };

    async function load() {
        try {
            const tabs = Object.keys(TABS) as Tab[];
            const stored = await DataStore.getMany<Record<string, any>[]>(tabs.map(key));
            if (!owns()) return;
            data = Object.fromEntries(tabs.map((name, i) => [name, stored[i] ?? []])) as Snapshot;
        } catch {
            status = "Could not read local workspace data.";
        }
        render();
    }

    async function mutate(name: Tab, limit: string, change: (old: Record<string, any>[]) => Record<string, any>[] | undefined, success: string, done?: () => void) {
        if (!owns() || busy) return;
        busy = true;
        status = "";
        render();
        let full = false;
        try {
            await DataStore.update<Record<string, any>[]>(key(name), old => {
                const next = change(old ?? []);
                full = !next;
                return next ?? old ?? [];
            });
            status = full ? limit : success;
            if (!full) done?.();
            await load();
        } catch {
            status = "Could not save the change.";
        }
        busy = false;
        render();
    }

    function act(action: string, value = "") {
        if (action in fields) {
            fields[action] = value;
            return owns() ? render() : void handle.close();
        }
        if (action === "close") return void handle.close();
        if (!owns()) return void handle.close();
        const [verb, arg] = action.split(":");
        const entry = data?.[tab][Number(arg)];
        if (action === "section") {
            tab = value as Tab;
            fields.search = "";
            editing = false;
            say("");
        } else if (verb === "refresh") void load();
        else if (verb === "new" || verb === "edit") {
            fields["note-name"] = entry?.name ?? "";
            fields["note-text"] = entry?.text ?? "";
            editing = true;
            render();
        } else if (verb === "cancel") {
            editing = false;
            render();
        } else if (verb === "copy" && entry) say(copyToClipboard?.(entry.text) ? "Copied." : "Clipboard access failed.");
        else if (verb === "open" && entry) {
            const match = LINK.exec(entry.link);
            if (!match) return say("This saved link is invalid.");
            if (openChannel?.(match[2], match[1] === "@me" ? null : match[1], match[3])) handle.close();
            else say("Could not open the channel.");
        } else if (verb === "toggle") {
            void mutate("tasks", "", old => old.map(t => t.id === arg ? { ...t, done: !t.done } : t), "Task updated.");
        } else if (verb === "save") {
            const name = fields["note-name"].trim();
            const text = fields["note-text"];
            if (!/^[a-zA-Z0-9 _-]{1,32}$/.test(name) || !text.trim() || text.length > 1500) return say("Use a valid name of 1 to 32 characters and 1 to 1500 characters of text.");
            void mutate("notes", "Could not save the change.", old => old.length >= 40 && !old.some(e => e.name === name) ? undefined : [...old.filter(e => e.name !== name), { name, text }], "Note saved.", () => editing = false);
        } else if (verb === "add-task") {
            const text = fields.task.trim();
            if (!text) return;
            if (text.length > 150) return say("Enter a task of 1 to 150 characters.");
            void mutate("tasks", "Could not save the change.", old => old.length >= 100 ? undefined : [...old, { id: generateId().slice(-12), text, done: false }], "Task added.", () => fields.task = "");
        } else if (verb === "add-reminder") {
            const text = fields.reminder.trim();
            const delay = Number(fields.minutes);
            if (!text || text.length > 200 || !Number.isInteger(delay) || delay < 1 || delay > 525600) return say("Enter reminder text and a valid number of minutes.");
            void mutate("reminders", "Could not save the change.", old => old.length >= 50 ? undefined : [...old, { id: generateId().slice(-12), text, due: Date.now() + delay * 60_000, notified: false }], "Reminder saved. Enable MessageReminders to receive alerts.", () => fields.reminder = "");
        }
    }

    const handle = openModal({
        title: "Workspace",
        size: "md",
        body: body(),
        footer: [
            { label: "Refresh", action: "refresh", variant: "secondary" },
            { label: "Close", action: "close", variant: "primary" },
        ],
        onAction: act,
    });
    modal = handle;
    void load();
}

migratePluginSettings("Workspace", "ZotWorkspace");

definePlugin({
    name: "Workspace",
    description: "Manage notes, tasks, templates, bookmarks and reminders.",
    authors: [DeadboltDevs.Zot],
    tags: ["Organisation", "Utility"],
    headerBarButton: {
        icon: ICON,
        render: () => ({ icon: ICON, tooltip: "Workspace", onClick: openWorkspace }),
    },
    gateway: {
        READY({ user }: { user: { id: string; }; }) {
            if (user.id !== modalUser) modal?.close();
        },
    },
    stop() {
        modal?.close();
        modal = undefined;
    },
});
