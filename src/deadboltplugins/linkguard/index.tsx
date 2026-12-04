
/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { definePluginSettings } from "@api/Settings";
import type { MessageAccessoryFactory } from "@api/MessageAccessories";
import definePlugin, { OptionType } from "@utils/types";

interface LinkReport {
    url: string;
    host: string;
    label?: string;
    masked: boolean;
    warnings: string[];
}

interface ExtractedLink {
    url: string;
    label?: string;
}

const KNOWN_DOMAINS = [
    "discord.com", "discordapp.com", "discord.gg", "discord.gift", "discordstatus.com",
    "steamcommunity.com", "steampowered.com", "roblox.com", "google.com", "youtube.com",
    "github.com", "twitter.com", "x.com", "paypal.com", "microsoft.com", "apple.com",
    "amazon.com", "facebook.com", "instagram.com", "twitch.tv", "spotify.com",
    "netflix.com", "epicgames.com", "reddit.com", "tiktok.com", "cloudflare.com"
];

const SHORTENERS = [
    "bit.ly", "tinyurl.com", "t.co", "goo.gl", "is.gd", "cutt.ly", "rb.gy",
    "shorturl.at", "ow.ly", "buff.ly", "rebrand.ly", "tiny.cc", "v.gd"
];

const TWO_PART_SUFFIXES = new Set([
    "co.uk", "org.uk", "com.au", "co.jp", "co.nz", "com.br", "co.in", "com.mx"
]);

const MASKED_LINK = /\[([^\]\n]{1,200})\]\((https?:\/\/[^\s)]+)\)/g;
const BARE_LINK = /https?:\/\/[^\s<>)\]]+/g;

function extractLinks(content: string): ExtractedLink[] {
    const links: ExtractedLink[] = [];
    let rest = content;

    for (const match of content.matchAll(MASKED_LINK)) {
        links.push({ label: match[1], url: match[2] });
        rest = rest.replace(match[0], " ");
    }

    for (const match of rest.matchAll(BARE_LINK)) {
        links.push({ url: match[0].replace(/[.,!?:;]+$/, "") });
    }

    return links;
}

function hostOf(url: string): string | null {
    try {
        return new URL(url).hostname.toLowerCase().replace(/\.$/, "");
    } catch {
        return null;
    }
}

function registrable(host: string): string {
    const parts = host.split(".");
    if (parts.length <= 2) return host;

    const lastTwo = parts.slice(-2).join(".");
    return TWO_PART_SUFFIXES.has(lastTwo)
        ? parts.slice(-3).join(".")
        : lastTwo;
}

function normalizeLookalikes(value: string): string {
    return value
        .replace(/rn/g, "m")
        .replace(/vv/g, "w")
        .replace(/0/g, "o")
        .replace(/1/g, "l")
        .replace(/3/g, "e")
        .replace(/5/g, "s")
        .replace(/\$/g, "s");
}

function distance(a: string, b: string): number {
    const row = Array.from({ length: b.length + 1 }, (_, i) => i);

    for (let i = 1; i <= a.length; i++) {
        let previous = row[0];
        row[0] = i;

        for (let j = 1; j <= b.length; j++) {
            const temp = row[j];
            row[j] = Math.min(
                row[j] + 1,
                row[j - 1] + 1,
                previous + (a[i - 1] === b[j - 1] ? 0 : 1)
            );
            previous = temp;
        }
    }

    return row[b.length];
}

function lookalikeOf(host: string, trusted: Set<string>): string | null {
    const base = registrable(host);
    if (trusted.has(base) || KNOWN_DOMAINS.includes(base)) return null;

    const name = base.split(".")[0];

    for (const known of KNOWN_DOMAINS) {
        const knownName = known.split(".")[0];
        if (knownName.length < 5) continue;

        if (normalizeLookalikes(name) === knownName && name !== knownName)
            return known;

        if (name !== knownName && distance(name, knownName) === 1)
            return known;
    }

    return null;
}

function embedsKnownDomain(host: string): string | null {
    const base = registrable(host);

    return KNOWN_DOMAINS.find(
        known => known !== base && host.includes(`${known}.`)
    ) ?? null;
}

