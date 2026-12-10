import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, stores, messages, RestAPI, native } = equicord;

const settings = definePluginSettings({
    apiKey: {
        type: OptionType.STRING,
        description: "API Key.",
        default: "",
    },
    model: {
        type: OptionType.STRING,
        description: "AI Model to use.",
        default: "google/gemini-3-flash-preview",
    },
    systemPrompt: {
        type: OptionType.STRING,
        description: "System Prompt for the AI. Placeholders: {current_user}, {current_time}",
        default: "You are a helpful assistant who answers questions for the user in a concise and short way while using the least amount of words and punctuation.\nCurrent user: {current_user}\nCurrent time: {current_time}",
    },
    maxTokens: {
        type: OptionType.NUMBER,
        description: "Maximum number of tokens in the response.",
        default: 500,
    },
    endpoint: {
        type: OptionType.STRING,
        description: "OpenAI Compatible AI Endpoint.",
        default: "https://openrouter.ai/api/v1/chat/completions",
    },
    endpointPermission: {
        type: OptionType.COMPONENT,
        description: "AI endpoint permission notice",
        render(): Equicord.UiNode {
            return {
                type: "notice",
                color: "info",
                text: `TriviaAI sends prompts to ${settings.store.endpoint || "https://openrouter.ai/api/v1/chat/completions"}.`,
            };
        },
    },
    context: {
        type: OptionType.NUMBER,
        description: "Number of previous messages to include as context.",
        default: 0,
    },
    passMessageAuthorName: {
        type: OptionType.BOOLEAN,
        description: "Prepend the author's name to the message content when passing it to the AI. This can help the AI distinguish between different users in a conversation.",
        default: true,
    },
    treatSelfAsAssistant: {
        type: OptionType.BOOLEAN,
        description: "When enabled, your own messages will be treated as assistant messages in the context. This causes some models to start generating fanfic.",
        default: false,
    },
    mode: {
        type: OptionType.SELECT,
        description: "How should answers be handled?",
        options: [
            { label: "Auto Reply", value: "autoreply" },
            { label: "Replace Chatbar Text", value: "chatbar", default: true },
            { label: "Clyde", value: "bot" },
        ],
    },
    supportImages: {
        type: OptionType.BOOLEAN,
        description: "Pass images to the AI for context (if any). This is not supported by all models.",
        default: true,
    },
    sendImagesAsBase64: {
        type: OptionType.BOOLEAN,
        description: "Send images to the AI as base64.",
        default: false,
    },
});

type PromptPart = { type: "text"; text: string; } | { type: "image_url"; image_url: { url: string; }; };
type PromptMessage = { role: "user" | "assistant"; content: string | PromptPart[]; };

const cleanups: (() => void)[] = [];

function buildPrompt(message: Record<string, any>, ownId: string | undefined, selected: boolean): PromptMessage | undefined {
    const text: string[] = typeof message.content === "string" && message.content.trim() ? [message.content] : [];
    const urls = new Set<string>();
    for (const embed of message.embeds ?? []) {
        const fields = Array.isArray(embed.fields)
            ? embed.fields.map((field: { name?: string; rawName?: string; value?: string; rawValue?: string; }) => {
                const name = field.name ?? field.rawName;
                const value = field.value ?? field.rawValue;
                return name && value ? `**${name}**: ${value}` : null;
            })
            : [];
        const title = embed.title ?? embed.rawTitle;
        const description = embed.description ?? embed.rawDescription;
        const embedParts = [
            embed.provider?.name ? `> ${embed.provider.name}` : null,
            embed.author?.name ? `**${embed.author.name}**` : null,
            title ? `## ${title}` : null,
            typeof description === "string" && description.trim() ? description : null,
            ...fields,
            embed.footer?.text ? `_${embed.footer.text}_` : null,
        ].filter((part): part is string => typeof part === "string" && Boolean(part.trim()));
        if (embedParts.length) text.push(embedParts.join("\n"));
        if (settings.store.supportImages) {
            for (const image of [embed.image, embed.thumbnail, ...(embed.images ?? [])]) {
                const url = image?.proxy_url || image?.proxyURL || image?.url;
                if (typeof url === "string" && url.startsWith("https://")) urls.add(url);
            }
        }
    }
    if (settings.store.supportImages) {
        for (const attachment of message.attachments ?? []) {
            const url = attachment.proxy_url || attachment.url;
            if (attachment.content_type?.startsWith("image/") && typeof url === "string" && url.startsWith("https://")) {
                urls.add(url);
            }
        }
    }
    if (!text.length && !urls.size) return;
    const ownMessage = Boolean(ownId && message.author?.id === ownId);
    if (!ownMessage && settings.store.passMessageAuthorName) {
        const name = message.author?.username || "Unknown";
        if (text.length) text[0] = `${name}: ${text[0]}`;
        else text.push(`${name}:`);
    }
    const combined = text.join("\n\n");
    const parts: PromptPart[] = [...urls].map(url => ({ type: "image_url", image_url: { url } }));
    if (combined && parts.length) parts.unshift({ type: "text", text: combined });
    return {
        role: !selected && ownMessage && settings.store.treatSelfAsAssistant ? "assistant" : "user",
        content: parts.length ? parts : combined,
    };
}

