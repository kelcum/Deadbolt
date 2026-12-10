const { OptionType, definePlugin, definePluginSettings, storage, dataStore, native, ui, stores, localSocket, messages, styles } = equicord;

const CACHE_KEY = "lyricsCache";
const DATASTORE_LYRICS_KEY = "MusicControlsLyricsCache";
const BASE_URL_LYRICA = "https://lyrica.thororen.com/lyrics/";
const HOVER_STYLE_ID = "music-controls-hover-only";
const HOVER_ONLY_CSS = `.vc-spotify-button-row,.eq-tdl-button-row{height:0;opacity:0;pointer-events:none;transition:0.2s;transition-property:height;}#eq-tdl-player:hover .eq-tdl-button-row,#vc-spotify-player:hover .vc-spotify-button-row{opacity:1;height:32px;pointer-events:auto;transition-property:height,opacity;}`;

interface SyncedLyric {
    time: number;
    text: string | null;
}

type ProviderKey = "Lyrica" | "Translated" | "Romanized" | "None";

interface LyricsData {
    useLyric: ProviderKey;
    lyricsVersions: Partial<Record<ProviderKey, SyncedLyric[] | null>>;
}

interface ActiveTrack {
    service: "Spotify" | "Tidal" | "Music";
    id: string;
    name: string;
    artist: string;
    album?: string;
    link?: string;
    isPlaying: boolean;
    positionMs: number;
    updatedAt: number;
    durationMs: number;
}

const LANGUAGES = [
    { value: "auto", label: "Detect language" },
    { value: "af", label: "Afrikaans" },
    { value: "sq", label: "Albanian" },
    { value: "am", label: "Amharic" },
    { value: "ar", label: "Arabic" },
    { value: "hy", label: "Armenian" },
    { value: "as", label: "Assamese" },
    { value: "ay", label: "Aymara" },
    { value: "az", label: "Azerbaijani" },
    { value: "bm", label: "Bambara" },
    { value: "eu", label: "Basque" },
    { value: "be", label: "Belarusian" },
    { value: "bn", label: "Bengali" },
    { value: "bho", label: "Bhojpuri" },
    { value: "bs", label: "Bosnian" },
    { value: "bg", label: "Bulgarian" },
    { value: "ca", label: "Catalan" },
    { value: "ceb", label: "Cebuano" },
    { value: "ny", label: "Chichewa" },
    { value: "zh-CN", label: "Chinese (Simplified)" },
    { value: "zh-TW", label: "Chinese (Traditional)" },
    { value: "co", label: "Corsican" },
    { value: "hr", label: "Croatian" },
    { value: "cs", label: "Czech" },
    { value: "da", label: "Danish" },
    { value: "dv", label: "Dhivehi" },
    { value: "doi", label: "Dogri" },
    { value: "nl", label: "Dutch" },
    { value: "en", label: "English", default: true },
    { value: "eo", label: "Esperanto" },
    { value: "et", label: "Estonian" },
    { value: "ee", label: "Ewe" },
    { value: "tl", label: "Filipino" },
    { value: "fi", label: "Finnish" },
    { value: "fr", label: "French" },
    { value: "fy", label: "Frisian" },
    { value: "gl", label: "Galician" },
    { value: "ka", label: "Georgian" },
    { value: "de", label: "German" },
    { value: "el", label: "Greek" },
    { value: "gn", label: "Guarani" },
    { value: "gu", label: "Gujarati" },
    { value: "ht", label: "Haitian Creole" },
    { value: "ha", label: "Hausa" },
    { value: "haw", label: "Hawaiian" },
    { value: "iw", label: "Hebrew" },
    { value: "hi", label: "Hindi" },
    { value: "hmn", label: "Hmong" },
    { value: "hu", label: "Hungarian" },
    { value: "is", label: "Icelandic" },
    { value: "ig", label: "Igbo" },
    { value: "ilo", label: "Ilocano" },
    { value: "id", label: "Indonesian" },
    { value: "ga", label: "Irish" },
    { value: "it", label: "Italian" },
    { value: "ja", label: "Japanese" },
    { value: "jw", label: "Javanese" },
    { value: "kn", label: "Kannada" },
    { value: "kk", label: "Kazakh" },
    { value: "km", label: "Khmer" },
    { value: "rw", label: "Kinyarwanda" },
    { value: "gom", label: "Konkani" },
    { value: "ko", label: "Korean" },
    { value: "kri", label: "Krio" },
    { value: "ku", label: "Kurdish (Kurmanji)" },
    { value: "ckb", label: "Kurdish (Sorani)" },
    { value: "ky", label: "Kyrgyz" },
    { value: "lo", label: "Lao" },
    { value: "la", label: "Latin" },
    { value: "lv", label: "Latvian" },
    { value: "ln", label: "Lingala" },
    { value: "lt", label: "Lithuanian" },
    { value: "lg", label: "Luganda" },
    { value: "lb", label: "Luxembourgish" },
    { value: "mk", label: "Macedonian" },
    { value: "mai", label: "Maithili" },
    { value: "mg", label: "Malagasy" },
    { value: "ms", label: "Malay" },
    { value: "ml", label: "Malayalam" },
    { value: "mt", label: "Maltese" },
    { value: "mi", label: "Maori" },
    { value: "mr", label: "Marathi" },
    { value: "mni-Mtei", label: "Meiteilon (Manipuri)" },
    { value: "lus", label: "Mizo" },
    { value: "mn", label: "Mongolian" },
    { value: "my", label: "Myanmar (Burmese)" },
    { value: "ne", label: "Nepali" },
    { value: "no", label: "Norwegian" },
    { value: "or", label: "Odia (Oriya)" },
    { value: "om", label: "Oromo" },
    { value: "ps", label: "Pashto" },
    { value: "fa", label: "Persian" },
    { value: "pl", label: "Polish" },
    { value: "pt", label: "Portuguese" },
    { value: "pa", label: "Punjabi" },
    { value: "qu", label: "Quechua" },
    { value: "ro", label: "Romanian" },
    { value: "ru", label: "Russian" },
    { value: "sm", label: "Samoan" },
    { value: "sa", label: "Sanskrit" },
    { value: "gd", label: "Scots Gaelic" },
    { value: "nso", label: "Sepedi" },
    { value: "sr", label: "Serbian" },
    { value: "st", label: "Sesotho" },
    { value: "sn", label: "Shona" },
    { value: "sd", label: "Sindhi" },
    { value: "si", label: "Sinhala" },
    { value: "sk", label: "Slovak" },
    { value: "sl", label: "Slovenian" },
    { value: "so", label: "Somali" },
    { value: "es", label: "Spanish" },
    { value: "su", label: "Sundanese" },
    { value: "sw", label: "Swahili" },
    { value: "sv", label: "Swedish" },
    { value: "tg", label: "Tajik" },
    { value: "ta", label: "Tamil" },
    { value: "tt", label: "Tatar" },
    { value: "te", label: "Telugu" },
    { value: "th", label: "Thai" },
    { value: "ti", label: "Tigrinya" },
    { value: "ts", label: "Tsonga" },
    { value: "tr", label: "Turkish" },
    { value: "tk", label: "Turkmen" },
    { value: "ak", label: "Twi" },
    { value: "uk", label: "Ukrainian" },
    { value: "ur", label: "Urdu" },
    { value: "ug", label: "Uyghur" },
    { value: "uz", label: "Uzbek" },
    { value: "vi", label: "Vietnamese" },
    { value: "cy", label: "Welsh" },
    { value: "xh", label: "Xhosa" },
    { value: "yi", label: "Yiddish" },
    { value: "yo", label: "Yoruba" },
    { value: "zu", label: "Zulu" },
] as const;

