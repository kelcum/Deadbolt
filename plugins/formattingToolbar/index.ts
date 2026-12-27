import { addChatBarButton, removeChatBarButton } from "@api/ChatButtons";
import { SelectedChannelStore, UserStore } from "@api/Stores";
import { copyToClipboard } from "@utils/clipboard";
import { DeadboltDevs } from "@utils/constants";
import { insertTextIntoChatInputBox } from "@utils/discord";
import { openModal } from "@utils/modal";
import definePlugin from "@utils/types";

const TITLE = "Formatting toolbar";
const BUTTON_ID = "formatting-toolbar";
const LIMIT = 20_000;
const KINDS = ["bold", "italic", "underline", "strike", "spoiler", "quote", "list", "code"];
const MARKS: Record<string, string> = { bold: "**", italic: "*", underline: "__", strike: "~~", spoiler: "||" };

let modal: Equicord.CustomModalHandle | undefined;

function format(text: string, kind: string) {
    if (kind === "quote") return text.split("\n").map(line => `> ${line}`).join("\n");
    if (kind === "list") return text.split("\n").map(line => `- ${line}`).join("\n");
    if (kind === "code") {
        const fence = "`".repeat(Math.max(3, ...Array.from(text.matchAll(/`+/g), match => match[0].length + 1)));
        return `${fence}\n${text}\n${fence}`;
    }
    return `${MARKS[kind]}${text}${MARKS[kind]}`;
}

function open() {
    const user = UserStore.getCurrentUser()?.id;
    const channel = SelectedChannelStore.getChannelId();
    let text = "";
    let status = "";

    const view = () => ({
        body: {
            type: "stack",
            gap: 8,
            children: [
                { type: "text", text: "Write your text and choose formatting. Insert adds the formatted draft without sending it.", size: 14 },
                { type: "row", gap: 4, wrap: true, children: KINDS.map((kind): Equicord.UiNode => ({ type: "button", id: kind, label: kind, variant: "secondary", size: "small", action: kind })) },
                { type: "input", id: "text", value: text, placeholder: "Write or paste text here", multiline: true, action: "text" },
                { type: "text", text: `${text.length.toLocaleString()} characters · Markdown source`, size: 12, color: "muted" },
                ...status ? [{ type: "text", text: status, size: 12, color: "muted" } satisfies Equicord.UiNode] : [],
            ],
        } satisfies Equicord.UiNode,
        footer: [
            { label: "Copy Markdown", variant: "secondary", action: "copy" },
            { label: "Insert into draft", variant: "primary", action: "insert" },
        ] satisfies Equicord.CustomModalFooterButton[],
    });

    modal?.close();
    modal = openModal({
        title: TITLE,
        size: "md",
        ...view(),
        onAction(action, value) {
            status = "";
            if (action === "text") {
                text = String(value ?? "").slice(0, LIMIT);
            } else if (UserStore.getCurrentUser()?.id !== user) {
                status = "Account changed. Reopen this panel.";
            } else if (!text) {
                status = "Write some text first.";
            } else if (action === "copy") {
                status = copyToClipboard?.(text) ? "Copied." : "Clipboard unavailable.";
            } else if (action === "insert") {
                if (channel && SelectedChannelStore.getChannelId() === channel) {
                    modal?.close();
                    insertTextIntoChatInputBox(text);
                    return;
                }
                status = "The channel changed. Reopen the editor.";
            } else if (KINDS.includes(action)) {
                const formatted = format(text, action);
                if (formatted.length > LIMIT) status = "The formatted draft exceeds 20,000 characters.";
                else text = formatted;
            }
            modal?.update(view());
        },
    });
}

definePlugin({
    name: "FormattingToolbar",
    description: "Format text with a visual toolbar and insert the Markdown into your draft.",
    tags: ["Chat", "Utility"],
    authors: [DeadboltDevs.Zot],
    toolboxActions: { [TITLE]: open },
    settingsAboutComponent: () => ({ type: "button", id: BUTTON_ID, label: "Open formatting toolbar", action: "open" }),
    onAboutAction: open,

    start() {
        addChatBarButton(BUTTON_ID, { chat: "main", icon: "icons/Pencil.svg", tooltip: TITLE, onClick: open });
    },

    stop() {
        removeChatBarButton(BUTTON_ID);
        modal?.close();
        modal = undefined;
    },
});
