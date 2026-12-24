import { addChatBarButton } from "@api/ChatButtons";
import * as DataStore from "@api/DataStore";
import { SelectedChannelStore, UserStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { DeadboltDevs } from "@utils/constants";
import { insertTextIntoChatInputBox } from "@utils/discord";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

interface Template {
    name: string;
    text: string;
}

const MAX_TEMPLATES = 40;

let removeButton: (() => void) | undefined;

async function openPicker() {
    const userId = UserStore.getCurrentUser()?.id;
    if (!userId) return;
    const channelId = SelectedChannelStore.getChannelId();
    const key = `zot:MessageTemplates:${userId}`;
    let entries = (await DataStore.get<Template[]>(key)) ?? [];
    let query = "";
    let editing: Template | undefined;

    const list = (): Equicord.UiNode[] => {
        const wanted = query.toLowerCase();
        const matches = entries.filter(e => e.name.toLowerCase().includes(wanted) || e.text.toLowerCase().includes(wanted));
        if (!matches.length) return [{ type: "text", text: entries.length ? "No matching templates." : "No templates yet. Create one to get started.", color: "muted" }];
        return matches.map(({ name, text }) => ({
            type: "row",
            gap: 8,
            align: "center",
            children: [
                {
                    type: "stack",
                    gap: 4,
                    flexGrow: 1,
                    children: [{ type: "text", text: name, weight: 600 }, { type: "text", text: text.length > 160 ? `${text.slice(0, 160)}…` : text, size: 14, color: "muted" }],
                },
                { type: "button", id: `template-insert-${name}`, label: "Insert", action: `insert:${name}` },
                { type: "button", id: `template-copy-${name}`, label: "Copy", action: `copy:${name}` },
                { type: "button", id: `template-edit-${name}`, label: "Edit", action: `edit:${name}` },
            ],
        }));
    };
    const body = (): Equicord.UiNode => ({
        type: "stack",
        gap: 12,
        children: editing
            ? [
                { type: "input", id: "template-name", value: editing.name, placeholder: "Title", action: "name" },
                { type: "input", id: "template-text", value: editing.text, placeholder: "Message to reuse", multiline: true, action: "text" },
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "button", id: "template-save", label: "Save", action: "save" },
                        { type: "button", id: "template-back", label: "Cancel", action: "back" },
                    ],
                },
            ]
            : [
                { type: "input", id: "template-search", value: query, placeholder: "Search", action: "search" },
                { type: "button", id: "template-new", label: "New template", action: "new" },
                { type: "scroll", maxHeight: 360, gap: 12, children: list() },
            ],
    });

    async function save({ name, text }: Template) {
        const title = name.trim();
        if (!/^[a-zA-Z0-9 _-]{1,32}$/.test(title) || !text.trim() || text.length > 1500) {
            showToast?.("Enter a title of 1 to 32 letters or numbers and a message of up to 1500 characters.", "critical");
            return;
        }
        const others = entries.filter(e => e.name !== title);
        if (others.length >= MAX_TEMPLATES) {
            showToast?.("Template limit reached.", "critical");
            return;
        }
        const next = [...others, { name: title, text }];
        try {
            await DataStore.set(key, next);
        } catch {
            showToast?.("Could not save template.", "critical");
            return;
        }
        entries = next;
        showToast?.("Saved.", "success");
        editing = undefined;
        query = "";
        modal.update({ body: body() });
    }

    const modal = openModal({
        title: "Message templates",
        size: "md",
        body: body(),
        footer: [{ label: "Close", action: "close", variant: "secondary" }],
        onAction(action, value) {
            if (UserStore.getCurrentUser()?.id !== userId || (action.startsWith("insert:") && SelectedChannelStore.getChannelId() !== channelId)) {
                showToast?.("Your account or channel changed. Reopen the picker.", "critical");
                modal.close();
                return;
            }
            const at = action.indexOf(":");
            const kind = at < 0 ? action : action.slice(0, at);
            const template = at < 0 ? undefined : entries.find(e => e.name === action.slice(at + 1));
            switch (kind) {
                case "name":
                case "text":
                    if (editing) editing[kind] = value ?? "";
                    break;
                case "save":
                    if (editing) save(editing);
                    return;
                case "copy":
                    if (template) copyToClipboard?.(template.text);
                    showToast?.("Copied.", "success");
                    return;
                case "close":
                    modal.close();
                    return;
                case "insert":
                    modal.close();
                    if (template) insertTextIntoChatInputBox(template.text);
                    return;
                case "search":
                    query = value ?? "";
                    break;
                case "new":
                    editing = { name: "", text: "" };
                    break;
                case "edit":
                    editing = template && { ...template };
                    break;
                case "back":
                    editing = undefined;
                    break;
            }
            modal.update({ body: body() });
        },
    });
}

definePlugin({
    name: "TemplatePicker",
    description: "Save and insert messages you use often.",
    authors: [DeadboltDevs.Zot],
    tags: ["Chat", "Utility"],

    start() {
        removeButton = addChatBarButton("template-picker", { chat: "main", icon: "icons/Paper.svg", tooltip: "Message templates", onClick: openPicker });
    },

    stop() {
        removeButton?.();
    },
});
