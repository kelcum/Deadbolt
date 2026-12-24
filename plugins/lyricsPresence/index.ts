import { sendGatewayPayload } from "@api/Gateway";
import { DeadboltDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import definePlugin from "@utils/types";

type LyricLine = { time: number; text: string; };
type Song = Record<string, any> & { details: string; state: string; timestamps: { start: number; end?: number; }; };

const MIN_UPDATE_GAP_MS = 4000;
const LYRICS_RETRY_MS = 30_000;
const LRCLIB_API = "https://lrclib.net/api";
const LYRICA_API = "https://lyrica.thororen.com/lyrics/";
const MAX_DURATION_DRIFT_SECONDS = 5;

let presence: Record<string, any> | undefined;
let source: Song | undefined;
let shown: Song | undefined;
let songKey = "";
let lines: LyricLine[] = [];
let shownIndex = -1;
let lastUpdateAt = 0;
let generation = 0;
let sends: number[] = [];
let timer: ReturnType<typeof setTimeout> | undefined;
let retryTimer: ReturnType<typeof setTimeout> | undefined;

const isSong = (activity: Record<string, any>): activity is Song =>
    activity.type === 2 && activity.timestamps?.start != null && !!activity.details && !!activity.state;

const lineAt = (positionMs: number) => lines.findLastIndex(line => line.time <= positionMs);
const primaryArtist = (artist: string) => artist.split(/[,;] | (?:&|x|\/|feat\.?|ft\.?) /i)[0].trim() || artist;
const stripExtras = (title: string) => title.replace(/\s*[([][^)\]]*[)\]]/g, "").replace(/\s+-\s+.*$/, "").trim() || title;
const fitField = (text: string) => text.slice(0, 128).padEnd(2, "⠀");
const comparable = (name: string) => name.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
const isNearDuration = (found: number | null | undefined, wanted?: number) =>
    wanted == null || found == null || Math.abs(found - wanted) <= MAX_DURATION_DRIFT_SECONDS;

function parseLrc(lrc: string) {
    const parsed: LyricLine[] = [];
    for (const raw of lrc.split(/\r?\n/)) {
        const stamps = [...raw.matchAll(/\[(\d+):(\d+(?:\.\d+)?)\]/g)];
        const text = raw.replace(/\[(\d+):(\d+(?:\.\d+)?)\]/g, "").trim() || "♪";
        for (const [, minutes, seconds] of stamps) parsed.push({ time: Math.round((Number(minutes) * 60 + Number(seconds)) * 1000), text });
    }
    return parsed.sort((a, b) => a.time - b.time);
}

async function getJson(url: string, params: Record<string, string>) {
    const response = await fetch(`${url}?${new URLSearchParams(params)}`);
    if (response.status === 404) return null;
    if (!response.ok) throw new Error(`Lyrics request failed with ${response.status}`);
    return response.json();
}

async function fetchExact(title: string, artist: string, album?: string, duration?: number) {
    if (!album || duration == null) return [];
    const exact = await getJson(`${LRCLIB_API}/get`, { track_name: title, artist_name: artist, album_name: album, duration: String(Math.round(duration)) });
    return exact?.syncedLyrics ? parseLrc(exact.syncedLyrics) : [];
}

async function fetchLyrica(title: string, artist: string, _album?: string, duration?: number): Promise<LyricLine[]> {
    const response = await getJson(LYRICA_API, { artist: primaryArtist(artist), song: stripExtras(title), timestamps: "true", fast: "true" });
    const data = response?.status === "success" ? response.data : undefined;
    if (!data?.timed_lyrics?.length || !isNearDuration(data.duration, duration)) return [];
    return data.timed_lyrics
        .map((line: Record<string, any>) => ({ time: Math.round(line.start_time), text: line.text.trim() || "♪" }))
        .sort((a: LyricLine, b: LyricLine) => a.time - b.time);
}

