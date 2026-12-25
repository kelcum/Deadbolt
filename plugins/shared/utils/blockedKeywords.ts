let blockedKeywords: RegExp[] = [];
let compiledSignature = "";

export function splitPatterns(input: string): string[] {
    return input
        .replace(/\[([^\]]*)\]/g, m => m.replace(/,/g, "\x00"))
        .replace(/\{(\d+,?\d*|,\d+)\}/g, m => m.replace(",", "\x00"))
        .split(",")
        .map(s => s.replace(/\x00/g, ",").trim())
        .filter(Boolean);
}

export function containsBlockedKeywords(msg: Record<string, any>, options: Record<string, any>): boolean {
    const raw = String(options.blockedWords ?? "");
    const useRegex = Boolean(options.useRegex);
    const caseSensitive = Boolean(options.caseSensitive);
    const signature = `${useRegex ? 1 : 0}:${caseSensitive ? 1 : 0}:${raw}`;
    if (signature !== compiledSignature) {
        compiledSignature = signature;
        blockedKeywords = [];
        const flags = caseSensitive ? "" : "i";
        for (const pattern of splitPatterns(raw)) {
            try {
                const source = useRegex ? pattern : "\\b" + pattern.replace(/[.*+?^${()|[\]\\]/g, "\\$&") + "\\b";
                blockedKeywords.push(new RegExp(source, flags));
            } catch { }
        }
    }
    if (blockedKeywords.length === 0) return false;
    const testField = (text: unknown) => typeof text === "string" && blockedKeywords.some(re => re.test(text));
    if (testField(msg.content)) return true;
    if (Array.isArray(msg.embeds)) {
        for (const embed of msg.embeds) {
            if (
                embed &&
                (testField(embed.description) ||
                    testField(embed.title) ||
                    testField(embed.rawDescription) ||
                    testField(embed.rawTitle))
            ) {
                return true;
            }
        }
    }
    if (Array.isArray(msg.message_snapshots)) {
        for (const snap of msg.message_snapshots) {
            if (snap?.message && containsBlockedKeywords(snap.message, options)) return true;
        }
    }
    return false;
}
