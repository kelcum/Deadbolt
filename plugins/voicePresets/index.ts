import * as DataStore from "@api/DataStore";
import { UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { setInputDevice, setInputVolume, setOutputDevice, setOutputVolume, setVoiceProcessing } from "@utils/native";
import definePlugin from "@utils/types";
import { getVoiceSettings, type VoiceSettings } from "@utils/voiceSettings";

interface VoicePreset {
    name: string;
    input: string;
    output: string;
    inputVolume: number;
    outputVolume: number;
    echo: boolean;
    noise: boolean;
    gain: boolean;
    krisp: boolean;
}

const LIMIT = 16;
const LABELS = {
    input: "microphone",
    output: "speaker",
    inputVolume: "input volume",
    outputVolume: "output volume",
    echo: "echo cancellation",
    noise: "noise suppression",
    gain: "automatic gain",
    krisp: "Krisp",
} as const;
const PARTS = Object.keys(LABELS) as (keyof typeof LABELS)[];

let modal: Equicord.CustomModalHandle | undefined;
let account: string | undefined;
let items: VoicePreset[] = [];
let name = "";
let status = "";
let busy = false;
let confirming: string | null = null;

const key = (userId: string) => `zot:VoicePresets:${userId}`;
const userId = () => UserStore.getCurrentUser()?.id;
const wait = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));

function capture(title: string, voice: VoiceSettings | null): VoicePreset {
    const { inputDevice, outputDevice, inputVolume, outputVolume, echoCancellation, noiseSuppression, automaticGainControl, noiseCancellation } = voice ?? {};
    if (
        inputDevice === undefined || outputDevice === undefined || inputVolume === undefined || outputVolume === undefined
        || echoCancellation === undefined || noiseSuppression === undefined || automaticGainControl === undefined || noiseCancellation === undefined
    ) throw new Error("Could not read your voice settings.");
    return { name: title, input: inputDevice, output: outputDevice, inputVolume, outputVolume, echo: echoCancellation, noise: noiseSuppression, gain: automaticGainControl, krisp: noiseCancellation };
}

function different(preset: VoicePreset, current: VoicePreset) {
    return PARTS.filter(part => preset[part] !== undefined && preset[part] !== current[part]);
}

function restore(preset: VoicePreset, current: VoicePreset) {
    const changed = different(preset, current);
    if (changed.includes("input")) setInputDevice?.(preset.input);
    if (changed.includes("output")) setOutputDevice?.(preset.output);
    if (changed.includes("inputVolume")) setInputVolume?.(preset.inputVolume);
    if (changed.includes("outputVolume")) setOutputVolume?.(preset.outputVolume);
    if (changed.some(part => part === "echo" || part === "noise" || part === "gain" || part === "krisp")) setVoiceProcessing?.({
        echoCancellation: preset.echo,
        noiseSuppression: preset.noise,
        automaticGainControl: preset.gain,
        noiseCancellation: preset.krisp,
    });
}

function render(): Equicord.UiNode {
    return {
        type: "stack",
        gap: 12,
        children: [
            { type: "text", text: "Save your current microphone, speaker, volume and processing settings. Does not change mute, deafen or join calls.", color: "muted" },
            { type: "input", id: "preset-name", value: name, placeholder: "Preset name", action: "name" },
            { type: "button", id: "preset-save", label: "Save current settings", size: "small", disabled: busy || !name.trim(), action: "save" },
            {
                type: "scroll",
                maxHeight: 360,
                gap: 8,
                children: items.map((preset, index): Equicord.UiNode => ({
                    type: "card",
                    bordered: true,
                    padding: 12,
                    gap: 8,
                    children: [
                        { type: "text", text: preset.name, weight: 600 },
                        { type: "text", text: `Input ${Math.round(preset.inputVolume)} · Output ${Math.round(preset.outputVolume)} · Noise suppression ${preset.noise ? "on" : "off"}`, size: 12, color: "muted" },
                        {
                            type: "row",
                            gap: 8,
                            children: [
                                { type: "button", id: `apply-${index}`, label: confirming === preset.name ? "Confirm apply" : "Apply", size: "small", disabled: busy, action: `apply:${index}` },
                                { type: "button", id: `remove-${index}`, label: "Remove", size: "small", variant: "danger_secondary", disabled: busy, action: `remove:${index}` },
                            ],
                        },
                    ],
                })),
            },
            { type: "text", text: busy ? "Loading…" : status, size: 12, color: "muted" },
        ],
    };
}

