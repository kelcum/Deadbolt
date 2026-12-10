import type { GoogleFontMetadata } from "./types";

export const createGoogleFontUrl = (family: string, options = ""): string =>
    `https://fonts.googleapis.com/css2?family=${encodeURIComponent(family).replace(/%20/g, "+")}${options}&display=swap`;

export function getFontFamilyCss(fontFamily: string): string {
    const escaped = fontFamily.trim().replace(/\\/g, "\\\\").replace(/"/g, "\\\"");
    return `"${escaped || "Arial"}", sans-serif`;
}

export function getCanvasFont(size: number, fontFamily: string): string {
    return `${size}px ${getFontFamilyCss(fontFamily)}`;
}

let cachedFonts: GoogleFontMetadata[] | null = null;
let fontsPromise: Promise<GoogleFontMetadata[]> | null = null;

export function getCachedGoogleFonts(): GoogleFontMetadata[] {
    return cachedFonts ?? [];
}

export function searchCachedGoogleFonts(query: string, limit = 15): GoogleFontMetadata[] {
    const list = cachedFonts ?? [];
    const lower = query.trim().toLowerCase();
    if (!lower) return list.slice(0, limit);
    return list
        .filter(f => f.family.toLowerCase().includes(lower) || f.displayName.toLowerCase().includes(lower))
        .slice(0, limit);
}

export async function fetchAllGoogleFonts(): Promise<GoogleFontMetadata[]> {
    if (cachedFonts) return cachedFonts;
    if (fontsPromise) return fontsPromise;

    fontsPromise = fetch("https://fonts.google.com/$rpc/fonts.fe.catalog.actions.metadata.MetadataService/FontSearch", {
        body: JSON.stringify([["", null, null, null, null, null, 1], [5], null, 400]),
        headers: {
            "content-type": "application/json+protobuf",
            "x-user-agent": "grpc-web-javascript/0.1",
        },
        method: "POST",
    })
        .then(response => (response.ok ? response.json() : null))
        .then(data => {
            const rows = Array.isArray(data?.[1]) ? (data[1] as unknown[]) : [];
            const fonts: GoogleFontMetadata[] = [];

            for (const row of rows) {
                if (!Array.isArray(row) || !Array.isArray(row[1])) continue;

                const fontData = row[1] as unknown[];
                const family = typeof fontData[0] === "string" ? fontData[0] : "";
                if (!family || family.length > 100 || !/^[a-zA-Z0-9\s\-_']+$/.test(family)) continue;

                const displayName = typeof fontData[1] === "string" ? fontData[1] : family;
                const authors = Array.isArray(fontData[2])
                    ? fontData[2].filter((author): author is string => typeof author === "string")
                    : [];
                const category = typeof fontData[3] === "number" ? fontData[3] : undefined;
                const variants = Array.isArray(fontData[6])
                    ? fontData[6]
                        .filter((variant): variant is unknown[] => Array.isArray(variant))
                        .map(variant => {
                            const axesSource = Array.isArray(variant[0]) ? (variant[0] as unknown[]) : [];
                            const axes = axesSource
                                .filter((axis): axis is unknown[] => Array.isArray(axis))
                                .map(axis => {
                                    const tag = axis[0];
                                    const min = axis[1];
                                    const max = axis[2];
                                    if (typeof tag !== "string" || typeof min !== "number" || typeof max !== "number") {
                                        return null;
                                    }
                                    return { tag, min, max };
                                })
                                .filter((axis): axis is NonNullable<typeof axis> => axis !== null);
                            return { axes };
                        })
                    : [];

                fonts.push({
                    authors,
                    category,
                    displayName,
                    family,
                    popularity: 0,
                    variants,
                });
            }

            fonts.sort((a, b) => a.family.localeCompare(b.family));
            cachedFonts = fonts;
            return fonts;
        })
        .catch(() => {
            fontsPromise = null;
            return cachedFonts ?? [];
        });

    return fontsPromise;
}
