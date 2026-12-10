import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, ui, native, messages, stores, RestAPI } = equicord;

const URL_REGEX = /https?:\/\/[-a-zA-Z0-9@:%._+~#=]{2,256}\.[a-z]{2,6}\b[-a-zA-Z0-9@:%_+.~#?&//=]*/;

// Zero-width binary steganography with XOR key stream (no external runtime dependencies).
const ZW0 = "\u200c"; // bit 0
const ZW1 = "\u200d"; // bit 1
const ZW_START = "\u2060";
const ZW_END = "\u2061";
const MAGIC = "IC1:";
const STEGO_RE = /\u2060([\u200c\u200d]+)\u2061/;

const settings = definePluginSettings({
    savedPasswords: {
        type: OptionType.STRING,
        default: "password, Password",
        description: "Saved Passwords (Seperated with a , )",
    },
});

const cleanups: Array<() => void> = [];

function xorBytes(data: Uint8Array, password: string): Uint8Array {
    const key = new TextEncoder().encode(password || "password");
    const out = new Uint8Array(data.length);
    for (let i = 0; i < data.length; i++) {
        out[i] = data[i] ^ key[i % key.length] ^ ((i * 31) & 0xff);
    }
    return out;
}

function encodeStego(secret: string, password: string): string {
    const plain = new TextEncoder().encode(MAGIC + secret);
    const cipher = xorBytes(plain, password);
    let bits = "";
    for (let i = 0; i < cipher.length; i++) {
        const b = cipher[i];
        for (let bit = 7; bit >= 0; bit--) {
            bits += (b >> bit) & 1 ? ZW1 : ZW0;
        }
    }
    return ZW_START + bits + ZW_END;
}

function decodeStego(encoded: string, password: string): string | null {
    if (encoded.length % 8 !== 0 || encoded.length === 0) return null;
    const bytes = new Uint8Array(encoded.length / 8);
    for (let i = 0; i < bytes.length; i++) {
        let val = 0;
        for (let bit = 0; bit < 8; bit++) {
            val = (val << 1) | (encoded[i * 8 + bit] === ZW1 ? 1 : 0);
        }
        bytes[i] = val;
    }
    try {
        const text = new TextDecoder("utf-8", { fatal: true }).decode(xorBytes(bytes, password));
        if (!text.startsWith(MAGIC)) return null;
        return text.slice(MAGIC.length);
    } catch {
        return null;
    }
}

function tryDecrypt(content: string, customPassword?: string): string | null {
    const match = STEGO_RE.exec(content);
    if (!match) return null;
    if (customPassword) {
        return decodeStego(match[1], customPassword);
    }
    const passwords = settings.store.savedPasswords
        .split(",")
        .map(p => p.trim())
        .filter(Boolean);
    if (!passwords.includes("password")) passwords.push("password");
    for (const pw of passwords) {
        const plain = decodeStego(match[1], pw);
        if (plain !== null) return plain;
    }
    return null;
}

function makeDecryptedEmbed(revealed: string) {
    return {
        type: "rich",
        title: "Decrypted Message",
        color: 0x45f5f5,
        description: revealed,
        footer: { text: "Made with ❤️ by c0dine and Sammy!" },
    };
}

async function fetchUrlEmbed(url: string): Promise<Record<string, any> | null> {
    try {
        const res = await RestAPI.post<{ embeds?: Record<string, any>[]; }>({
            url: "/unfurl-embed-urls",
            body: { urls: [url] },
        });
        const embed = res.body?.embeds?.[0];
        return embed && typeof embed === "object" ? embed : null;
    } catch {
        return null;
    }
}

function attachDecryptedEmbed(msg: Record<string, any>) {
    if (typeof msg?.content !== "string") return;
    const revealed = tryDecrypt(msg.content);
    if (revealed === null) return;
    if (!Array.isArray(msg.embeds)) msg.embeds = [];
    const alreadyDecrypted = msg.embeds.some(
        (e: any) => e?.title === "Decrypted Message"
            && (e?.footer?.text === "Made with ❤️ by c0dine and Sammy!" || e?.footer?.text === "InvisibleChat"),
    );
    if (alreadyDecrypted) return;
    msg.embeds.push(makeDecryptedEmbed(revealed));
    return msg;
}

definePlugin({
    name: "InvisibleChat",
    description: "Encrypt your Messages in a non-suspicious way!",
    authors: [{ name: "Samm-Cheese", id: "372148345894076416" }],
    tags: ["Chat"],
    settings,

    start() {
        cleanups.push(
            ui.chatButtons.add("invisible-chat", {
                icon: "icons/Lock.svg",
                tooltip: "Encrypt Message",
                onClick() {
                    ui.modals.alert(
                        "InvisibleChat — Encrypt Message",
                        "Send an invisible encrypted message in any channel with:\n\n/encrypt <cover text> | <secret message> [| <password>]\n\nFor no cover text:\n/encrypt | <secret message> [| <password>]\n\nExample:\n/encrypt hello world | meet at 5pm\n\nTo decrypt with a non-saved password, run:\n/decrypt <message or messageId> | <password>",
                    );
                },
            }),
            ui.messagePopover.add("invisible-chat-decrypt", {
                icon: "icons/LockUnlocked.svg",
                label: "Decrypt Message",
                tooltip: "Decrypt Message",
                async onClick(event) {
                    const msg = await getContextMessage(event);
                    const content = typeof msg?.content === "string" ? msg.content : "";
                    if (!STEGO_RE.test(content)) {
                        native.showToast?.("InvisibleChat: no hidden message detected.", "info");
                        return;
                    }
                    const revealed = tryDecrypt(content);
                    if (revealed === null) {
                        native.showToast?.("InvisibleChat: could not decrypt with saved passwords. Add the password in plugin settings or use /decrypt.", "warning");
                        return;
                    }
                    if (msg?.channel_id && msg?.id) {
                        const embeds = Array.isArray(msg.embeds) ? [...msg.embeds] : [];
                        const hasDecrypted = embeds.some(
                            (e: any) => e?.title === "Decrypted Message"
                                && (e?.footer?.text === "Made with ❤️ by c0dine and Sammy!" || e?.footer?.text === "InvisibleChat"),
                        );
                        if (!hasDecrypted) {
                            embeds.push(makeDecryptedEmbed(revealed));
                            const urlMatch = revealed.match(URL_REGEX);
                            if (urlMatch?.[0]) {
                                const unfurled = await fetchUrlEmbed(urlMatch[0]);
                                if (unfurled) embeds.push(unfurled);
                            }
                            messages.updateMessage(String(msg.channel_id), String(msg.id), { embeds });
                        }
                    }
                    ui.modals.alert("Decrypted Message", revealed);
                },
            }),
        );
    },

    stop() {
        for (const off of cleanups.splice(0)) off();
    },

    commands: [
        {
            name: "encrypt",
            description: "Send an InvisibleChat encrypted message",
            usage: "/encrypt <cover text> | <secret message> [| <password>]",
            execute(ctx) {
                const raw = ctx.rawArgs;
                const parts = raw.split("|").map(s => s.trim());
                if (parts.length < 2 || !parts[1]) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /encrypt <cover text> | <secret message> [| <password>]");
                    return { cancel: true };
                }
                const cover = parts[0];
                const secret = parts[1];
                const defaultPw = settings.store.savedPasswords.split(",")[0]?.trim() || "password";
                const pw = parts[2] || defaultPw;
                const hidden = encodeStego(secret, pw);
                if (!cover) return { content: hidden };
                const spaceIdx = cover.indexOf(" ");
                return {
                    content: spaceIdx !== -1
                        ? cover.slice(0, spaceIdx) + hidden + cover.slice(spaceIdx)
                        : cover + hidden,
                };
            },
        },
        {
            name: "decrypt",
            description: "Decrypt an InvisibleChat message using saved or custom password",
            usage: "/decrypt <encrypted text or messageId> [| <password>]",
            execute(ctx) {
                const raw = ctx.rawArgs;
                if (!raw) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /decrypt <encrypted text or messageId> [| <password>]");
                    return { cancel: true };
                }
                const sepIdx = raw.lastIndexOf("|");
                let text = sepIdx !== -1 ? raw.slice(0, sepIdx).trim() : raw;
                const pw = sepIdx !== -1 ? raw.slice(sepIdx + 1).trim() : undefined;
                if (/^\d{17,23}$/.test(text)) {
                    const cached = stores.message(ctx.channelId, text);
                    if (typeof cached?.content === "string") text = cached.content;
                }
                const revealed = tryDecrypt(text, pw || undefined);
                if (revealed === null) {
                    messages.sendBotMessage(ctx.channelId, "InvisibleChat: failed to decrypt message (wrong password or no hidden payload).");
                } else {
                    messages.sendBotMessage(ctx.channelId, `Decrypted message:\n${revealed}`);
                }
                return { cancel: true };
            },
        },
    ],

    onBeforeMessageSend(_channelId, message) {
        // Usage: /encrypt <cover> | <secret> [| <password>]  (omit <cover> for no-cover mode)
        const m = message.content?.match(/^\/encrypt\s+([\s\S]+)$/i);
        if (!m) return;
        const parts = m[1].split("|").map(s => s.trim());
        if (parts.length < 2) return;
        const cover = parts[0];
        const secret = parts[1];
        if (!secret) return;
        const defaultPw = settings.store.savedPasswords.split(",")[0]?.trim() || "password";
        const pw = parts[2] || defaultPw;
        const hidden = encodeStego(secret, pw);
        if (!cover) {
            message.content = hidden;
            return;
        }
        const spaceIdx = cover.indexOf(" ");
        message.content =
            spaceIdx !== -1
                ? cover.slice(0, spaceIdx) + hidden + cover.slice(spaceIdx)
                : cover + hidden;
    },

    gatewayBefore: {
        MESSAGE_CREATE(msg: Record<string, any>) {
            return attachDecryptedEmbed(msg);
        },
        MESSAGE_UPDATE(msg: Record<string, any>) {
            return attachDecryptedEmbed(msg);
        },
    },
});
