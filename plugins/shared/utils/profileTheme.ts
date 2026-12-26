import { isPluginEnabled } from "@api/PluginManager";
import { PlainSettings } from "@api/Settings";

export function encodeTheme(primary: string, accent: string): string {
    return " " + Array.from(`[${primary},${accent}]`, ch => String.fromCodePoint(0xe0000 + ch.charCodeAt(0))).join("");
}

export function bioTheme(profile?: { bio?: string; themeColors?: number[] } | null): number[] | undefined {
    if (!profile?.bio || !isPluginEnabled("FakeProfileThemes")) return;
    if (profile.themeColors?.length === 2 && PlainSettings.plugins.FakeProfileThemes?.nitroFirst !== false) return;
    let ascii = "";
    for (const ch of profile.bio) {
        const cp = ch.codePointAt(0)! - 0xe0000;
        if (cp >= 0 && cp <= 127) ascii += String.fromCharCode(cp);
    }
    const match = /\[#([\da-f]{1,6}),#([\da-f]{1,6})\]/i.exec(ascii);
    if (match) return [parseInt(match[1], 16), parseInt(match[2], 16)];
}
