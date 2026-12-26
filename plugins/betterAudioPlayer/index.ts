import { createAudioPlayer } from "@api/AudioPlayer";
import { addMessageAccessory, removeMessageAccessory } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";
import { getContextMessage } from "../viewRaw/messageContext";

let normalizing = false;

function parseHexToRgb(raw: string): [number, number, number] | null {
    const clean = raw.trim().replace(/^#/, "");
    if (/^[0-9a-f]{3}$/i.test(clean)) {
        return [
            parseInt(clean[0] + clean[0], 16),
            parseInt(clean[1] + clean[1], 16),
            parseInt(clean[2] + clean[2], 16),
        ];
    }
    if (/^[0-9a-f]{6}$/i.test(clean)) {
        return [
            parseInt(clean.slice(0, 2), 16),
            parseInt(clean.slice(2, 4), 16),
            parseInt(clean.slice(4, 6), 16),
        ];
    }
    return null;
}

function validateColor(value: string, key: "oscilloscopeColor" | "spectrographColor", fallback: string): void {
    if (normalizing) return;
    const trimmed = String(value ?? "").trim();
    const rgbMatch = trimmed.match(/^(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})$/);
    if (rgbMatch) {
        const nums = [Number(rgbMatch[1]), Number(rgbMatch[2]), Number(rgbMatch[3])];
        if (nums.every(n => n >= 0 && n <= 255)) return;
    }

    const fromHex = parseHexToRgb(trimmed);
    if (fromHex) {
        normalizing = true;
        try {
            settings.store[key] = `${fromHex[0]}, ${fromHex[1]}, ${fromHex[2]}`;
        } finally {
            normalizing = false;
        }
        return;
    }

    showToast?.(`Invalid color format for ${key}, use "R, G, B" or "#RRGGBB"`, "critical");
    normalizing = true;
    try {
        settings.store[key] = fallback;
    } finally {
        normalizing = false;
    }
}

const settings = definePluginSettings({
    oscilloscope: {
        type: OptionType.BOOLEAN,
        description: "Enable oscilloscope visualizer.",
        default: true,
    },
    spectrograph: {
        type: OptionType.BOOLEAN,
        description: "Enable spectrograph visualizer.",
        default: true,
    },
    oscilloscopeSolidColor: {
        type: OptionType.BOOLEAN,
        description: "Use a solid color for the oscilloscope.",
        default: false,
    },
    oscilloscopeColor: {
        type: OptionType.STRING,
        description: "Color for the oscilloscope (R, G, B or #hex).",
        default: "255, 255, 255",
        onChange: value => validateColor(value, "oscilloscopeColor", "255, 255, 255"),
    },
    spectrographSolidColor: {
        type: OptionType.BOOLEAN,
        description: "Use a solid color for the spectrograph.",
        default: false,
    },
    spectrographColor: {
        type: OptionType.STRING,
        description: "Color for the spectrograph (R, G, B or #hex).",
        default: "33, 150, 243",
        onChange: value => validateColor(value, "spectrographColor", "33, 150, 243"),
    },
});

let current: { close(): void; } | undefined;
let request = 0;

function audioFiles(message: Record<string, any> | undefined) {
    const files: Record<string, any>[] = Array.isArray(message?.attachments) ? message.attachments : [];
    return files.filter(file => file?.id && /^https:\/\//i.test(file.url) && (
        /^audio\//i.test(file.content_type) || /\.(mp3|wav|ogg|m4a|flac|opus)$/i.test(file.filename)
    ));
}