const nullLyricCache = new Set<string>();

async function clearLyricsCache(): Promise<void> {
    nullLyricCache.clear();
    storage.set(CACHE_KEY, {});
    await dataStore.set(DATASTORE_LYRICS_KEY, {});
}

async function removeTranslations(): Promise<void> {
    const cache = (await dataStore.get<Record<string, LyricsData | null>>(DATASTORE_LYRICS_KEY)) ?? {};
    const next: Record<string, LyricsData | null> = {};
    for (const [trackId, data] of Object.entries(cache)) {
        if (!data) continue;
        const { Translated: _removed, ...rest } = data.lyricsVersions || {};
        next[trackId] = { lyricsVersions: rest, useLyric: "Lyrica" };
    }
    await dataStore.set(DATASTORE_LYRICS_KEY, next);
}

let tidalWs: ReturnType<typeof localSocket.connectWs> | null = null;
let tidalConnected = false;
let tidalDestroyed = false;
let tidalReconnectTimer: number | undefined;
let tidalReconnectDelay = 5000;
let tidalTrack: ActiveTrack | null = null;
let tidalRepeat: 0 | 1 | 2 = 0;
let tidalShuffle = false;
let tidalVolume = 100;
let removeSlot: (() => void) | null = null;
let removeHoverStyle: (() => void) | null = null;
let overrideProvider: ProviderKey | null = null;
let lyricsSyncTimer: number | undefined;
let loadedLyricsTrackId: string | null = null;
let loadedLyricsLines: SyncedLyric[] | null = null;
let fetchingLyricsTrackId: string | null = null;
let lyricsLoadGen = 0;

function invalidateLoadedLyrics(triggerReload = true): void {
    lyricsLoadGen++;
    loadedLyricsTrackId = null;
    loadedLyricsLines = null;
    fetchingLyricsTrackId = null;
    native.setMusicLyrics?.(null);
    if (triggerReload && !tidalDestroyed && (settings.store.showSpotifyLyrics || settings.store.showTidalLyrics)) {
        tickLyricsSync();
    }
}

function syncTidalConnection(): void {
    const wantTidal = settings.store.showTidalControls || settings.store.showTidalLyrics;
    if (wantTidal && !tidalWs && !tidalDestroyed) {
        connectTidalWs();
    } else if (!wantTidal && tidalWs) {
        disconnectTidalWs();
    }
}

function disconnectTidalWs(): void {
    if (tidalReconnectTimer !== undefined) {
        clearTimeout(tidalReconnectTimer);
        tidalReconnectTimer = undefined;
    }
    tidalConnected = false;
    tidalWs?.close();
    tidalWs = null;
    tidalTrack = null;
    refreshMusicSlot();
}

