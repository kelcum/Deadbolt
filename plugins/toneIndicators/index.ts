import { refreshMessageAccessories } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

const BUILTIN_INDICATORS: Record<string, string> = {
    j: "Joking",
    hj: "Half Joking",
    s: "Sarcastic",
    _sarc: "Sarcastic",
    gen: "Genuine",
    _g: "Genuine",
    genq: "Genuine Question",
    _gq: "Genuine Question",
    srs: "Serious",
    nsrs: "Non-Serious",
    pos: "Positive Connotation",
    _pc: "Positive Connotation",
    neu: "Neutral Connotation",
    neg: "Negative Connotation",
    _nc: "Negative Connotation",
    p: "Platonic",
    r: "Romantic",
    a: "Alterous",
    c: "Copypasta",
    l: "Lyrics",
    _ly: "Lyrics",
    lh: "Light-Hearted",
    nm: "Not Mad",
    lu: "A Little Upset",
    nbh: "Not Directed At Anybody Here",
    nay: "Not Directed At You",
    ay: "Directed At You",
    nsb: "Not Subtweeting",
    x: "Sexual Intent",
    _sx: "Sexual Intent",
    nx: "Non-Sexual Intent",
    _nsx: "Non-Sexual Intent",
    rh: "Rhetorical Question",
    _rt: "Rhetorical Question",
    t: "Teasing",
    ij: "Inside Joke",
    m: "Metaphorically",
    li: "Literally",
    hyp: "Hyperbole",
    ex: "Exaggeration",
    f: "Fake",
    q: "Quote",
    th: "Threat",
    cb: "Clickbait",
    ref: "Reference",
    nf: "Not Forced",
    nbr: "Not Being Rude",
    ot: "Off-Topic",
    nj: "Not Joking",
    naj: "Not A Joke",
};

const settings = definePluginSettings({
    prefix: {
        type: OptionType.STRING,
        onChange: refreshMessageAccessories,
        description: "Prefix character(s) for tone indicators.",
        default: "/",
    },
    customIndicators: {
        type: OptionType.STRING,
        onChange: refreshMessageAccessories,
        description: "Custom tone indicators (format: jk=Joking; srs=Serious)",
        default: "",
    },
});

function getCustomIndicators(): Record<string, string> {
    const raw = String(settings.store.customIndicators || "");
    const result: Record<string, string> = {};
    for (const entry of raw.split(";")) {
        const [key, ...rest] = entry.split("=");
        const trimmedKey = key?.trim().toLowerCase();
        const value = rest.join("=").trim();
        if (trimmedKey && value) {
            result[trimmedKey] = value;
        }
    }
    return result;
}

function buildIndicatorRegex(custom: Record<string, string>): RegExp {
    const allIndicators = new Set<string>();
    for (const key of Object.keys(BUILTIN_INDICATORS)) {
        allIndicators.add(key.replace(/^_/, ""));
    }
    for (const key of Object.keys(custom)) {
        allIndicators.add(key.replace(/^_/, ""));
    }
    const escaped = Array.from(allIndicators)
        .filter(Boolean)
        .map(ind => ind.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
        .sort((a, b) => b.length - a.length);

    const prefix = settings.store.prefix || "/";
    let escapedPrefix = prefix.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    if (/[*_~`|]/.test(prefix)) {
        escapedPrefix = `(?:\\\\${escapedPrefix}|${escapedPrefix})`;
    }
    return new RegExp(`(?:^|\\s)${escapedPrefix}(${escaped.join("|")})(?=\\s|$|[^\\s\\w/])`, "giu");
}

definePlugin({
    name: "ToneIndicators",
    description: "Show tooltips for tone indicators like /srs, /gen, etc. in sent messages.",
    tags: ["Chat", "Utility"],
    authors: [EquicordDevs.justjxke],
    settings,

    renderMessageAccessory({ message }) {
        const content = message.content;
        const prefix = settings.store.prefix || "/";
        if (typeof content !== "string" || !content.includes(prefix)) return null;
        const text = content.replace(/\|\|[\s\S]*?(?:\|\||$)|`{3}[\s\S]*?(?:`{3}|$)|`[^`\n]*`/g, " ");
        const custom = getCustomIndicators();
        const seen = new Set<string>();
        const children: Equicord.UiNode[] = [];
        for (const match of text.matchAll(buildIndicatorRegex(custom))) {
            const code = match[1].toLowerCase();
            if (seen.has(code)) continue;
            const meaning = custom[code] ?? custom["_" + code] ?? BUILTIN_INDICATORS[code] ?? BUILTIN_INDICATORS["_" + code];
            if (!meaning) continue;
            seen.add(code);
            children.push({ type: "text", text: prefix + match[1], size: 12, color: "link", tooltip: meaning });
        }
        return children.length ? { type: "row", gap: 6, wrap: true, children } : null;
    },
});