async function fetchSearch(title: string, artist: string, _album?: string, duration?: number) {
    for (const artistName of new Set([artist, primaryArtist(artist)])) {
        for (const trackName of new Set([title, stripExtras(title)])) {
            const results = await getJson(`${LRCLIB_API}/search`, { track_name: trackName, artist_name: artistName });
            const wanted = comparable(artistName);
            const match = results?.find((result: Record<string, any>) => {
                if (!result.syncedLyrics) return false;
                if (duration != null) return result.duration != null && isNearDuration(result.duration, duration);
                const found = comparable(result.artistName);
                return found.includes(wanted) || wanted.includes(found);
            });
            if (match) return parseLrc(match.syncedLyrics);
        }
    }
    return [];
}

async function loadLyrics(song: Song) {
    const request = ++generation;
    const { start, end } = song.timestamps;
    const duration = end != null ? (end - start) / 1000 : undefined;
    let failure: unknown;
    for (const fetchFrom of [fetchExact, fetchLyrica, fetchSearch]) {
        try {
            const found = await fetchFrom(song.details, song.state, song.assets?.large_text, duration);
            if (request !== generation) return;
            if (!found.length) continue;
            lines = found;
            return sync();
        } catch (error) {
            if (request !== generation) return;
            failure = error;
        }
    }
    if (failure) {
        log.warn("[LyricsPresence] Could not fetch lyrics, retrying soon.", failure);
        retryTimer = setTimeout(() => loadLyrics(song), LYRICS_RETRY_MS);
    }
}

function decorate(d: Record<string, any>) {
    const song = source!;
    const index = lineAt(Date.now() - song.timestamps.start);
    if (index !== shownIndex) {
        shownIndex = index;
        lastUpdateAt = Date.now();
    }
    const current = lines[index]?.text;
    const album: string | undefined = song.assets?.large_text;
    const next: Song = {
        ...song,
        status_display_type: 2,
        details: fitField(current ?? song.details),
        state: fitField(lines[index + 1]?.text ?? (current ? song.details : song.state)),
        assets: { ...song.assets, large_text: fitField(album ? `${song.state} - ${album}` : song.state) },
    };
    shown = next;
    return { ...d, activities: d.activities.map((activity: unknown) => activity === song ? next : activity) };
}

function sync() {
    clearTimeout(timer);
    if (!presence || !source) return;
    const now = Date.now();
    const position = now - source.timestamps.start;
    const index = lineAt(position);
    if (index !== shownIndex) {
        sends = sends.filter(at => now - at < 20_000);
        const wait = Math.max(lastUpdateAt + MIN_UPDATE_GAP_MS, sends.length > 3 ? sends[sends.length - 4] + 20_000 : 0) - now;
        if (wait > 0) {
            timer = setTimeout(sync, wait);
            return;
        }
        sendGatewayPayload(3, decorate(presence));
    }
    const nextLine = lines[index + 1];
    if (nextLine) timer = setTimeout(sync, nextLine.time - position);
}

function reset() {
    clearTimeout(timer);
    clearTimeout(retryTimer);
    generation++;
    lines = [];
    shownIndex = -1;
    songKey = "";
}

function clear() {
    reset();
    presence = source = shown = undefined;
    lastUpdateAt = 0;
    sends = [];
}

definePlugin({
    name: "LyricsPresence",
    description: "Puts the lyrics of the current song in your status while you listen on Spotify or a music app that shows Rich Presence, or the song title if it has no synced lyrics. Your status changes about every 4 seconds and everyone can see the lyrics, explicit ones included. Song names are sent to lrclib.net and lyrica.thororen.com to find them.",
    authors: [DeadboltDevs.K3],
    tags: ["Media"],

    gateway: { READY: clear },

    gatewaySendBefore: {
        PRESENCE_UPDATE(d: Record<string, any>) {
            sends.push(Date.now());
            const song: Song | undefined = d.activities?.find(isSong);
            if (song?.status_display_type === 2 && song.details === shown?.details && song.state === shown.state) return;
            presence = d;
            source = song;
            if (!song) {
                reset();
                return;
            }
            const key = `${song.state}\u0001${song.details}`;
            if (key !== songKey) {
                reset();
                songKey = key;
                loadLyrics(song);
            }
            const decorated = decorate(d);
            clearTimeout(timer);
            timer = setTimeout(sync);
            return decorated;
        },
    },

    stop() {
        if (presence && source) sendGatewayPayload(3, presence);
        clear();
    },
});