function connectTidalWs(): void {
    if (tidalDestroyed || tidalWs) return;
    const url = (settings.store.websocketURL || "ws://localhost:24123").trim();
    if (!url) return;
    try {
        tidalWs = localSocket.connectWs(url, {
            onOpen() {
                tidalConnected = true;
                tidalReconnectDelay = 5000;
                tidalWs?.send({ action: "subscribe", all: true, fields: ["currentTime"] });
            },
            onMessage(raw) {
                try {
                    const msg = JSON.parse(raw);
                    if (msg?.type === "update" && msg.all && msg.fields) {
                        const f = msg.fields;
                        if (f.track) {
                            const artist = f.track.artist?.name || f.track.artists?.[0]?.name || "Unknown Artist";
                            tidalTrack = {
                                service: "Tidal",
                                id: `tidal:${f.track.id ?? f.track.title ?? "0"}`,
                                name: String(f.track.title || "Unknown Title"),
                                artist: String(artist),
                                album: f.track.album?.title ? String(f.track.album.title) : undefined,
                                link: typeof f.track.url === "string" ? f.track.url : undefined,
                                isPlaying: Boolean(f.playing ?? tidalTrack?.isPlaying ?? true),
                                positionMs: Math.round(Number(f.currentTime || 0) * 1000),
                                updatedAt: Date.now(),
                                durationMs: Math.round(Number(f.duration || f.track.duration || 0) * 1000),
                            };
                        } else if (f.track === null) {
                            tidalTrack = null;
                        }
                        if (f.playing !== undefined && tidalTrack) {
                            tidalTrack.positionMs = Math.round(currentTrackPositionSec(tidalTrack) * 1000);
                            tidalTrack.updatedAt = Date.now();
                            tidalTrack.isPlaying = Boolean(f.playing);
                        }
                        if (f.repeatMode !== undefined) tidalRepeat = f.repeatMode;
                        if (f.shuffle !== undefined) tidalShuffle = Boolean(f.shuffle);
                        if (f.volume !== undefined) tidalVolume = Number(f.volume);
                        refreshMusicSlot();
                    } else if (msg?.type === "update" && !msg.all && typeof msg.field === "string") {
                        if (msg.field === "currentTime" && tidalTrack) {
                            tidalTrack.positionMs = Math.round(Number(msg.value || 0) * 1000);
                            tidalTrack.updatedAt = Date.now();
                        } else if (msg.field === "playing" && tidalTrack) {
                            tidalTrack.positionMs = Math.round(currentTrackPositionSec(tidalTrack) * 1000);
                            tidalTrack.updatedAt = Date.now();
                            tidalTrack.isPlaying = Boolean(msg.value);
                        } else if (msg.field === "repeatMode") {
                            tidalRepeat = msg.value;
                        } else if (msg.field === "shuffle") {
                            tidalShuffle = Boolean(msg.value);
                        } else if (msg.field === "volume") {
                            tidalVolume = Number(msg.value);
                        }
                        refreshMusicSlot();
                    }
                } catch {
                    // Ignore malformed Tidal frames.
                }
            },
            onClose() {
                tidalConnected = false;
                tidalWs = null;
                tidalTrack = null;
                refreshMusicSlot();
                if (!tidalDestroyed && (settings.store.showTidalControls || settings.store.showTidalLyrics)) {
                    tidalReconnectTimer = setTimeout(() => {
                        tidalReconnectTimer = undefined;
                        connectTidalWs();
                    }, tidalReconnectDelay);
                    tidalReconnectDelay = Math.min(tidalReconnectDelay * 2, 300_000);
                }
            },
            onError() {
                tidalConnected = false;
            },
        });
    } catch {
        tidalWs = null;
        tidalConnected = false;
    }
}

function sendTidalAction(payload: Record<string, any>): boolean {
    if (!tidalWs || !tidalConnected) return false;
    try {
        tidalWs.send(payload);
        return true;
    } catch {
        return false;
    }
}