function draw() {
    modal?.update({ body: render() });
}

async function run(task: (owner: string) => Promise<string>, failure: string) {
    const owner = account;
    if (busy || !owner) return;
    if (userId() !== owner) return void modal?.close();
    busy = true;
    draw();
    try {
        status = await task(owner);
    } catch (error) {
        status = error instanceof Error && error.message ? error.message : failure;
    }
    busy = false;
    draw();
}

const load = () => run(async owner => {
    items = await DataStore.get<VoicePreset[]>(key(owner)) ?? [];
    return "";
}, "Could not read presets.");

const save = () => run(async owner => {
    const title = name.trim().slice(0, 40);
    const preset = capture(title, await getVoiceSettings());
    if (userId() !== owner) throw new Error("Account changed.");
    const stored = await DataStore.get<VoicePreset[]>(key(owner)) ?? [];
    if (stored.length >= LIMIT && !stored.some(p => p.name === title)) throw new Error("Preset limit reached.");
    items = [preset, ...stored.filter(p => p.name !== title)];
    await DataStore.set(key(owner), items);
    name = "";
    return "Saved current voice settings.";
}, "Could not save.");

const remove = (title: string) => run(async owner => {
    items = (await DataStore.get<VoicePreset[]>(key(owner)) ?? []).filter(p => p.name !== title);
    await DataStore.set(key(owner), items);
    return "Preset removed.";
}, "Could not remove preset.");

const apply = (preset: VoicePreset) => run(async owner => {
    const before = capture(preset.name, await getVoiceSettings());
    if (userId() !== owner) throw new Error("Account changed.");
    restore(preset, before);
    await wait(1000);
    const skipped = different(preset, capture(preset.name, await getVoiceSettings())).map(part => LABELS[part]);
    return skipped.length ? `Some settings did not change: ${skipped.join(", ")}. Check Voice & Video settings.` : "Applied all saved settings.";
}, "Could not apply the preset. Some settings may have changed.");

function onAction(action: string, value?: string) {
    const [kind, index] = action.split(":");
    if (kind === "close") return void modal?.close();
    if (kind === "name") {
        name = (value ?? "").slice(0, 40);
        return draw();
    }
    if (kind === "save") {
        if (name.trim()) save();
        return;
    }
    const preset = items[Number(index)];
    if (!preset) return;
    if (kind === "remove") remove(preset.name);
    if (kind === "apply") {
        if (confirming !== preset.name) {
            confirming = preset.name;
            status = "Applying can change your live audio devices and processing. Click Confirm apply to continue.";
            return draw();
        }
        confirming = null;
        apply(preset);
    }
}

function open() {
    modal?.close();
    account = userId();
    if (!account) return;
    items = [];
    name = "";
    status = "";
    confirming = null;
    modal = openModal({
        title: "Voice presets",
        size: "md",
        body: render(),
        footer: [{ id: "close", label: "Close", variant: "secondary", action: "close" }],
        onAction,
        onClose() {
            modal = undefined;
        },
    });
    load();
}

definePlugin({
    name: "VoicePresets",
    description: "Save and restore named voice device, volume and audio processing presets without joining calls or changing mute state.",
    authors: [DeadboltDevs.Zot],
    tags: ["Voice", "Utility"],

    toolboxActions: { "Voice presets": open },
    settingsAboutComponent: () => ({ type: "button", id: "open-voice-presets", label: "Open voice presets", action: "open" }),
    onAboutAction(action) {
        if (action === "open") open();
    },

    stop() {
        modal?.close();
    },
});
