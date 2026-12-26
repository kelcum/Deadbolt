import * as DataStore from "@api/DataStore";
import { definePluginSettings } from "@api/Settings";
import { EquicordDevs } from "@utils/constants";
import { setContentWarnings } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const WORDS_KEY = "ContentWarning_words";
const LEGACY_WORDS_KEY = "ContentWarning_flaggedWords";

let flaggedWords: string[] = [];
let started = false;
let native = false;
let generation = 0;

function publish() {
    if (started) native = setContentWarnings?.(flaggedWords, settings.store.onClick) === true;
}

function persistWords(): void {
    publish();
    void DataStore.set(WORDS_KEY, flaggedWords);
}

const settings = definePluginSettings({
    flagged: {
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            const rows: Equicord.UiNode[] = [...flaggedWords, ""].map((word, idx) => {
                const children: Equicord.UiNode[] = [
                    { type: "input", id: `cw-word-${idx}`, value: word, placeholder: "Word", action: `word:${idx}` },
                ];
                if (idx < flaggedWords.length) {
                    children.push({
                        type: "button",
                        id: `cw-del-${idx}`,
                        label: "Remove",
                        icon: "icons/Trash.svg",
                        variant: "danger_secondary",
                        size: "small",
                        action: `remove:${idx}`,
                    });
                }
                return { type: "row", gap: 6, children };
            });
            return {
                type: "stack",
                gap: 8,
                children: [{ type: "heading", title: "Flagged Words" }, ...rows],
            };
        },
        onAction(action: string, value?: string) {
            const [kind, index] = action.split(":");
            const idx = Number(index);
            if (!Number.isInteger(idx) || idx < 0 || idx > flaggedWords.length) return;
            if (kind === "word" && typeof value === "string") flaggedWords[idx] = value;
            else if (kind === "remove") flaggedWords.splice(idx, 1);
            else return;
            persistWords();
        },
    },
    onClick: {
        type: OptionType.BOOLEAN,
        description: "Only show trigger content on click instead of hover",
        default: false,
        onChange: publish,
    },
});

function hasTriggerWord(message: Record<string, any>): boolean {
    const matches = (text: unknown) => typeof text === "string" && flaggedWords.some(word => word && text.includes(word));
    return matches(message.content)
        || matches(message.referenced_message?.content)
        || matches(message.poll?.question?.text)
        || message.poll?.answers?.some((answer: any) => matches(answer?.poll_media?.text))
        || message.embeds?.some((embed: any) => matches(embed?.title) || matches(embed?.description)
            || matches(embed?.author?.name) || matches(embed?.footer?.text)
            || embed?.fields?.some((field: any) => matches(field?.name) || matches(field?.value)))
        || message.attachments?.some((file: any) => matches(file?.filename) || matches(file?.description))
        || message.message_snapshots?.some((snapshot: any) => snapshot?.message && hasTriggerWord(snapshot.message));
}

definePlugin({
    name: "ContentWarning",
    description: "Allows you to specify certain trigger words that will be blurred by default. Hovering/Clicking on the blurred content will reveal it.",
    tags: ["Appearance", "Utility"],
    authors: [EquicordDevs.camila314],
    settings,

    async start() {
        const token = ++generation;
        started = true;
        const saved = await DataStore.get<string[]>(WORDS_KEY);
        const legacy = !saved ? await DataStore.get<string[]>(LEGACY_WORDS_KEY) : undefined;
        if (!started || generation !== token) return;
        const source = Array.isArray(saved) ? saved : Array.isArray(legacy) ? legacy : [];
        const loaded = source.filter((x): x is string => typeof x === "string" && x.trim().length > 0);
        for (const word of loaded) {
            if (!flaggedWords.some(w => w === word)) {
                flaggedWords.push(word);
            }
        }
        if (!saved && legacy) persistWords();
        else publish();
    },

    stop() {
        started = false;
        generation++;
        if (native) setContentWarnings?.(null, false);
        native = false;
        flaggedWords = [];
    },

    renderMessageAccessory({ message }) {
        if (flaggedWords.length && hasTriggerWord(message)) {
            return { type: "content_warning", onClick: settings.store.onClick };
        }
    },
});