const settings = definePluginSettings({
    hoverControls: {
        description: "Show controls on hover",
        type: OptionType.BOOLEAN,
        default: false,
        onChange(v) {
            styles.setEnabled(HOVER_STYLE_ID, Boolean(v));
        },
    },
    showMusicNoteOnNoLyrics: {
        description: "Show a music note icon when no lyrics are found",
        type: OptionType.BOOLEAN,
        default: true,
    },
    lyricsPosition: {
        description: "Position of the lyrics",
        type: OptionType.SELECT,
        options: [
            { value: "above", label: "Above Player(s)" },
            { value: "below", label: "Below  Player(s)", default: true },
        ],
    },
    translateTo: {
        description: "Translate lyrics to - Changing this will clear existing translations",
        type: OptionType.SELECT,
        options: LANGUAGES,
        onChange() {
            invalidateLoadedLyrics(false);
            void removeTranslations().then(() => {
                invalidateLoadedLyrics();
                native.showToast?.("Translations cleared", "success");
            });
        },
    },
    lyricsConversion: {
        description: "Automatically translate or romanize lyrics",
        type: OptionType.SELECT,
        options: [
            { value: "None", label: "None", default: true },
            { value: "Translated", label: "Translate" },
            { value: "Romanized", label: "Romanize" },
        ],
        onChange() {
            invalidateLoadedLyrics();
        },
    },
    showFailedToasts: {
        description: "Hide toasts when lyrics fail to fetch",
        type: OptionType.BOOLEAN,
        default: true,
    },
    lyricDelay: {
        description: "Lyric offset in milliseconds",
        type: OptionType.SLIDER,
        default: 0,
        markers: [-2500, -2250, -2000, -1750, -1500, -1250, -1000, -750, -500, -250, 0, 250, 500, 750, 1000, 1250, 1500, 1750, 2000, 2250, 2500],
    },
    purgeLyricsCache: {
        description: "Purge the lyrics cache",
        type: OptionType.COMPONENT,
        render(): Equicord.UiNode {
            return {
                type: "button",
                id: "mc-purge",
                label: "Purge Cache",
                icon: "icons/Trash.svg",
                variant: "danger",
                action: "purge",
            };
        },
        onAction(action: string) {
            if (action === "purge") {
                void clearLyricsCache().then(() => {
                    invalidateLoadedLyrics();
                    native.showToast?.("Lyrics cache purged", "success");
                });
            }
        },
    },
    spotifySectionTitle: {
        type: OptionType.COMPONENT,
        description: "Spotify section header",
        render(): Equicord.UiNode {
            return { type: "heading", title: "Spotify" };
        },
    },
    showSpotifyControls: {
        description: "Show Spotify Controls",
        type: OptionType.BOOLEAN,
        default: false,
        onChange() { syncFallbackSlot(); },
    },
    showSpotifyLyrics: {
        description: "Show Spotify Lyrics",
        type: OptionType.BOOLEAN,
        default: false,
        onChange() { syncLyricsLoop(); syncFallbackSlot(); },
    },
    useSpotifyUris: {
        type: OptionType.BOOLEAN,
        description: "Open Spotify URIs instead of Spotify URLs. Will only work if you have Spotify installed and might not work on all platforms",
        default: false,
    },
    previousButtonRestartsTrack: {
        type: OptionType.BOOLEAN,
        description: "Restart currently playing track when pressing the previous button if playtime is >3s",
        default: true,
    },
    tdalSectionTitle: {
        type: OptionType.COMPONENT,
        description: "Tidal section header",
        render(): Equicord.UiNode {
            return { type: "heading", title: "Tidal" };
        },
    },
    installTidalWithWS: {
        type: OptionType.COMPONENT,
        description: "Tidal WebSocket installation instructions",
        render(): Equicord.UiNode {
            return {
                type: "text",
                text: "Install TidaLuna and enable @vmohammad/api in TidalLuna settings → Plugin stores to connect Tidal controls.",
                size: 12,
                color: "muted",
            };
        },
    },
    showTidalControls: {
        description: "Show Tidal Player",
        type: OptionType.BOOLEAN,
        default: false,
        onChange() { syncTidalConnection(); syncFallbackSlot(); },
    },
    showTidalLyrics: {
        description: "Show Tidal Lyrics",
        type: OptionType.BOOLEAN,
        default: false,
        onChange() { syncTidalConnection(); syncLyricsLoop(); syncFallbackSlot(); },
    },
    websocketURL: {
        type: OptionType.STRING,
        description: "Default is ws://localhost:24123",
        default: "ws://localhost:24123",
        restartNeeded: true,
    },
});

function getPresenceTrack(): ActiveTrack | null {
    const status = stores.status();
    const activities = Array.isArray(status?.activities) ? status.activities : [];
    const track = activities.find(
        a => Number(a?.type) === 2 || /spotify|tidal|music/i.test(String(a?.name ?? "")),
    );
    if (!track) return null;
    const isSpotify = /spotify/i.test(String(track.name ?? "")) || Boolean(track.sync_id);
    const syncId = track.sync_id ? String(track.sync_id) : "";
    const link = syncId
        ? (settings.store.useSpotifyUris
            ? `spotify:track:${syncId}`
            : `https://open.spotify.com/track/${syncId}`)
        : undefined;
    const startMs = Number(track.timestamps?.start || 0);
    const endMs = Number(track.timestamps?.end || 0);
    return {
        service: isSpotify ? "Spotify" : "Music",
        id: syncId || `${track.state || ""}:${track.details || track.name || ""}`,
        name: String(track.details || track.name || "Unknown Track"),
        artist: String(track.state || "Unknown Artist"),
        album: track.assets?.large_text ? String(track.assets.large_text) : undefined,
        link,
        isPlaying: true,
        positionMs: startMs ? Math.max(0, Date.now() - startMs) : 0,
        updatedAt: Date.now(),
        durationMs: startMs && endMs && endMs > startMs ? endMs - startMs : 0,
    };
}

function getNativeSpotifyTrack(): ActiveTrack | null {
    try {
        const s = native.getSpotifyState?.();
        if (!s || !s.name) return null;
        return {
            service: "Spotify",
            id: String(s.id || `${s.artist}:${s.name}`),
            name: String(s.name),
            artist: String(s.artist || "Unknown Artist"),
            album: s.album ? String(s.album) : undefined,
            link: s.link ? String(s.link) : undefined,
            isPlaying: Boolean(s.isPlaying),
            positionMs: Number(s.positionMs || 0),
            updatedAt: Date.now(),
            durationMs: Number(s.durationMs || 0),
        };
    } catch {
        return null;
    }
}

function getActiveTrack(): ActiveTrack | null {
    return tidalTrack ?? getNativeSpotifyTrack() ?? getPresenceTrack();
}

