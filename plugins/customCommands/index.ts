const { OptionType, definePlugin, definePluginSettings, commands, messages, native } = equicord;

interface Tag {
    name: string;
    message: string;
}

interface ParsedArg {
    name: string;
    defaultValue: string | null;
}

const ArgumentRegex = /\{\{(.+?)\}\}/g;
const COMMAND_NAME_RE = /^[a-z0-9-]{1,32}$/;
const RESERVED_COMMAND_NAMES = new Set([
    "tags",
    "giphy", "tenor", "me", "nick", "shrug", "spoiler",
    "tableflip", "unflip", "tts", "msg", "thread",
    "kick", "ban", "timeout", "leave", "mute", "apps",
]);
const registeredCommands = new Map<string, () => void>();

function validateCommandName(name: string): string | null {
    if (!name) return "Command name is required.";
    if (!COMMAND_NAME_RE.test(name)) {
        return "Command name must be 1-32 characters using only lowercase letters, numbers, and hyphens.";
    }
    if (RESERVED_COMMAND_NAMES.has(name)) {
        return `The command name "/${name}" is reserved and cannot be used.`;
    }
    return null;
}

let draftName = "";
let draftMessage = "";
let editingOriginalName: string | null = null;
let pluginRunning = false;

function getTagsMap(): Record<string, Tag> {
    const raw = settings.store.tagsList;
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
    return raw as Record<string, Tag>;
}

function saveTagsMap(map: Record<string, Tag>): void {
    settings.store.tagsList = { ...map };
}

function parseTagArguments(message: string): ParsedArg[] {
    const args: ParsedArg[] = [];
    for (const [, value] of message.matchAll(ArgumentRegex)) {
        const eqIdx = value.indexOf("=");
        const rawName = (eqIdx === -1 ? value : value.slice(0, eqIdx)).trim();
        const defaultValue = eqIdx === -1 ? null : value.slice(eqIdx + 1).trim();
        if (!rawName) continue;
        const lower = rawName.toLowerCase();
        if (args.some(arg => arg.name === lower)) continue;
        args.push({ name: lower, defaultValue });
    }
    return args;
}