function looksLikeDomain(label: string): boolean {
    return /^(?:https?:\/\/)?(?:www\.)?[\w-]+(?:\.[\w-]+)+(?:[/?#].*)?$/i.test(label.trim());
}

function analyze(
    url: string,
    label: string | undefined,
    trustedDomains: string[]
): LinkReport | null {
    const host = hostOf(url);
    if (!host) return null;

    const trusted = new Set(
        trustedDomains.map(domain => domain.trim().toLowerCase()).filter(Boolean)
    );

    const warnings: string[] = [];
    const base = registrable(host);

    if (!trusted.has(base)) {
        if (host.includes("xn--"))
            warnings.push("Uses look-alike international characters in the address");

        if (/^\d{1,3}(?:\.\d{1,3}){3}$/.test(host))
            warnings.push("Goes to a raw IP address instead of a website name");

        if (SHORTENERS.includes(base))
            warnings.push("Link shortener, the real destination is hidden");

        const lookalike = lookalikeOf(host, trusted);

        if (lookalike)
            warnings.push(`Looks a lot like ${lookalike} but isn't it`);

        const embedded = embedsKnownDomain(host);

        if (embedded)
            warnings.push(`Contains ${embedded} but actually belongs to ${base}`);

        try {
            if (new URL(url).username)
                warnings.push("Has a hidden login part before the real address");
        } catch {
            return null;
        }

        if (label && looksLikeDomain(label)) {
            const labelHost = hostOf(
                /^https?:\/\//i.test(label.trim())
                    ? label.trim()
                    : `https://${label.trim()}`
            );

            if (labelHost && registrable(labelHost) !== base) {
                warnings.push(
                    `The text says ${labelHost} but the link goes to ${host}`
                );
            }
        }
    }

    return {
        url,
        host,
        label,
        masked: label !== undefined,
        warnings
    };
}

function reportsFor(
    content: string,
    trustedDomains: string[]
): LinkReport[] {
    const seen = new Set<string>();
    const reports: LinkReport[] = [];

    for (const link of extractLinks(content)) {
        const key = `${link.label ?? ""}|${link.url}`;

        if (seen.has(key)) continue;
        seen.add(key);

        const report = analyze(link.url, link.label, trustedDomains);

        if (report) reports.push(report);
    }

    return reports;
}

const settings = definePluginSettings({
    showMaskedDestinations: {
        type: OptionType.BOOLEAN,
        description: "Show the real website under messages that hide a link behind text, like [click here](https://...).",
        default: true
    },
    showWarnings: {
        type: OptionType.BOOLEAN,
        description: "Show a warning under messages with suspicious links (look-alike domains, IP addresses, shorteners).",
        default: true
    },
    trustedDomains: {
        type: OptionType.STRING,
        description: "Websites you trust, separated by commas. Links to these never get warnings.",
        default: ""
    }
});

const boxStyle = {
    marginTop: 4,
    padding: "6px 10px",
    borderRadius: 6,
    borderLeft: "4px solid var(--status-warning, #f0b232)",
    background: "var(--background-secondary, rgba(255,255,255,0.04))",
    fontSize: 13,
    lineHeight: 1.4,
    maxWidth: 520
};

const infoStyle = {
    ...boxStyle,
    borderLeftColor: "var(--text-muted, #949ba4)"
};

const renderMessageAccessory: MessageAccessoryFactory = props => {
    const content = props.message?.content ?? "";

    if (!content.includes("http")) return null;

    const trusted = settings.store.trustedDomains.split(",");
    const reports = reportsFor(content, trusted);

    const warned = settings.store.showWarnings
        ? reports.filter(report => report.warnings.length > 0)
        : [];

    const masked = settings.store.showMaskedDestinations
        ? reports.filter(report => report.masked && report.warnings.length === 0)
        : [];

    if (!warned.length && !masked.length) return null;

    return (
        <div>
            {warned.map(report => (
                <div key={`w-${report.url}`} style={boxStyle}>
                    <div>
                        <strong>Link guard:</strong> {report.host}
                    </div>

                    {report.warnings.map(warning => (
                        <div key={warning}>⚠ {warning}</div>
                    ))}
                </div>
            ))}

            {masked.map(report => (
                <div key={`m-${report.url}`} style={infoStyle}>
                    <strong>Link guard:</strong> "{report.label}" goes to {report.host}
                </div>
            ))}
        </div>
    );
};

export default definePlugin({
    name: "Link guard",
    description: "Shows where hidden links really go and warns about look-alike or suspicious web addresses. Made by dxcoy.",
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    tags: ["Chat", "Privacy"],
    settings,
    renderMessageAccessory
});