async function fetchLyrica(artist: string, song: string): Promise<SyncedLyric[] | null> {
    const primaryArtist = artist.split(/;|,/)[0]?.trim() || artist;
    const params = new URLSearchParams({ artist: primaryArtist, song, timestamps: "true" });
    const res = await fetch(`${BASE_URL_LYRICA}?${params}`);
    if (!res.ok) return null;
    const data = await res.json<{ status?: string; data?: { timed_lyrics?: Array<{ text: string; start_time: number; }> } }>();
    const lines = data?.data?.timed_lyrics;
    if (data?.status !== "success" || !Array.isArray(lines) || !lines.length) return null;
    return lines.map(line => {
        const trimmed = String(line.text ?? "").trim();
        return {
            time: Number(line.start_time || 0) / 1000,
            text: trimmed === "" || trimmed === "♪" ? null : trimmed,
        };
    });
}

async function convertLyrics(lyrics: SyncedLyric[], targetLang: string, romanize: boolean): Promise<SyncedLyric[] | null> {
    const unique = [...new Set(lyrics.map(l => l.text).filter((t): t is string => Boolean(t)))];
    if (!unique.length) return null;
    const mapped = new Map<string, string>();
    const CONCURRENCY = 4;
    let cursor = 0;

    async function worker(): Promise<void> {
        while (!tidalDestroyed && cursor < unique.length) {
            const line = unique[cursor++];
            const q = new URLSearchParams({
                client: "gtx",
                sl: "auto",
                tl: romanize ? "" : (targetLang || "en"),
                dt: romanize ? "rm" : "t",
                dj: "1",
                source: "input",
                q: line,
            });
            try {
                const res = await fetch(`https://translate.googleapis.com/translate_a/single?${q}`);
                if (!res.ok) continue;
                const json = await res.json<{ sentences?: Array<{ trans?: string; src_translit?: string }> }>();
                const sentences = Array.isArray(json?.sentences) ? json.sentences : [];
                const out = sentences.map(s => (romanize ? s?.src_translit : s?.trans) ?? "").join("").trim();
                if (out) mapped.set(line, out);
            } catch {
                // Leave untranslated line intact on error.
            }
        }
    }

    await Promise.all(Array.from({ length: Math.min(CONCURRENCY, unique.length) }, () => worker()));
    if (!mapped.size) return null;
    return lyrics.map(l => ({ ...l, text: l.text ? (mapped.get(l.text) ?? l.text) : null }));
}

async function getTrackLyrics(track: ActiveTrack, forcedProvider?: ProviderKey | null): Promise<SyncedLyric[] | null> {
    const cache = (await dataStore.get<Record<string, LyricsData | null>>(DATASTORE_LYRICS_KEY)) ?? {};
    if (tidalDestroyed) return null;
    let entry = cache[track.id] ?? null;

    if (!entry) {
        if (nullLyricCache.has(track.id)) return null;
        const base = await fetchLyrica(track.artist, track.name);
        if (tidalDestroyed) return null;
        if (!base) {
            nullLyricCache.add(track.id);
            if (!settings.store.showFailedToasts) {
                native.showToast?.(`No lyrics found for ${track.name}`, "warning");
            }
            return null;
        }
        entry = { useLyric: "Lyrica", lyricsVersions: { Lyrica: base } };
        await dataStore.set(DATASTORE_LYRICS_KEY, { ...cache, [track.id]: entry });
    }

    const conversion = forcedProvider ?? overrideProvider ?? settings.store.lyricsConversion;
    const baseLines = entry.lyricsVersions.Lyrica;
    if (conversion === "Translated" && baseLines) {
        if (!entry.lyricsVersions.Translated) {
            const translated = await convertLyrics(baseLines, settings.store.translateTo || "en", false);
            if (tidalDestroyed) return null;
            if (translated) {
                entry.lyricsVersions.Translated = translated;
                entry.useLyric = "Translated";
                await dataStore.set(DATASTORE_LYRICS_KEY, { ...cache, [track.id]: entry });
            }
        }
        return entry.lyricsVersions.Translated ?? baseLines;
    }
    if (conversion === "Romanized" && baseLines) {
        if (!entry.lyricsVersions.Romanized) {
            const romanized = await convertLyrics(baseLines, "", true);
            if (tidalDestroyed) return null;
            if (romanized) {
                entry.lyricsVersions.Romanized = romanized;
                entry.useLyric = "Romanized";
                await dataStore.set(DATASTORE_LYRICS_KEY, { ...cache, [track.id]: entry });
            }
        }
        return entry.lyricsVersions.Romanized ?? baseLines;
    }
    return baseLines ?? null;
}