async function queryAi(channelId: string, prompt: PromptMessage[], messageId?: string): Promise<void> {
    const apiKey = (settings.store.apiKey || "").trim();
    const endpoint = (settings.store.endpoint || "https://openrouter.ai/api/v1/chat/completions").trim();
    const model = (settings.store.model || "").trim();
    if (!apiKey || !endpoint || !model) {
        messages.sendBotMessage(channelId, "TriviaAI: API settings are incomplete. Configure API key, endpoint, and model in plugin settings.");
        return;
    }
    const me = stores.me();
    const sys = (settings.store.systemPrompt || "")
        .replaceAll("{current_user}", me?.username || "Unknown User")
        .replaceAll("{current_time}", new Date().toString());

    const res = await fetch(endpoint, {
        method: "POST",
        headers: {
            "Content-Type": "application/json",
            Authorization: `Bearer ${apiKey}`,
        },
        body: JSON.stringify({
            model,
            max_tokens: Number(settings.store.maxTokens) || 500,
            messages: [
                { role: "system", content: sys },
                ...prompt,
            ],
        }),
    });
    const rawBody = await res.text();
    let data: { error?: { message?: string; }; choices?: { message?: { content?: string; }; }[]; } = {};
    try {
        data = JSON.parse(rawBody);
    } catch {
        // non-JSON response handled below
    }
    if (!res.ok || data.error) {
        const errMsg = data.error?.message || rawBody.slice(0, 200) || `HTTP ${res.status}`;
        messages.sendBotMessage(channelId, `TriviaAI: ${errMsg}`);
        return;
    }
    const answer = String(data.choices?.[0]?.message?.content ?? "").trim();
    if (!answer) {
        messages.sendBotMessage(channelId, "TriviaAI: empty answer from model.");
        return;
    }
    if (settings.store.mode === "autoreply") {
        const body: Equicord.Json = messageId ? {
            content: answer,
            message_reference: { channel_id: channelId, message_id: messageId },
        } : { content: answer };
        await RestAPI.post({ url: `/channels/${channelId}/messages`, body });
    } else if (settings.store.mode === "chatbar") {
        native.copyToClipboard?.(answer);
        native.showToast?.("TriviaAI: answer copied to clipboard.", "success");
        messages.sendBotMessage(channelId, `TriviaAI: ${answer}`);
    } else {
        messages.sendBotMessage(channelId, `TriviaAI: ${answer}`);
    }
}

async function handleTriviaClick(event: Equicord.UiClickEvent): Promise<void> {
    const channelId = event.channelId || "";
    const msg = await getContextMessage(event);
    if (!channelId || !msg) {
        native.showToast?.("TriviaAI: could not load the selected message.", "warning");
        return;
    }
    if (!(settings.store.apiKey || "").trim()) {
        native.showToast?.("TriviaAI: set an API key in plugin settings first.", "warning");
        return;
    }

    const ownId = stores.me()?.id;
    const question = buildPrompt(msg, ownId, true);
    if (!question) {
        native.showToast?.("TriviaAI: the selected message has no supported content.", "info");
        return;
    }

    const contextCount = Math.max(0, Math.trunc(Number(settings.store.context) || 0));
    const context = contextCount ? stores.messages(channelId, 200)
        .filter(candidate => typeof candidate.id === "string" && (
            candidate.id.length < msg.id.length
            || (candidate.id.length === msg.id.length && candidate.id < msg.id)
        ))
        .sort((a, b) => (a.id.length !== b.id.length ? a.id.length - b.id.length : a.id.localeCompare(b.id)))
        .slice(-contextCount)
        .map(candidate => buildPrompt(candidate, ownId, false))
        .filter((entry): entry is PromptMessage => entry !== undefined) : [];
    const prompt = [...context, question];
    if (settings.store.sendImagesAsBase64 && prompt.some(entry => Array.isArray(entry.content))) {
        native.showToast?.("Inline image data is unavailable. Disable base64 mode to send image URLs.", "warning");
        return;
    }
    native.showToast?.("TriviaAI: querying AI model…", "info");
    try {
        await queryAi(channelId, prompt, msg.id);
    } catch {
        native.showToast?.("TriviaAI: request failed.", "danger");
    }
}

definePlugin({
    name: "TriviaAI",
    description: "A plugin that helps you answer trivia questions using AI.",
    tags: ["Appearance", "Customisation", "Fun"],
    authors: [{ name: "yash", id: "889150838658977874" }],
    settings,

    start() {
        cleanups.push(
            ui.contextMenus.add("message", { icon: "icons/Robot.svg", id: "vc-trivia-ai", label: "Answer With AI", onClick: handleTriviaClick }),
            ui.messagePopover.add("trivia-ai", { icon: "icons/Robot.svg", tooltip: "Answer With AI", label: "Answer With AI", onClick: handleTriviaClick }),
        );
    },

    stop() {
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "trivia",
            description: "Ask the configured TriviaAI endpoint a question",
            usage: "/trivia <question>",
            execute(ctx) {
                const prompt = ctx.rawArgs.trim();
                if (!prompt) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /trivia <question>");
                    return { cancel: true };
                }
                void queryAi(ctx.channelId, [{ role: "user", content: prompt }]).catch(() => {
                    messages.sendBotMessage(ctx.channelId, "TriviaAI: request failed.");
                });
                return { cancel: true };
            },
        },
    ],
});
