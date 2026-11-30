/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 k3 and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import * as DataStore from "@api/DataStore";
import { Logger } from "@utils/Logger";

import { notifyBadgesChanged } from "./badgeChanges";

export type RoleKey = "owner" | "contributor" | "plugin_creator";

export interface RoleBadgeEdit {
    name: string;
    subtitle: string;
    detail: string;
    colors: [string, string];
    shimmer: boolean;
    image: string | null;
}

const ROLES_URL = "https://api.xan.gripe/v1/badges/roles";
const CACHE_KEY = "Deadbolt_RoleBadges";
const ROLE_KEYS: readonly string[] = ["owner", "contributor", "plugin_creator"] satisfies RoleKey[];
const COLOR = /^#[0-9a-f]{6}$/;
const IMAGE = /^data:image\/(png|jpeg|gif|webp);base64,[A-Za-z0-9+/]+=*$/;

const logger = new Logger("RoleBadges");

let edits: Partial<Record<RoleKey, RoleBadgeEdit>> = {};

export const roleEdit = (key: RoleKey) => edits[key];

const text = (v: unknown, max: number) => typeof v === "string" ? v.slice(0, max) : "";

function parse(raw: unknown) {
    const out: Partial<Record<RoleKey, RoleBadgeEdit>> = {};
    if (!raw || typeof raw !== "object") return out;
    for (const [key, v] of Object.entries(raw)) {
        if (!ROLE_KEYS.includes(key) || !v || typeof v !== "object") continue;
        const { name, subtitle, detail, colors, shimmer, image } = v as Record<string, unknown>;
        if (typeof name !== "string" || !name || !Array.isArray(colors) || colors.length !== 2 || !colors.every(c => typeof c === "string" && COLOR.test(c))) continue;
        out[key as RoleKey] = {
            name: name.slice(0, 40),
            subtitle: text(subtitle, 80),
            detail: text(detail, 160),
            colors: [colors[0], colors[1]],
            shimmer: shimmer !== false,
            image: typeof image === "string" && IMAGE.test(image) ? image : null,
        };
    }
    return out;
}

let loading: Promise<void> | null = null;

async function load(apply: () => void) {
    if (!Object.keys(edits).length) {
        const cached = await DataStore.get(CACHE_KEY).catch(() => undefined);
        edits = parse(cached);
        if (Object.keys(edits).length) {
            apply();
            notifyBadgesChanged();
        }
    }
    const res = await fetch(ROLES_URL, { cache: "no-cache" });
    if (!res.ok) throw new Error(`${ROLES_URL}: ${res.status}`);
    const { roles } = await res.json();
    const next = parse(roles);
    if (JSON.stringify(next) === JSON.stringify(edits)) return;
    edits = next;
    apply();
    notifyBadgesChanged();
    await DataStore.set(CACHE_KEY, edits);
}

export function loadRoleBadges(apply: () => void) {
    loading ??= load(apply)
        .catch(e => logger.warn("Couldn't load the role badge edits, keeping the current ones", e))
        .finally(() => loading = null);
    return loading;
}