function formatLyricTimestamp(sec: number): string {
    const total = Math.max(0, Math.floor(sec));
    const m = Math.floor(total / 60);
    const s = total % 60;
    return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

function parseSeekSeconds(arg: string): number {
    if (/^\d+:\d{1,2}$/.test(arg)) {
        const [m, s] = arg.split(":").map(Number);
        return m * 60 + s;
    }
    return Number(arg);
}

function currentTrackPositionSec(track: ActiveTrack): number {
    const elapsed = track.isPlaying ? (Date.now() - track.updatedAt) : 0;
    return Math.max(0, (track.positionMs + elapsed) / 1000);
}

function currentLyricPositionSec(track: ActiveTrack): number {
    return currentTrackPositionSec(track) + (Number(settings.store.lyricDelay) || 0) / 1000;
}

function syncExternalPlayerState(): void {
    if (tidalDestroyed) return;
    const ext = tidalTrack ?? getPresenceTrack();
    if (ext) {
        native.setExternalMusicState?.({
            service: ext.service,
            id: ext.id,
            name: ext.name,
            artist: ext.artist,
            album: ext.album,
            link: ext.link,
            isPlaying: ext.isPlaying,
            positionMs: Math.round(currentTrackPositionSec(ext) * 1000),
            durationMs: ext.durationMs,
            shuffling: ext.service === "Tidal" ? tidalShuffle : false,
            repeating: ext.service === "Tidal" ? tidalRepeat > 0 : false,
        });
    } else {
        native.setExternalMusicState?.(null);
    }
}

function tickLyricsSync(): void {
    if (tidalDestroyed) return;
    const wantLyrics = settings.store.showSpotifyLyrics || settings.store.showTidalLyrics;
    if (!wantLyrics) {
        native.setMusicLyrics?.(null);
        return;
    }
    const track = getActiveTrack();
    if (!track) {
        loadedLyricsTrackId = null;
        loadedLyricsLines = null;
        native.setMusicLyrics?.(null);
        return;
    }
    if (loadedLyricsTrackId !== track.id && fetchingLyricsTrackId !== track.id) {
        const gen = ++lyricsLoadGen;
        fetchingLyricsTrackId = track.id;
        loadedLyricsTrackId = track.id;
        loadedLyricsLines = null;
        native.setMusicLyrics?.(null);
        void getTrackLyrics(track)
            .then(lines => {
                if (tidalDestroyed || gen !== lyricsLoadGen || loadedLyricsTrackId !== track.id) return;
                loadedLyricsLines = lines;
            })
            .finally(() => {
                if (gen === lyricsLoadGen && fetchingLyricsTrackId === track.id) fetchingLyricsTrackId = null;
            });
        return;
    }
    if (!loadedLyricsLines?.length) {
        native.setMusicLyrics?.(null);
        return;
    }
    const posSec = currentLyricPositionSec(track);
    let activeIdx = -1;
    for (let i = 0; i < loadedLyricsLines.length; i++) {
        if (loadedLyricsLines[i].time <= posSec) activeIdx = i;
        else break;
    }
    const line = activeIdx >= 0 ? (loadedLyricsLines[activeIdx]?.text ?? "") : "";
    native.setMusicLyrics?.(line ? { trackId: track.id, line } : null);
}

function syncLyricsLoop(): void {
    if (lyricsSyncTimer !== undefined) {
        clearInterval(lyricsSyncTimer);
        lyricsSyncTimer = undefined;
    }
    if (tidalDestroyed) return;
    if (settings.store.showSpotifyLyrics || settings.store.showTidalLyrics) {
        tickLyricsSync();
        lyricsSyncTimer = setInterval(tickLyricsSync, 1000);
    } else {
        native.setMusicLyrics?.(null);
    }
}

function syncFallbackSlot(): void {
    const hasCard = Boolean(
        settings.store.showSpotifyControls
        || settings.store.showTidalControls
        || settings.store.showSpotifyLyrics
        || settings.store.showTidalLyrics,
    );
    if (hasCard) {
        removeSlot?.();
        removeSlot = null;
        return;
    }
    if (removeSlot || tidalDestroyed) return;
    removeSlot = ui.userArea.add("music-controls", {
        icon: "icons/RecordPlayer.svg",
        tooltip: "Music Controls",
        active: false,
        color: "default",
        async onClick() {
            const track = getActiveTrack();
            const dsCache = (await dataStore.get<Record<string, any>>(DATASTORE_LYRICS_KEY)) ?? {};
            const cacheCount = Object.keys(dsCache).length;

            if (track) {
                const album = track.album ? `\nAlbum: ${track.album}` : "";
                const trackLink = track.link ?? "";
                const body = `Service: ${track.service}\nTrack: ${track.name}\nArtist: ${track.artist}${album}`
                    + (trackLink ? `\nLink: ${trackLink}` : "")
                    + (track.service === "Tidal" ? `\nState: ${track.isPlaying ? "Playing" : "Paused"} | Vol: ${tidalVolume}% | Shuffle: ${tidalShuffle ? "On" : "Off"}` : "")
                    + `\nCached lyrics entries: ${cacheCount}`;
                ui.modals.confirm({
                    title: "Now Playing — Music Controls",
                    body,
                    confirmText: trackLink ? "Copy & Open Track" : "Copy Track Info",
                    onConfirm() {
                        const copyVal = trackLink || `${track.name} — ${track.artist}`;
                        native.copyToClipboard?.(copyVal);
                        if (trackLink) {
                            const openTarget = track.service === "Tidal"
                                ? trackLink.replace("http://www.tidal.com", "tidal://")
                                : trackLink;
                            native.openExternal?.(openTarget);
                        }
                        native.showToast?.(`Copied: ${copyVal}`, "success");
                    },
                });
                return;
            }

            const lines = [
                "No active listening presence detected.",
                `Spotify controls: ${settings.store.showSpotifyControls ? "On" : "Off"} | Lyrics: ${settings.store.showSpotifyLyrics ? "On" : "Off"}`,
                `Tidal controls: ${settings.store.showTidalControls ? "On" : "Off"} | Connected: ${tidalConnected ? "Yes" : "No"} (${settings.store.websocketURL})`,
                `Lyrics cache entries: ${cacheCount}`,
            ];
            ui.modals.alert("Music Controls", lines.join("\n"));
        },
    });
}

function refreshMusicSlot(): void {
    syncExternalPlayerState();
    if (!removeSlot) return;
    const track = getActiveTrack();
    const tooltip = track
        ? `${track.service}: ${track.name} — ${track.artist}`
        : "Music Controls";
    ui.userArea.update("music-controls", {
        tooltip,
        active: Boolean(track),
        color: track ? "brand" : "default",
    });
}

definePlugin({
    name: "MusicControls",
    description: "Music Controls and Lyrics for multiple services ",
    tags: ["Media", "Activity"],
    authors: [
        { name: "V", id: "343383572805058560" },
        { name: "afn", id: "420043923822608384" },
        { name: "KraXen72", id: "379304073515499530" },
        { name: "Av32000", id: "593436735380127770" },
        { name: "nin0dev", id: "1395533040914141235" },
        { name: "thororen", id: "848339671629299742" },
        { name: "vMohammad", id: "840854894881538079" },
        { name: "Joona", id: "297410829589020673" },
    ],
    settings,

    async start() {
        tidalDestroyed = false;
        removeHoverStyle = styles.register(HOVER_STYLE_ID, HOVER_ONLY_CSS);
        styles.setEnabled(HOVER_STYLE_ID, Boolean(settings.store.hoverControls));
        await dataStore.delMany(["SpotifyLyricsCache", "SpotifyLyricsCacheNew"]);
        if (tidalDestroyed) return;
        syncFallbackSlot();
        syncTidalConnection();
        syncLyricsLoop();
        refreshMusicSlot();
    },

    stop() {
        tidalDestroyed = true;
        if (lyricsSyncTimer !== undefined) {
            clearInterval(lyricsSyncTimer);
            lyricsSyncTimer = undefined;
        }
        loadedLyricsTrackId = null;
        loadedLyricsLines = null;
        fetchingLyricsTrackId = null;
        lyricsLoadGen++;
        disconnectTidalWs();
        native.setMusicLyrics?.(null);
        native.setExternalMusicState?.(null);
        removeSlot?.();
        removeSlot = null;
        removeHoverStyle?.();
        removeHoverStyle = null;
        overrideProvider = null;
        nullLyricCache.clear();
    },

    gateway: {
        READY() { refreshMusicSlot(); },
        SESSIONS_REPLACE() { refreshMusicSlot(); },
        PRESENCE_UPDATE() { refreshMusicSlot(); },
        "equicord:music-action"(payload: { action?: string }) {
            const act = String(payload?.action || "");
            if (!act || !tidalConnected) return;
            if (act === "playpause") sendTidalAction({ action: "toggle" });
            else if (act === "next") sendTidalAction({ action: "next" });
            else if (act === "prev") {
                const posMs = tidalTrack ? currentTrackPositionSec(tidalTrack) * 1000 : 0;
                if (settings.store.previousButtonRestartsTrack && posMs > 3000) {
                    sendTidalAction({ action: "seek", time: 0 });
                } else {
                    sendTidalAction({ action: "previous" });
                }
            } else if (act === "shuffle") {
                tidalShuffle = !tidalShuffle;
                sendTidalAction({ action: "setShuffleMode", shuffle: tidalShuffle });
                refreshMusicSlot();
            } else if (act === "repeat") {
                tidalRepeat = ((tidalRepeat + 1) % 3) as 0 | 1 | 2;
                sendTidalAction({ action: "setRepeatMode", mode: tidalRepeat });
                refreshMusicSlot();
            } else if (act.startsWith("seek:")) {
                const pct = Number(act.slice("seek:".length));
                if (Number.isFinite(pct) && tidalTrack?.durationMs) {
                    sendTidalAction({ action: "seek", time: Math.round((tidalTrack.durationMs / 1000) * pct) });
                }
            } else if (act === "open" && tidalTrack?.link) {
                native.openExternal?.(tidalTrack.link.replace("http://www.tidal.com", "tidal://"));
            }
        },
    },

    commands: [
        {
            name: "lyrics",
            description: "Fetch synced lyrics for the currently playing Spotify or Tidal track",
            usage: "/lyrics [copy | full | provider <lyrica|translated|romanized>]",
            execute(ctx) {
                const sub = (ctx.args[0] || "").toLowerCase();
                if (sub === "provider") {
                    const next = (ctx.args[1] || "").toLowerCase();
                    if (next === "lyrica" || next === "none") overrideProvider = "Lyrica";
                    else if (next === "translated" || next === "translate") overrideProvider = "Translated";
                    else if (next === "romanized" || next === "romanize") overrideProvider = "Romanized";
                    else return { reply: "Usage: /lyrics provider <lyrica|translated|romanized>" };
                    invalidateLoadedLyrics();
                    return { reply: `Lyrics provider set to ${overrideProvider}.` };
                }
                const track = getActiveTrack();
                if (!track) {
                    return { reply: settings.store.showMusicNoteOnNoLyrics ? "♪ No active music track detected." : "No active music track detected." };
                }
                void getTrackLyrics(track)
                    .then(lines => {
                        if (tidalDestroyed) return;
                        if (!lines?.length) {
                            messages.sendBotMessage(
                                ctx.channelId,
                                settings.store.showMusicNoteOnNoLyrics
                                    ? `♪ No lyrics found for ${track.name} — ${track.artist}.`
                                    : `No lyrics found for ${track.name} — ${track.artist}.`,
                            );
                            return;
                        }
                        const posSec = currentLyricPositionSec(track);
                        const activeIdx = Math.max(0, lines.findIndex((l, i) => l.time <= posSec && (i === lines.length - 1 || lines[i + 1].time > posSec)));
                        if (sub === "copy") {
                            const curr = lines[activeIdx]?.text;
                            if (!curr) {
                                messages.sendBotMessage(ctx.channelId, "No lyric text at current timestamp.");
                                return;
                            }
                            native.copyToClipboard?.(curr);
                            native.showToast?.("Lyric copied!", "success");
                            messages.sendBotMessage(ctx.channelId, `Copied lyric: ${curr}`);
                            return;
                        }
                        if (sub === "full") {
                            const formatted = lines.slice(0, 40)
                                .map((l, i) => `${i === activeIdx ? "▶" : " "} [${formatLyricTimestamp(l.time)}] ${l.text ?? "♪"}`);
                            messages.sendBotMessage(ctx.channelId, `${track.name} — ${track.artist}\n${formatted.join("\n")}`);
                            return;
                        }
                        const slice = lines.slice(Math.max(0, activeIdx - 2), activeIdx + 6)
                            .map((l, idx) => {
                                const realIdx = Math.max(0, activeIdx - 2) + idx;
                                const text = l.text ?? "♪";
                                return realIdx === activeIdx ? `▶ ${text}` : `  ${text}`;
                            });
                        messages.sendBotMessage(ctx.channelId, `${track.name} — ${track.artist}\n${slice.join("\n")}`);
                    })
                    .catch(() => {
                        if (!tidalDestroyed && !settings.store.showFailedToasts) {
                            messages.sendBotMessage(ctx.channelId, `Failed to fetch lyrics for ${track.name}.`);
                        }
                    });
                return { cancel: true };
            },
        },
        {
            name: "tidal",
            description: "Control Tidal playback over TidaLuna WebSocket",
            usage: "/tidal <play|pause|toggle|next|prev|seek <sec|mm:ss>|shuffle|repeat|volume <1-100>>",
            execute(ctx) {
                const sub = (ctx.args[0] || "").toLowerCase();
                if (!tidalConnected) {
                    return { reply: `Tidal WebSocket not connected (${settings.store.websocketURL}). Enable Tidal controls in settings.` };
                }
                if (sub === "play") {
                    sendTidalAction({ action: "resume" });
                    return { reply: "Tidal: resumed playback." };
                }
                if (sub === "pause") {
                    sendTidalAction({ action: "pause" });
                    return { reply: "Tidal: paused playback." };
                }
                if (sub === "toggle") {
                    sendTidalAction({ action: "toggle" });
                    return { reply: "Tidal: toggled playback." };
                }
                if (sub === "next") {
                    sendTidalAction({ action: "next" });
                    return { reply: "Tidal: skipped to next track." };
                }
                if (sub === "prev" || sub === "previous") {
                    const posMs = tidalTrack ? currentTrackPositionSec(tidalTrack) * 1000 : 0;
                    if (settings.store.previousButtonRestartsTrack && posMs > 3000) {
                        sendTidalAction({ action: "seek", time: 0 });
                        return { reply: "Tidal: restarted current track." };
                    }
                    sendTidalAction({ action: "previous" });
                    return { reply: "Tidal: previous track." };
                }
                if (sub === "seek") {
                    const sec = parseSeekSeconds(ctx.args[1] ?? "");
                    if (!Number.isFinite(sec) || sec < 0) return { reply: "Usage: /tidal seek <seconds|mm:ss>" };
                    sendTidalAction({ action: "seek", time: Math.round(sec) });
                    return { reply: `Tidal: seeked to ${formatLyricTimestamp(sec)}.` };
                }
                if (sub === "shuffle") {
                    tidalShuffle = !tidalShuffle;
                    sendTidalAction({ action: "setShuffleMode", shuffle: tidalShuffle });
                    return { reply: `Tidal: shuffle ${tidalShuffle ? "on" : "off"}.` };
                }
                if (sub === "repeat") {
                    tidalRepeat = ((tidalRepeat + 1) % 3) as 0 | 1 | 2;
                    sendTidalAction({ action: "setRepeatMode", mode: tidalRepeat });
                    return { reply: `Tidal: repeat mode ${["off", "all", "one"][tidalRepeat]}.` };
                }
                if (sub === "volume") {
                    const rawVol = Number(ctx.args[1]);
                    if (!Number.isFinite(rawVol)) return { reply: "Usage: /tidal volume <1-100>" };
                    const vol = Math.max(1, Math.min(100, Math.round(rawVol)));
                    tidalVolume = vol;
                    sendTidalAction({ action: "volume", volume: vol });
                    return { reply: `Tidal: volume set to ${vol}%.` };
                }
                return { reply: "Usage: /tidal <play|pause|toggle|next|prev|seek <sec|mm:ss>|shuffle|repeat|volume <1-100>>" };
            },
        },
    ],
});
