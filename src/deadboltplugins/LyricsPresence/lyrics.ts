/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

export interface LyricLine {
    time: number;
    text: string;
}

export interface Song {
    title: string;
    artist: string;
    album?: string;
}

export interface LyricsQuery extends Song {
    durationSeconds?: number;
}

interface LrcLibTrack {
    artistName: string;
    duration: number | null;
    syncedLyrics: string | null;
}

interface LyricaResponse {
    status: "success" | "error";
    data?: {
        duration?: number | null;
        timed_lyrics?: { text: string; start_time: number; }[];
    };
}

const LRCLIB_API = "https://lrclib.net/api";
const LYRICA_API = "https://lyrica.thororen.com/lyrics/";
const REQUEST_TIMEOUT_MS = 10_000;
const LYRICA_TIMEOUT_MS = 15_000;
const TIMESTAMP = /\[(\d+):(\d+(?:\.\d+)?)\]/g;
const INSTRUMENTAL_LINE = "♪";
const MAX_DURATION_DRIFT_SECONDS = 5;
const MIN_FIELD_LENGTH = 2;
const MAX_FIELD_LENGTH = 128;

export function parseLrc(lrc: string): LyricLine[] {
    const lines: LyricLine[] = [];

    for (const raw of lrc.split(/\r?\n/)) {
        const stamps = [...raw.matchAll(TIMESTAMP)];
        if (!stamps.length) continue;

        const text = raw.replace(TIMESTAMP, "").trim() || INSTRUMENTAL_LINE;
        for (const [, minutes, seconds] of stamps) {
            lines.push({ time: Math.round((Number(minutes) * 60 + Number(seconds)) * 1000), text });
        }
    }

    return lines.sort((a, b) => a.time - b.time);
}

export function lineIndexAt(lines: LyricLine[], positionMs: number) {
    return lines.findLastIndex(line => line.time <= positionMs);
}

export function primaryArtist(artist: string) {
    return artist.split(/[,;] | (?:&|x|\/|feat\.?|ft\.?) /i)[0].trim() || artist;
}

export function stripExtras(title: string) {
    return title.replace(/\s*[([][^)\]]*[)\]]/g, "").replace(/\s+-\s+.*$/, "").trim() || title;
}

function fitField(text: string) {
    return text.slice(0, MAX_FIELD_LENGTH).padEnd(MIN_FIELD_LENGTH, "⠀");
}

export function lyricFields({ title, artist, album }: Song, lines: LyricLine[], index: number) {
    const current = lines[index]?.text;
    const next = lines[index + 1]?.text;

    return {
        details: fitField(current ?? title),
        state: fitField(next ?? (current ? title : artist)),
        largeText: fitField(album ? `${artist} - ${album}` : artist)
    };
}

async function getJson<T>(url: string, params: Record<string, string>, signal: AbortSignal, timeoutMs = REQUEST_TIMEOUT_MS): Promise<T | null> {
    const response = await fetch(`${url}?${new URLSearchParams(params)}`, {
        signal: AbortSignal.any([signal, AbortSignal.timeout(timeoutMs)])
    });

    if (response.status === 404) return null;
    if (!response.ok) throw new Error(`${new URL(url).hostname} responded with ${response.status}`);

    return response.json();
}

const comparable = (name: string) => name.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");

function isMatch(result: LrcLibTrack, artist: string, durationSeconds?: number) {
    if (!result.syncedLyrics) return false;
    if (durationSeconds != null) return Math.abs((result.duration ?? Infinity) - durationSeconds) <= MAX_DURATION_DRIFT_SECONDS;

    const found = comparable(result.artistName);
    const wanted = comparable(artist);
    return found.includes(wanted) || wanted.includes(found);
}

const isNearDuration = (found: number | null | undefined, wanted?: number) =>
    wanted == null || found == null || Math.abs(found - wanted) <= MAX_DURATION_DRIFT_SECONDS;

async function fetchLrcLibExact({ title, artist, album, durationSeconds }: LyricsQuery, signal: AbortSignal) {
    if (!album || durationSeconds == null) return [];

    const exact = await getJson<LrcLibTrack>(`${LRCLIB_API}/get`, {
        track_name: title,
        artist_name: artist,
        album_name: album,
        duration: String(Math.round(durationSeconds))
    }, signal);

    return exact?.syncedLyrics ? parseLrc(exact.syncedLyrics) : [];
}

async function fetchLyrica({ title, artist, durationSeconds }: LyricsQuery, signal: AbortSignal): Promise<LyricLine[]> {
    const response = await getJson<LyricaResponse>(LYRICA_API, {
        artist: primaryArtist(artist),
        song: stripExtras(title),
        timestamps: "true",
        fast: "true"
    }, signal, LYRICA_TIMEOUT_MS);

    const data = response?.status === "success" ? response.data : undefined;
    if (!data?.timed_lyrics?.length || !isNearDuration(data.duration, durationSeconds)) return [];

    return data.timed_lyrics
        .map(line => ({ time: Math.round(line.start_time), text: line.text.trim() || INSTRUMENTAL_LINE }))
        .sort((a, b) => a.time - b.time);
}

async function fetchLrcLibSearch({ title, artist, durationSeconds }: LyricsQuery, signal: AbortSignal) {
    for (const artistName of new Set([artist, primaryArtist(artist)])) {
        for (const trackName of new Set([title, stripExtras(title)])) {
            const results = await getJson<LrcLibTrack[]>(`${LRCLIB_API}/search`, { track_name: trackName, artist_name: artistName }, signal);
            const match = results?.find(result => isMatch(result, artistName, durationSeconds));
            if (match?.syncedLyrics) return parseLrc(match.syncedLyrics);
        }
    }

    return [];
}

export async function fetchLyrics(query: LyricsQuery, signal: AbortSignal): Promise<LyricLine[]> {
    let failure: unknown = null;

    for (const source of [fetchLrcLibExact, fetchLyrica, fetchLrcLibSearch]) {
        try {
            const lines = await source(query, signal);
            if (lines.length) return lines;
        } catch (e) {
            if (signal.aborted) throw e;
            failure = e;
        }
    }

    if (failure) throw failure;
    return [];
}
