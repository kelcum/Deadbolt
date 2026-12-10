const { OptionType, definePlugin, definePluginSettings, messages, native } = equicord;

const settings = definePluginSettings({
    nitroFirst: {
        description: "Default color source if both are present",
        type: OptionType.SELECT,
        default: true,
        options: [
            { label: "Nitro colors", value: true, default: true },
            { label: "Fake colors", value: false },
        ],
    },
});

function normalizeHex(hex: string): string {
    return hex.trim().replace(/^#/, "").toLowerCase().padStart(6, "0").slice(-6);
}

// 3y3 invisible Unicode tag encoding used by Vencord/Equicord FakeProfileThemes
function encode3y3(primaryHex: string, accentHex: string): string {
    const raw = `[#${normalizeHex(primaryHex)},#${normalizeHex(accentHex)}]`;
    let out = "";
    for (const ch of raw) {
        const code = ch.codePointAt(0)!;
        if (code >= 0x20 && code <= 0x7f) {
            out += String.fromCodePoint(code + 0xe0000);
        }
    }
    return ` ${out}`;
}

function decode3y3(text: string): [string, string] | null {
    if (!text) return null;
    let decoded = "";
    for (const ch of text) {
        const cp = ch.codePointAt(0)!;
        if (cp >= 0xe0000 && cp <= 0xe007f) {
            decoded += String.fromCodePoint(cp - 0xe0000);
        }
    }
    const m = decoded.match(/\[#([0-9a-fA-F]{1,6}),#([0-9a-fA-F]{1,6})\]/);
    return m ? [`#${m[1].toLowerCase().padStart(6, "0")}`, `#${m[2].toLowerCase().padStart(6, "0")}`] : null;
}

definePlugin({
    name: "FakeProfileThemes",
    description: "Allows profile theming by hiding the colors in your bio thanks to invisible 3y3 encoding",
    tags: ["Appearance", "Customisation"],
    authors: [
        { name: "Alyxia Sother", id: "952185386350829688" },
        { name: "Remty", id: "335055032204656642" },
    ],
    settings,

    commands: [
        {
            name: "faketheme",
            description: "Encode two hex colors into an invisible 3y3 bio string (or decode one)",
            usage: "/faketheme <#primary> <#accent> | /faketheme decode <bio>",
            execute(ctx) {
                if ((ctx.args[0] || "").toLowerCase() === "decode") {
                    const bioText = ctx.rawArgs.replace(/^\s*decode\s*/i, "");
                    const pair = decode3y3(bioText);
                    messages.sendBotMessage(
                        ctx.channelId,
                        pair ? `Decoded 3y3 profile colors: primary=${pair[0]}, accent=${pair[1]}` : "No 3y3 profile colors found.",
                    );
                    return { cancel: true };
                }
                const c1 = (ctx.args[0] || "").replace(/^#/, "");
                const c2 = (ctx.args[1] || "").replace(/^#/, "");
                if (!/^[0-9a-fA-F]{1,6}$/.test(c1) || !/^[0-9a-fA-F]{1,6}$/.test(c2)) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /faketheme <#rrggbb> <#rrggbb>");
                    return { cancel: true };
                }
                const encoded = encode3y3(c1, c2);
                native.copyToClipboard?.(encoded);
                messages.sendBotMessage(ctx.channelId, `Copied invisible 3y3 tag for #${normalizeHex(c1)} / #${normalizeHex(c2)} to clipboard.`);
                return { cancel: true };
            },
        },
    ],
});
