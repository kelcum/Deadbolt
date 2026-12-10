import { getContextMessage } from "../viewRaw/messageContext";

const { OptionType, definePlugin, definePluginSettings, native, ui, RestAPI } = equicord;

interface AppRule {
    match: RegExp;
    replace: (...matches: string[]) => string;
    shortLink?: RegExp;
    profileLink?: (id: string) => string;
}

const rules = {
    spotify: {
        match: /^https:\/\/open\.spotify\.com\/(?:intl-[a-z]{2}\/)?(track|album|artist|playlist|user|episode|prerelease)\/([^/?#]+)(?:[/?#].*)?$/i,
        replace: (_, type, id) => `spotify://${type}/${id}`,
        shortLink: /^https:\/\/spotify\.link\/.+$/i,
        // Phoenix's native.openExternal requires a scheme with "://".
        profileLink: id => `spotify://user/${encodeURIComponent(id)}`,
    },
    steam: {
        match: /^https:\/\/(steamcommunity\.com|(?:help|store)\.steampowered\.com)\/.+$/i,
        replace: url => `steam://openurl/${url}`,
        shortLink: /^https:\/\/s\.team\/.+$/i,
        profileLink: id => `steam://openurl/https://steamcommunity.com/profiles/${encodeURIComponent(id)}`,
    },
    epic: {
        match: /^https:\/\/store\.epicgames\.com\/(.+)$/i,
        replace: (_, path) => `com.epicgames.launcher://store/${path}`,
    },
    tidal: {
        match: /^https:\/\/(?:listen\.)?tidal\.com\/(?:browse\/)?(track|album|artist|playlist|user|video|mix)\/([a-f0-9-]+)(?:[/?#].*)?$/i,
        replace: (_, type, id) => `tidal://${type}/${id}`,
    },
    itunes: {
        match: /^https:\/\/(?:geo\.)?music\.apple\.com\/(?:[a-z]{2}\/)?(album|artist|playlist|song|curator)\/([^/?#]+)\/?([^/?#]+)?(?:\?.*)?(?:#.*)?$/i,
        replace: (_, type, name, id) => `itunes://music.apple.com/us/${type}/${name}${id ? `/${id}` : ""}`,
    },
    vrcx: {
        match: /^https:\/\/vrchat\.com\/home\/(user|avatar|world|group)\/(.+)$/i,
        replace: (_, type, id) => `vrcx://${type}/${id}`,
    },
    telegram: {
        match: /^https:\/\/t\.me\/([a-zA-Z0-9_]+)$/i,
        replace: (_, name) => `tg://resolve?domain=${name}`,
    },
} satisfies Record<string, AppRule>;

function syncProfileMenuVisibility(platform: "spotify" | "steam", enabled: boolean) {
    ui.setHidden("context_menu", `open-in-app-${platform}`, !enabled);
}

const settings = definePluginSettings({
    spotify: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Open Spotify links in the Spotify app",
        onChange: enabled => syncProfileMenuVisibility("spotify", enabled),
    },
    steam: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Open Steam links in the Steam app",
        onChange: enabled => syncProfileMenuVisibility("steam", enabled),
    },
    epic: { type: OptionType.BOOLEAN, default: true, description: "Open Epic Games links in the Epic Games Launcher" },
    tidal: { type: OptionType.BOOLEAN, default: true, description: "Open Tidal links in the Tidal app" },
    itunes: { type: OptionType.BOOLEAN, default: true, description: "Open Apple Music links in the iTunes app" },
    vrcx: { type: OptionType.BOOLEAN, default: true, description: "Open VRChat links in the VRCX app" },
    telegram: { type: OptionType.BOOLEAN, default: true, description: "Open Telegram links in the Telegram app" },
});

function enabledRules() {
    return (Object.keys(rules) as (keyof typeof rules)[])
        .filter(key => settings.store[key])
        .map<AppRule>(key => rules[key]);
}

function canOpen(url: string) {
    return enabledRules().some(rule => rule.match.test(url) || rule.shortLink?.test(url));
}

async function appUrl(url: string): Promise<{ target: string; converted: boolean; } | undefined> {
    for (const rule of enabledRules()) {
        if (rule.match.test(url)) return { target: url.replace(rule.match, rule.replace), converted: true };
        if (!rule.shortLink?.test(url)) continue;

        const response = await fetch(url);
        const directCandidates = [
            response.url,
            response.headers.get("location"),
            response.headers.get("content-location"),
        ];
        const directResolved = directCandidates.find(candidate => candidate && rule.match.test(candidate));
        if (directResolved) {
            return { target: directResolved.replace(rule.match, rule.replace), converted: true };
        }

        const body = await response.text();
        const htmlCandidates = [
            ...[...body.matchAll(/<link\b[^>]*\brel=["']canonical["'][^>]*\bhref=["']([^"']+)["']/gi)].map(match => match[1]),
            ...[...body.matchAll(/<meta\b[^>]*\bproperty=["']og:url["'][^>]*\bcontent=["']([^"']+)["']/gi)].map(match => match[1]),
            ...[...body.matchAll(/<meta\b[^>]*\bhttp-equiv=["']refresh["'][^>]*\bcontent=["'][^"']*url=([^"';\s]+)/gi)].map(match => match[1]),
        ];
        const resolved = htmlCandidates.find(candidate => candidate && rule.match.test(candidate));
        return resolved
            ? { target: resolved.replace(rule.match, rule.replace), converted: true }
            : { target: response.url || url, converted: false };
    }
    return undefined;
}

function openUrl(url: string, notifyNative = true) {
    if (!native.openExternal) throw new Error("Opening external links is unavailable on this build.");
    native.openExternal(url);
    if (notifyNative) native.showToast?.("Opened link in native app", "success");
}

async function openLink(url: string) {
    const resolved = await appUrl(url);
    if (!resolved) throw new Error("No enabled app handles this link.");
    openUrl(resolved.target, resolved.converted);
}

function report(error: unknown) {
    native.showToast?.(error instanceof Error ? error.message : String(error), "warning");
}

async function openMessageLink(event: Equicord.UiClickEvent) {
    const message = await getContextMessage(event);
    if (!message) {
        report("Could not load the selected message.");
        return;
    }
    const urls = [...String(message.content ?? "").matchAll(/https:\/\/[^\s<>]+/gi)]
        .map(match => match[0].replace(/[),.!?;\]'"|]+$/, ""))
        .filter(canOpen);
    for (const embed of message.embeds ?? []) {
        if (typeof embed.url === "string" && canOpen(embed.url)) urls.push(embed.url);
    }
    const distinct = [...new Set(urls)];
    if (distinct.length === 1) {
        await openLink(distinct[0]);
    } else if (distinct.length > 1) {
        ui.modals.alert("Open in App", distinct.map(url => `/openapp ${url}`).join("\n"));
    } else {
        report("This message contains no supported app links.");
    }
}

const cleanups: (() => void)[] = [];

definePlugin({
    name: "OpenInApp",
    description: "Open links in their respective apps instead of your browser",
    tags: ["Utility"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "Chloe", id: "1084592643784331324" },
    ],
    settings,
    start() {
        cleanups.splice(0).forEach(remove => remove());
        cleanups.push(ui.contextMenus.add("message", {
            id: "open-in-app",
            icon: "icons/LinkExternalMedium.svg",
            label: "Open in App",
            onClick: event => openMessageLink(event).catch(report),
        }));
        for (const platform of ["spotify", "steam"] as const) {
            cleanups.push(ui.contextMenus.add("user-context", {
                id: `open-in-app-${platform}`,
                icon: platform === "spotify" ? "icons/SpotifyNeutral.svg" : "icons/SteamNeutral.svg",
                label: platform === "spotify" ? "Open Spotify Profile" : "Open Steam Profile",
                async onClick({ userId }) {
                    if (!userId) return;
                    if (!settings.store[platform]) {
                        report(`${platform === "spotify" ? "Spotify" : "Steam"} link handling is disabled in OpenInApp settings.`);
                        return;
                    }
                    try {
                        const { body } = await RestAPI.get(`/users/${userId}/profile`);
                        const account = body?.connected_accounts?.find((item: { type?: string }) => item?.type === platform);
                        if (!account?.id) throw new Error(`No public ${platform} account was found.`);
                        openUrl(rules[platform].profileLink(account.id));
                    } catch (error) {
                        report(error);
                    }
                },
            }));
            syncProfileMenuVisibility(platform, settings.store[platform]);
        }
    },
    stop() {
        cleanups.splice(0).forEach(remove => remove());
    },
    commands: [{
        name: "openapp",
        description: "Open a supported web link in its native app",
        usage: "/openapp <url>",
        execute(ctx) {
            const url = ctx.rawArgs.trim().replace(/^<(.+)>$/, "$1");
            if (!url) return { reply: "Usage: /openapp <url>" };
            void openLink(url).catch(report);
            return { cancel: true };
        },
    }],
});