function tokenizeArgs(rawArgs: string): string[] {
    const tokens: string[] = [];
    const re = /[^\s"']+=?"[^"]*"|[^\s"']+=?'[^']*'|"[^"]*"|'[^']*'|\S+/g;
    for (const match of rawArgs.matchAll(re)) {
        tokens.push(match[0]);
    }
    return tokens;
}

function stripQuotes(s: string): string {
    if ((s.startsWith("\"") && s.endsWith("\"")) || (s.startsWith("'") && s.endsWith("'"))) {
        return s.slice(1, -1);
    }
    return s;
}

function renderTag(tag: Tag, rawArgs: string): { content: string; ephemeral: boolean; } {
    const knownArgs = new Set(parseTagArguments(tag.message).map(a => a.name));
    const provided = new Map<string, string>();
    const positional: string[] = [];
    let ephemeral = false;

    for (const token of tokenizeArgs(rawArgs.trim())) {
        const eq = token.indexOf("=");
        const colon = token.indexOf(":");
        if (eq > 0 && !token.startsWith("\"") && !token.startsWith("'")) {
            const key = token.slice(0, eq).toLowerCase();
            const val = stripQuotes(token.slice(eq + 1));
            if (key === "ephemeral") {
                ephemeral = val.toLowerCase() === "true" || val === "1";
            } else {
                provided.set(key, val);
            }
        } else if (colon > 0 && !token.startsWith("\"") && !token.startsWith("'")) {
            const key = token.slice(0, colon).toLowerCase();
            if (key === "ephemeral" || knownArgs.has(key)) {
                const val = stripQuotes(token.slice(colon + 1));
                if (key === "ephemeral") {
                    ephemeral = val.toLowerCase() === "true" || val === "1";
                } else {
                    provided.set(key, val);
                }
                continue;
            }
            positional.push(stripQuotes(token));
        } else {
            positional.push(stripQuotes(token));
        }
    }

    let posIdx = 0;
    const content = tag.message
        .replace(ArgumentRegex, (fullMatch, expr: string) => {
            const eqIdx = expr.indexOf("=");
            const rawKey = (eqIdx === -1 ? expr : expr.slice(0, eqIdx)).trim();
            const defaultValue = eqIdx === -1 ? undefined : expr.slice(eqIdx + 1).trim();
            const key = rawKey.toLowerCase();
            if (provided.has(key)) return provided.get(key)!;
            if (posIdx < positional.length) {
                const val = positional[posIdx++];
                provided.set(key, val);
                return val;
            }
            return defaultValue ?? fullMatch;
        })
        .replace(/\\n/g, "\n");

    return { content, ephemeral };
}

function unregisterTagCommand(name: string): void {
    const unsub = registeredCommands.get(name);
    if (unsub) {
        unsub();
        registeredCommands.delete(name);
    }
}

function registerTagCommand(tag: Tag): void {
    if (!pluginRunning) return;
    if (validateCommandName(tag.name)) return;
    unregisterTagCommand(tag.name);

    const parsed = parseTagArguments(tag.message);
    const usageParts = parsed.map(a => (a.defaultValue !== null ? `[${a.name}=${a.defaultValue}]` : `<${a.name}>`));
    const usage = usageParts.length ? `/${tag.name} ${usageParts.join(" ")}` : `/${tag.name}`;

    const unsub = commands.register({
        name: tag.name,
        description: tag.name,
        usage,
        execute(ctx) {
            const { content, ephemeral } = renderTag(tag, ctx.rawArgs);
            if (ephemeral) {
                messages.sendBotMessage(ctx.channelId, content);
                return { cancel: true };
            }
            return { content };
        },
    });
    registeredCommands.set(tag.name, unsub);
}

function addOrUpdateTag(tag: Tag, previousName?: string | null): void {
    const map = getTagsMap();
    if (previousName && previousName !== tag.name) {
        delete map[previousName];
        unregisterTagCommand(previousName);
    }
    map[tag.name] = tag;
    saveTagsMap(map);
    registerTagCommand(tag);
}

function removeTag(name: string): boolean {
    const map = getTagsMap();
    if (!map[name]) return false;
    delete map[name];
    saveTagsMap(map);
    unregisterTagCommand(name);
    return true;
}

function renderTagManager(): Equicord.UiNode {
    const map = getTagsMap();
    const tags = Object.values(map);
    const normalizedName = draftName.trim().toLowerCase().replace(/^\/+/, "");
    const nameError = normalizedName ? validateCommandName(normalizedName) : null;
    const detectedArgs = parseTagArguments(draftMessage);
    const hasReservedEphemeral = detectedArgs.some(arg => arg.name === "ephemeral");
    const nameExists = Boolean(normalizedName && !nameError && normalizedName !== editingOriginalName && map[normalizedName]);

    const children: Equicord.UiNode[] = [
        {
            type: "heading",
            title: editingOriginalName ? `Edit Tag /${editingOriginalName}` : "Create Custom Command / Tag",
            description: "Use /<name> in chat to expand a tag. Supports {{arg=default}} placeholders, ephemeral=true, and \\n newlines.",
        },
    ];

    if (nameError) {
        children.push({
            type: "notice",
            icon: "icons/Warning.svg",
            color: "danger",
            text: nameError,
        });
    } else if (hasReservedEphemeral) {
        children.push({
            type: "notice",
            icon: "icons/Warning.svg",
            color: "danger",
            text: 'The argument name "ephemeral" is reserved and cannot be used.',
        });
    } else if (nameExists) {
        children.push({
            type: "notice",
            icon: "icons/CircleInformation.svg",
            color: "warn",
            text: `A tag with the name "${normalizedName}" already exists and will be overwritten.`,
        });
    }

    children.push(
        {
            type: "row",
            gap: 12,
            children: [
                { type: "text", text: "Name", size: 13, weight: 600, color: "muted", width: 136 },
                { type: "input", id: "cc-name", value: draftName, placeholder: "greet", action: "draftName" },
            ],
        },
        {
            type: "row",
            gap: 12,
            children: [
                { type: "text", text: "Response", size: 13, weight: 600, color: "muted", width: 136 },
                {
                    type: "input",
                    id: "cc-msg",
                    value: draftMessage,
                    placeholder: "Hello {{user}}! I am feeling {{mood = great}}.",
                    action: "draftMessage",
                },
            ],
        },
    );

    if (detectedArgs.length > 0) {
        children.push({
            type: "text",
            text: `Detected Arguments: ${detectedArgs.map(a => (a.defaultValue !== null ? `${a.name} (default: ${a.defaultValue})` : a.name)).join(", ")}`,
            size: 12,
            color: "muted",
        });
    }

    const actionButtons: Equicord.UiNode[] = [
        {
            type: "button",
            id: "cc-add",
            label: editingOriginalName ? "Save" : "Create Tag",
            icon: editingOriginalName ? "icons/Save.svg" : "icons/PlusSmall.svg",
            variant: "primary",
            size: "small",
            disabled: !normalizedName || Boolean(nameError) || !draftMessage.trim() || hasReservedEphemeral,
            action: "add",
        },
    ];
    if (editingOriginalName) {
        actionButtons.push({
            type: "button",
            id: "cc-cancel-edit",
            label: "Cancel",
            variant: "secondary",
            size: "small",
            action: "cancelEdit",
        });
    }

    children.push({ type: "row", gap: 8, children: actionButtons });

    if (tags.length > 0) {
        children.push({ type: "divider" });
        children.push({ type: "heading", title: `Registered Tags (${tags.length})` });
        for (const tag of tags) {
            children.push({
                type: "card",
                gap: 4,
                padding: 10,
                bordered: true,
                children: [
                    {
                        type: "row",
                        gap: 8,
                        justify: "between",
                        children: [
                            { type: "text", text: `/${tag.name}`, size: 14, weight: 700, color: "text" },
                            {
                                type: "row",
                                gap: 6,
                                children: [
                                    {
                                        type: "button",
                                        id: `cc-edit-${tag.name}`,
                                        label: "Edit",
                                        icon: "icons/Pencil.svg",
                                        variant: "secondary",
                                        size: "small",
                                        action: `edit:${tag.name}`,
                                    },
                                    {
                                        type: "button",
                                        id: `cc-del-${tag.name}`,
                                        label: "Delete",
                                        icon: "icons/Trash.svg",
                                        variant: "danger_secondary",
                                        size: "small",
                                        action: `delete:${tag.name}`,
                                    },
                                ],
                            },
                        ],
                    },
                    { type: "text", text: tag.message.slice(0, 140), size: 12, color: "muted" },
                ],
            });
        }
    }

    return { type: "stack", gap: 10, children };
}

const settings = definePluginSettings({
    tagsList: {
        type: OptionType.CUSTOM,
        description: "",
        default: {} as Record<string, Tag>,
    },
    tagComponent: {
        type: OptionType.COMPONENT,
        description: "Manage custom commands / tags",
        render: () => renderTagManager(),
        onAction: (action, value) => {
            if (action === "draftName") {
                draftName = value ?? "";
            } else if (action === "draftMessage") {
                draftMessage = value ?? "";
            } else if (action === "cancelEdit") {
                draftName = "";
                draftMessage = "";
                editingOriginalName = null;
            } else if (action === "add") {
                const name = draftName.trim().toLowerCase().replace(/^\/+/, "");
                const msg = draftMessage.trim();
                if (!name || !msg) return;
                const nameErr = validateCommandName(name);
                if (nameErr) {
                    native.showToast?.(nameErr, "danger");
                    return;
                }
                if (parseTagArguments(msg).some(a => a.name === "ephemeral")) {
                    native.showToast?.('The argument name "ephemeral" is reserved and cannot be used.', "danger");
                    return;
                }
                addOrUpdateTag({ name, message: msg }, editingOriginalName);
                draftName = "";
                draftMessage = "";
                editingOriginalName = null;
            } else if (action.startsWith("edit:")) {
                const name = action.slice("edit:".length);
                const existing = getTagsMap()[name];
                if (existing) {
                    draftName = existing.name;
                    draftMessage = existing.message;
                    editingOriginalName = existing.name;
                }
            } else if (action.startsWith("delete:")) {
                const name = action.slice("delete:".length);
                removeTag(name);
                if (editingOriginalName === name) {
                    draftName = "";
                    draftMessage = "";
                    editingOriginalName = null;
                }
            }
        },
    },
});

definePlugin({
    name: "CustomCommands",
    description: "Allows you to create custom slash commands / tags",
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Luny", id: "821472922140803112" },
    ],
    tags: ["Commands", "Customisation", "Utility"],
    settings,

    start() {
        pluginRunning = true;
        for (const tag of Object.values(getTagsMap())) {
            if (tag?.name && typeof tag.message === "string") {
                registerTagCommand(tag);
            }
        }
    },

    stop() {
        pluginRunning = false;
        for (const unsub of registeredCommands.values()) {
            unsub();
        }
        registeredCommands.clear();
        draftName = "";
        draftMessage = "";
        editingOriginalName = null;
    },

    commands: [
        {
            name: "tags",
            description: "Manage all custom commands",
            usage: "/tags <create <name> <message>|list|delete <name>|preview <name> [args]>",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();

                if (sub === "list") {
                    const content = Object.values(getTagsMap())
                        .map(tag => `\`${tag.name}\`: ${tag.message.slice(0, 72).replaceAll("\\n", " ")}${tag.message.length > 72 ? "..." : ""}`)
                        .join("\n");
                    messages.sendBotMessage(
                        ctx.channelId,
                        content || "Woops! There are no tags yet, use `/tags create <name> <message>` to create one!",
                    );
                    return { cancel: true };
                }

                if (sub === "create") {
                    const rest = ctx.rawArgs.trim().replace(/^create\s*/i, "");
                    const match = rest.match(/^(\S+)\s+([\s\S]+)$/);
                    if (!match) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /tags create <name> <message>");
                        return { cancel: true };
                    }
                    const name = match[1].toLowerCase().replace(/^\/+/, "");
                    const body = match[2].trim();
                    const nameErr = validateCommandName(name);
                    if (nameErr) {
                        messages.sendBotMessage(ctx.channelId, nameErr);
                        return { cancel: true };
                    }
                    if (parseTagArguments(body).some(a => a.name === "ephemeral")) {
                        messages.sendBotMessage(ctx.channelId, 'The argument name "ephemeral" is reserved and cannot be used.');
                        return { cancel: true };
                    }
                    addOrUpdateTag({ name, message: body });
                    messages.sendBotMessage(ctx.channelId, `Successfully created the tag **${name}**!`);
                    return { cancel: true };
                }

                if (sub === "delete") {
                    const name = (ctx.args[1] || "").toLowerCase().replace(/^\/+/, "");
                    if (!name) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /tags delete <tag-name>");
                        return { cancel: true };
                    }
                    if (!removeTag(name)) {
                        messages.sendBotMessage(ctx.channelId, `A Tag with the name **${name}** does not exist!`);
                    } else {
                        messages.sendBotMessage(ctx.channelId, `Successfully deleted the tag **${name}**!`);
                    }
                    return { cancel: true };
                }

                if (sub === "preview") {
                    const rest = ctx.rawArgs.trim().replace(/^preview\s*/i, "");
                    const spaceIdx = rest.search(/\s/);
                    const rawName = (spaceIdx === -1 ? rest : rest.slice(0, spaceIdx)).toLowerCase().replace(/^\/+/, "");
                    const tagArgs = spaceIdx === -1 ? "" : rest.slice(spaceIdx + 1).trim();
                    if (!rawName) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /tags preview <tag-name> [args]");
                        return { cancel: true };
                    }
                    const tag = getTagsMap()[rawName];
                    if (!tag) {
                        messages.sendBotMessage(ctx.channelId, `A Tag with the name **${rawName}** does not exist!`);
                        return { cancel: true };
                    }
                    const { content } = renderTag(tag, tagArgs);
                    messages.sendBotMessage(ctx.channelId, content);
                    return { cancel: true };
                }

                messages.sendBotMessage(ctx.channelId, "Usage: /tags <create <name> <message>|list|delete <name>|preview <name> [args]>");
                return { cancel: true };
            },
        },
    ],
});