function trace(samples: number[], spectrum: boolean): Equicord.UiNode {
    const prefs = settings.store;
    const solid = spectrum ? prefs.spectrographSolidColor : prefs.oscilloscopeSolidColor;
    const raw = spectrum ? prefs.spectrographColor : prefs.oscilloscopeColor;
    const rgb = parseHexToRgb(raw) ?? raw.split(",").map(Number);
    const columns: Equicord.UiNode[] = [];
    let previous = 32;
    for (let i = 0; i < 64; i++) {
        let height = 0;
        let offset = 0;
        if (spectrum) {
            const step = 2 * Math.PI * (i + 1) / samples.length;
            let real = 0, imaginary = 0;
            for (let j = 0; j < samples.length; j++) {
                const sample = samples[j] / 32768;
                real += sample * Math.cos(step * j);
                imaginary -= sample * Math.sin(step * j);
            }
            height = Math.min(64, 16 * Math.log1p(Math.hypot(real, imaginary)));
        } else {
            const y = 32 - samples[i * 2] / 1024;
            offset = Math.min(previous, y);
            height = Math.abs(y - previous);
            previous = y;
        }
        const color = solid ? rgb : [i * 4, 176, 255 - i * 2];
        const background = "#" + color.map(n => Math.round(n).toString(16).padStart(2, "0")).join("");
        columns.push({
            type: "stack", width: 5, height: 64, gap: 0, justify: spectrum ? "end" : "start",
            children: [
                ...(offset > 0 ? [{ type: "stack" as const, height: offset, children: [] }] : []),
                { type: "stack", height: Math.max(height, 2), width: spectrum ? 4 : 5, background, children: [] },
            ],
        });
    }
    return { type: "row", justify: "center", gap: 0, children: columns };
}

definePlugin({
    name: "BetterAudioPlayer",
    description: "Adds a spectrograph and oscilloscope to audio attachments.",
    tags: ["Appearance", "Media", "Voice"],
    authors: [Devs.creations],
    settings,

    start() {
        addMessageAccessory("BetterAudioPlayer", ({ message, channelId, messageId }) => {
            if (!settings.store.oscilloscope && !settings.store.spectrograph) return null;
            const files = audioFiles(message);
            if (!files.length) return null;
            return {
                type: "row", wrap: true, gap: 4,
                children: files.map(file => ({
                    type: "button", id: "visualize-" + file.id, icon: "icons/Play.svg",
                    label: files.length === 1 ? "Play with Visualizer" : file.filename,
                    action: `${channelId}:${messageId}:${file.id}`, size: "small", variant: "secondary",
                })),
            };
        }, undefined, async event => {
            const [channelId, messageId, id] = (event.action ?? "").split(":");
            if (!id) return;
            const ticket = ++request;
            const message = await getContextMessage({ channelId, messageId });
            const file = audioFiles(message).find(item => item.id === id);
            if (!file || ticket !== request) return;
            current?.close();
            let paused = false;
            let timer: number | undefined;
            function dispose() {
                clearTimeout(timer);
                player.delete();
                if (current === session) current = undefined;
            }
            const session = {
                close() {
                    dispose();
                    modal.close();
                },
            };
            const player = createAudioPlayer(file.url, {
                analyze: true,
                onEnded() {
                    if (current === session) session.close();
                },
                onError() {
                    if (current !== session) return;
                    session.close();
                    showToast?.("Could not play this attachment.", "danger");
                },
            });
            const modal = openModal({
                title: file.filename || "Audio",
                body: { type: "text", text: "Loading..." },
                footer: [{ action: "toggle", label: "Pause" }],
                onAction(action) {
                    if (action !== "toggle") return;
                    paused = !paused;
                    if (paused) player.pause();
                    else player.play();
                    modal.update({ footer: [{ action: "toggle", label: paused ? "Resume" : "Pause" }] });
                },
                onClose: dispose,
            });
            current = session;
            player.play();
            async function draw() {
                if (current !== session) return;
                if (!paused) {
                    const samples = await player.samples?.catch(() => null);
                    if (current !== session) return;
                    if (!samples) {
                        modal.update({ body: { type: "text", text: "No samples available. Compressed audio requires FFmpeg." } });
                        return;
                    }
                    const children: Equicord.UiNode[] = [];
                    if (settings.store.oscilloscope) children.push(trace(samples, false));
                    if (settings.store.spectrograph) children.push(trace(samples, true));
                    modal.update({ body: { type: "stack", gap: 8, children } });
                }
                timer = setTimeout(draw, 66);
            }
            void draw();
        });
    },
    stop() {
        request++;
        current?.close();
        current = undefined;
        removeMessageAccessory("BetterAudioPlayer");
    },
});
