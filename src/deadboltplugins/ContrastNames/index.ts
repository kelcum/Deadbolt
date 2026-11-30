/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { definePluginSettings } from "@api/Settings";
import { Devs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";
import { ThemeStore } from "@webpack/common";

const BACKGROUNDS = { light: [255, 255, 255], dark: [26, 26, 30], darker: [18, 18, 20], midnight: [0, 0, 0] } as const;

const settings = definePluginSettings({
    minContrast: {
        type: OptionType.SLIDER,
        description: "Lowest contrast a name may have against the chat background. Higher is easier to read.",
        markers: [2, 3, 4, 4.5],
        default: 3,
        stickToMarkers: false
    }
});

const cache = new Map<string, string>();

function luminance([r, g, b]: readonly number[]) {
    const [lr, lg, lb] = [r, g, b].map(v => {
        const c = v / 255;
        return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
}

function contrast(a: readonly number[], b: readonly number[]) {
    const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
    return (hi + 0.05) / (lo + 0.05);
}

function readable(color: string, theme: keyof typeof BACKGROUNDS, min: number) {
    const hex = /^#([\da-f]{6})$/i.exec(color)?.[1];
    if (!hex) return color;
    const rgb = [0, 2, 4].map(i => parseInt(hex.slice(i, i + 2), 16));
    const bg = BACKGROUNDS[theme];
    if (contrast(rgb, bg) >= min) return color;
    const target = theme === "light" ? 0 : 255;
    for (let t = 0.05; t <= 1; t += 0.05) {
        const mixed = rgb.map(v => Math.round(v + (target - v) * t));
        if (contrast(mixed, bg) >= min) return `#${mixed.map(v => v.toString(16).padStart(2, "0")).join("")}`;
    }
    return theme === "light" ? "#000000" : "#ffffff";
}

export default definePlugin({
    name: "ContrastNames",
    description: "Lightens or darkens role colored names in chat that are hard to read against your theme's background.",
    tags: ["Accessibility", "Appearance"],
    authors: [Devs.K3],
    settings,

    patches: [
        {
            find: '="SYSTEM_TAG"',
            all: true,
            replacement: {
                match: /(?<=null!=\i\?\{color:)\i(?=\}:void 0\}\(\))/,
                replace: "$self.fix($&)"
            }
        }
    ],

    fix(color: string) {
        const theme = ThemeStore.theme in BACKGROUNDS ? ThemeStore.theme : "dark";
        const { minContrast } = settings.store;
        const key = `${theme}:${minContrast}:${color}`;
        let fixed = cache.get(key);
        if (!fixed) {
            fixed = readable(color, theme, minContrast);
            cache.set(key, fixed);
        }
        return fixed;
    }
});
