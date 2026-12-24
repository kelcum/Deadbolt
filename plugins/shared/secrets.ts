const TOKEN_RE = /[\w-]{23,28}\.[\w-]{6}\.[\w-]{27,40}/g;
const MFA_TOKEN_RE = /\bmfa\.[\w-]{80,}/;
const PRIVATE_KEY_RE = /-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----/;
const API_KEY_RES = [
    /\bgh[pousr]_[A-Za-z0-9]{36}\b/,
    /\bgithub_pat_\w{60,}/,
    /\bglpat-[\w-]{20}\b/,
    /\bnpm_[A-Za-z0-9]{36}\b/,
    /\b(?:AKIA|ASIA)[0-9A-Z]{16}\b/,
    /\bxox[abprs]-[\w-]{10,}/,
    /\b[sr]k_live_[A-Za-z0-9]{20,}/,
    /\bsk-ant-[\w-]{30,}/,
    /\bsk-(?:proj-)?[\w-]{40,}/,
    /\bAIza[\w-]{35}\b/,
];
const PASSWORD_RE = /\b(?:password|passwd|passwort|pwd)\s*[:=]\s*\S{4,}/i;

function looksLikeDiscordToken(content: string) {
    if (MFA_TOKEN_RE.test(content)) return true;
    for (const [match] of content.matchAll(TOKEN_RE)) {
        try {
            if (/^\d{17,20}$/.test(atob(match.split(".")[0].replace(/-/g, "+").replace(/_/g, "/")))) return true;
        } catch {
            continue;
        }
    }
    return false;
}

export function secretWarning(content: string, { discordTokens = true, privateKeys = true, apiKeys = true, passwords = true }: Record<string, boolean | undefined>) {
    const found: string[] = [];
    if (discordTokens && looksLikeDiscordToken(content)) found.push("a Discord token");
    if (privateKeys && PRIVATE_KEY_RE.test(content)) found.push("a private key");
    if (apiKeys && API_KEY_RES.some(re => re.test(content))) found.push("an API key");
    if (passwords && PASSWORD_RE.test(content)) found.push("a password");
    return found.length ? `Your message seems to contain ${found.length > 1 ? `${found.slice(0, -1).join(", ")} and ${found.at(-1)}` : found[0]}.` : "";
}
