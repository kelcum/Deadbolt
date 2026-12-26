import { addKeyListener, type KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { RestAPI } from "@api/RestAPI";
import { definePluginSettings, Settings } from "@api/Settings";
import { ChannelStore, MessageStore, PermissionStore, RelationshipStore, SelectedChannelStore, UserStore } from "@api/Stores";
import { Devs, PermissionsBits } from "@utils/constants";
import { openModal } from "@utils/modal";
import { getDebugInfo, showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const MentionOptions = {
    DISABLED: 0,
    ENABLED: 1,
    NO_REPLY_MENTION_PLUGIN: 2,
} as const;

const settings = definePluginSettings({
    shouldMention: {
        type: OptionType.SELECT,
        description: "Ping reply by default",
        options: [
            { label: "Follow NoReplyMention plugin (if enabled)", value: MentionOptions.NO_REPLY_MENTION_PLUGIN, default: true },
            { label: "Enabled", value: MentionOptions.ENABLED },
            { label: "Disabled", value: MentionOptions.DISABLED },
        ],
    },
    ignoreBlockedAndIgnored: {
        type: OptionType.BOOLEAN,
        description: "Ignore messages by blocked/ignored users when navigating",
        default: true,
    },
});

const mac = getDebugInfo?.()?.os === "macos";
let modal: Equicord.CustomModalHandle | undefined;
let target: Record<string, any> | undefined;
let editing = false;
let busy = false;
let mention = false;
let draft = "";

function close() {
    const previous = modal;
    modal = undefined;
    target = undefined;
    draft = "";
    previous?.close();
}

function onKeyDown(event: KeyboardEvent) {
    if (busy || event.altKey || (mac ? !event.metaKey : !event.ctrlKey || event.metaKey)) return;
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    const channelId = SelectedChannelStore.getChannelId();
    const viewer = UserStore.getCurrentUser()?.id;
    if (!viewer || !channelId) return;
    const channel = ChannelStore.getChannel(channelId);
    if (!channel || (channel.guild_id && !PermissionStore.can(PermissionsBits.SEND_MESSAGES, channel))) return;
    const edit = event.shiftKey;
    const blocked = Settings.plugins.NoBlockedMessages;
    const ignoreBlocked = settings.store.ignoreBlockedAndIgnored || blocked?.enabled;
    const ignoreIgnored = settings.store.ignoreBlockedAndIgnored || blocked?.enabled && blocked.alsoHideIgnoredUsers;
    const messages = MessageStore.getMessages(channelId, 100).filter(message => {
        const author = message.author?.id;
        if (!author || !message.id || message.deleted || (message.flags & 64) || ![0, 19].includes(message.type)) return false;
        if (edit && (author !== viewer || !message.content)) return false;
        const rel = RelationshipStore.getRelationship(author);
        if (rel?.type === 2 && ignoreBlocked) return false;
        if (rel?.user_ignored && ignoreIgnored) return false;
        return true;
    });
    const index = editing === edit ? messages.findIndex(m => m.id === target?.id) : -1;
    const next = messages[index < 0 ? messages.length - 1 : index + (event.key === "ArrowUp" ? -1 : 1)];
    if (!next && !modal) return;
    event.preventDefault();
    if (!next) return close();

    if (editing !== edit) draft = "";
    editing = edit;
    target = next;
    if (edit) draft = next.content;
    mention = settings.store.shouldMention !== MentionOptions.DISABLED;
    if (settings.store.shouldMention === MentionOptions.NO_REPLY_MENTION_PLUGIN && Settings.plugins.NoReplyMention?.enabled) {
        const prefs = Settings.plugins.NoReplyMention;
        const users = String(prefs.userList ?? "").split(/[\s,]+/);
        const roles = String(prefs.roleList ?? "").split(/[\s,]+/);
        const listed = users.includes(next.author.id) || Boolean(next.member?.roles?.some((id: string) => roles.includes(id)));
        mention = (prefs.shouldPingListed ?? true) === listed;
    }
    const title = edit ? "Edit Message" : `Reply to ${next.author.global_name || next.author.username || next.author.id}`;
    const children: Equicord.UiNode[] = [];
    if (!edit) children.push({ type: "text", text: next.content?.slice(0, 240) || "Attachment", color: "muted" });
    children.push({ type: "input", id: edit ? `edit-${next.id}` : "reply", value: draft, multiline: true, action: "draft" });
    if (!edit && channel.guild_id && next.author.id !== viewer) {
        children.push({ type: "switch", id: `ping-${next.id}`, label: "Mention author", value: mention, action: "mention" });
    }
    const body: Equicord.UiNode = { type: "stack", gap: 8, children };
    const footer: Equicord.CustomModalFooterButton[] = [
        { id: "cancel", label: "Cancel", variant: "secondary", action: "cancel" },
        { id: "submit", label: edit ? "Save" : "Reply", variant: "primary", action: "submit" },
    ];
    if (modal) {
        modal.update({ title, body, footer });
        return;
    }
    const handle = openModal({
        title, body, footer,
        onClose() {
            if (modal !== handle) return;
            modal = undefined;
            target = undefined;
            draft = "";
        },
        async onAction(action, value) {
            if (modal !== handle || !target || busy) return;
            if (action === "cancel") return close();
            if (action === "draft") {
                draft = value ?? "";
                return;
            }
            if (action === "mention") {
                mention = !mention;
                return;
            }
            if (action !== "submit" || !draft.trim()) return;
            const current = MessageStore.getMessage(channelId, target.id);
            if (viewer !== UserStore.getCurrentUser()?.id || channelId !== SelectedChannelStore.getChannelId()
                || !current || current.deleted || current.author?.id !== target.author.id || (editing && current.author.id !== viewer)) return close();
            if (editing && current.content !== target.content) {
                showToast?.("The message changed. Reopen it before editing.", "warning");
                return;
            }
            busy = true;
            try {
                const url = `/channels/${channelId}/messages`;
                if (editing) await RestAPI.patch({ url: `${url}/${target.id}`, body: { content: draft } });
                else await RestAPI.post({
                    url,
                    body: {
                        content: draft,
                        message_reference: { channel_id: channelId, message_id: target.id },
                        allowed_mentions: { parse: ["users", "roles", "everyone"], replied_user: mention && target.author.id !== viewer },
                    },
                });
                if (modal === handle) close();
            } catch {
                showToast?.(editing ? "Could not edit message." : "Could not reply.", "danger");
            } finally {
                busy = false;
            }
        },
    });
    modal = handle;
}

definePlugin({
    name: "QuickReply",
    description: "Reply to (ctrl + up/down) and edit (ctrl + shift + up/down) messages via keybinds",
    tags: ["Chat", "Shortcuts"],
    authors: [Devs.fawn, Devs.Ven, Devs.pylix],
    isVencord: true,
    settings,
    start() {
        addKeyListener("keydown", onKeyDown);
    },
    stop() {
        removeKeyListener("keydown", onKeyDown);
        close();
    },
    gateway: {
        "equicord:channel-select": close,
        READY: close,
        MESSAGE_DELETE({ id }: { id: string }) {
            if (id === target?.id) close();
        },
    },
});
