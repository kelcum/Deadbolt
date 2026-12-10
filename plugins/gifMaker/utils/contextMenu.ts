import { DEFAULT_OPTIONS } from "../types";

export const MEDIA_TYPES = [
    "image/png",
    "image/jpeg",
    "image/jpg",
    "image/webp",
    "image/gif",
    "video/mp4",
    "video/webm",
    "video/quicktime",
];
export const MEDIA_EXT_RE = /\.(png|jpe?g|webp|gif|mp4|webm|mov)([?#]|$)/i;
export const VIDEO_EXT_RE = /\.(mp4|webm|mov|m4v)([?#]|$)/i;
export const GIF_EXT_RE = /\.gif([?#]|$)/i;

export function clamp(val: number, min: number, max: number, fallback: number): number {
    const num = Number.isFinite(val) && val !== 0 ? val : fallback;
    return Math.min(max, Math.max(min, num));
}

export function getInitialSize(
    maxW: number,
    maxH: number,
    sourceWidth?: number,
    sourceHeight?: number,
    storedWidth?: number,
    storedHeight?: number,
): [number, number] {
    if (sourceWidth && sourceHeight && sourceWidth > 0 && sourceHeight > 0) {
        if (sourceWidth <= maxW && sourceHeight <= maxH) {
            return [sourceWidth, sourceHeight];
        }
        const scale = Math.min(maxW / sourceWidth, maxH / sourceHeight);
        return [Math.round(sourceWidth * scale), Math.round(sourceHeight * scale)];
    }
    return [
        storedWidth ?? DEFAULT_OPTIONS.width,
        storedHeight ?? DEFAULT_OPTIONS.height,
    ];
}

export interface CaptionLayoutEstimate {
    lines: string[];
    lineHeight: number;
    captionHeight: number;
}

/** Word-wraps caption text matching upstream captions/caption.ts layout math. */
export function estimateCaptionLayout(text: string, fontSize: number, width: number): CaptionLayoutEstimate {
    const trimmed = text.trim();
    if (!trimmed) return { lines: [], lineHeight: fontSize * 1.2, captionHeight: 0 };
    const maxWidth = Math.max(20, width - 20);
    const approxCharWidth = fontSize * 0.56;
    const words = trimmed.split(/\s+/);
    const lines: string[] = [];
    let currentLine = "";

    for (const word of words) {
        const testLine = currentLine ? `${currentLine} ${word}` : word;
        if (testLine.length * approxCharWidth > maxWidth && currentLine) {
            lines.push(currentLine);
            currentLine = word;
        } else {
            currentLine = testLine;
        }
    }
    if (currentLine) lines.push(currentLine);

    const lineHeight = fontSize * 1.2;
    const captionHeight = Math.ceil(lines.length * lineHeight + 20);
    return { lines, lineHeight, captionHeight };
}

type Point = [number, number];

function bezierPoint(t: number, start: Point, control: Point, end: Point): Point {
    const x = (1 - t) * (1 - t) * start[0] + 2 * (1 - t) * t * control[0] + t * t * end[0];
    const y = (1 - t) * (1 - t) * start[1] + 2 * (1 - t) * t * control[1] + t * t * end[1];
    return [Math.round(x), Math.round(y)];
}

export interface SpeechbubbleGeometry {
    base1: Point;
    base2: Point;
    tip: Point;
    arcHeight: number;
}

/** Computes speechbubble arc & tip anchor points matching upstream captions/speechbubble.ts. */
export function computeSpeechbubbleGeometry(
    width: number,
    height: number,
    tipX: number,
    tipY: number,
    tipBase: number,
): SpeechbubbleGeometry {
    const start: Point = [0, height * 0.1];
    const control: Point = [width * 0.5, height * 0.2];
    const end: Point = [width, height * 0.1];
    const tipWidth = 0.2;
    const clampedBase = Math.max(0, Math.min(0.8, tipBase));
    return {
        base1: bezierPoint(clampedBase, start, control, end),
        base2: bezierPoint(clampedBase + tipWidth, start, control, end),
        tip: [Math.round(tipX), Math.round(tipY)],
        arcHeight: Math.round(height * 0.15),
    };
}
