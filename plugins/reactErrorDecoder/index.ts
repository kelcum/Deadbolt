import { getContextMessage } from "../viewRaw/messageContext";

const { definePlugin, messages, ui, native } = equicord;

const CODES_URL = "https://raw.githubusercontent.com/facebook/react/v18.3.1/scripts/error-codes/codes.json";
let errorCodes: Record<string, string> | null = null;
let fetchPromise: Promise<Record<string, string> | null> | null = null;
let running = false;
let removeMenu: (() => void) | undefined;

async function ensureCodes(): Promise<Record<string, string> | null> {
    if (errorCodes) return errorCodes;
    if (!fetchPromise) {
        fetchPromise = fetch(CODES_URL)
            .then(async res => {
                if (!res.ok) return null;
                const data = await res.json();
                if (running && data && typeof data === "object") {
                    errorCodes = data as Record<string, string>;
                    return errorCodes;
                }
                return null;
            })
            .catch(() => null)
            .finally(() => {
                fetchPromise = null;
            });
    }
    return fetchPromise;
}

function parseErrorInput(rawArgs: string, args: readonly string[]): { code: string; extraArgs: string[]; } | null {
    const trimmed = rawArgs.trim();
    if (!trimmed) return null;

    const urlMatch = trimmed.match(/https?:\/\/\S+/i);
    if (urlMatch) {
        try {
            const url = new URL(urlMatch[0]);
            const fromQuery = url.searchParams.get("invariant");
            const pathCode = url.pathname.match(/\/errors\/(\d+)/)?.[1];
            const code = fromQuery || pathCode;
            if (code) {
                const urlArgs = url.searchParams.getAll("args[]");
                return { code, extraArgs: urlArgs.length ? urlArgs : args.slice(1) };
            }
        } catch {
            // fall through
        }
    }

    const hashMatch = trimmed.match(/#(\d+)/);
    if (hashMatch) {
        return { code: hashMatch[1], extraArgs: args.slice(1) };
    }

    const first = args[0]?.trim();
    if (!first) return null;
    const cleanCode = first.replace(/^#/, "");
    if (!/^\d+$/.test(cleanCode)) return null;
    return { code: cleanCode, extraArgs: args.slice(1) };
}

function formatError(codes: Record<string, string> | null, code: string, extraArgs: readonly string[]): string {
    const tpl = codes?.[code];
    if (!tpl) return `Unknown React error code #${code}.`;
    let idx = 0;
    const decoded = tpl.replace(/%s/g, () => extraArgs[idx++] ?? "%s");
    return `React Error #${code}: ${decoded}`;
}

definePlugin({
    name: "ReactErrorDecoder",
    description: 'Replaces "Minified React Error" with the actual error.',
    tags: ["Developers"],
    authors: [
        { name: "Cynosphere", id: "150745989836308480" },
        { name: "maisy", id: "257109471589957632" },
    ],

    start() {
        running = true;
        void ensureCodes();
        removeMenu = ui.contextMenus.add("message", {
            id: "vc-decode-react-error",
            label: "Decode React Error",
            icon: "icons/Bug.svg",
            async onClick(event) {
                const msg = await getContextMessage(event);
                const content = String(msg?.content ?? "");
                const parsed = parseErrorInput(content, content.split(/\s+/));
                if (!parsed) {
                    native.showToast?.("No React error code or URL found in this message.", "info");
                    return;
                }
                const codes = await ensureCodes();
                const text = formatError(codes, parsed.code, parsed.extraArgs);
                ui.modals.alert("React Error Decoder", text);
            },
        });
    },

    stop() {
        running = false;
        removeMenu?.();
        removeMenu = undefined;
        errorCodes = null;
        fetchPromise = null;
    },

    commands: [
        {
            name: "reacterror",
            description: "Decode a Minified React Error code or react.dev/errors URL",
            usage: "/reacterror <code|url> [args...]",
            execute(ctx) {
                const parsed = parseErrorInput(ctx.rawArgs, ctx.args);
                if (!parsed) {
                    messages.sendBotMessage(ctx.channelId, "Usage: `/reacterror <code|url> [args...]`");
                    return { cancel: true };
                }
                const { code, extraArgs } = parsed;
                void ensureCodes().then(codes => {
                    messages.sendBotMessage(ctx.channelId, formatError(codes, code, extraArgs));
                });
                return { cancel: true };
            },
        },
    ],
});
