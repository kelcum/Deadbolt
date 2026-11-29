/*
 * Deadbolt, a Discord client mod
 * Copyright (c) 2026 dxcoy
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

import { definePluginSettings } from "@api/Settings";
import definePlugin, { OptionType } from "@utils/types";
import { findByPropsLazy } from "@webpack";

const ChannelActions = findByPropsLazy("closePrivateChannel");

const settings = definePluginSettings({
    confirmClose: {
        type: OptionType.BOOLEAN,
        description: "Ask for confirmation before bulk closing DMs.",
        default: true
    },
    closeDelay: {
        type: OptionType.SLIDER,
        description: "Delay between closing each DM (ms). Higher is safer against rate limits.",
        markers: [150, 250, 350, 500, 750, 1000],
        default: 350
    }
});

// Discord DM rows look like: data-list-item-id="private-channels-uid8_123456789012345678"
const ROW_SELECTOR = '[data-list-item-id^="private-channels"]';
const ID_REGEX = /(\d{15,22})$/;
const CLASS_SELECTED = "vc-deadbolt-selected";

const selected = new Set<string>();

let styleEl: HTMLStyleElement | null = null;
let boxEl: HTMLDivElement | null = null;
let barEl: HTMLDivElement | null = null;
let observer: MutationObserver | null = null;

let dragging = false;
let startX = 0, startY = 0, curX = 0, curY = 0;
let moved = false;
let scroller: HTMLElement | null = null;
let rafId = 0;
let suppressNextClick = false;

const sleep = (ms: number) => new Promise(r => setTimeout(r, ms));

function getRowId(row: Element): string | null {
    const raw = row.getAttribute("data-list-item-id");
    const m = raw && ID_REGEX.exec(raw);
    return m ? m[1] : null;
}

function findScroller(from: Element): HTMLElement | null {
    let el: HTMLElement | null = from as HTMLElement;
    while (el) {
        const oy = getComputedStyle(el).overflowY;
        if ((oy === "auto" || oy === "scroll") && el.scrollHeight > el.clientHeight) return el;
        el = el.parentElement;
    }
    return null;
}

function applyHighlights() {
    document.querySelectorAll(ROW_SELECTOR).forEach(row => {
        const id = getRowId(row);
        row.classList.toggle(CLASS_SELECTED, !!id && selected.has(id));
    });
}

function updateBar() {
    if (!barEl) return;
    if (selected.size === 0) {
        barEl.style.display = "none";
        return;
    }
    barEl.style.display = "flex";
    (barEl.querySelector(".vc-ds-count") as HTMLElement).textContent = `${selected.size} selected`;
}

function setSelection(changed = true) {
    applyHighlights();
    if (changed) updateBar();
}

function clearSelection() {
    selected.clear();
    setSelection();
}

function updateBox() {
    if (!boxEl) return;
    const x = Math.min(startX, curX), y = Math.min(startY, curY);
    const w = Math.abs(curX - startX), h = Math.abs(curY - startY);
    Object.assign(boxEl.style, {
        display: "block",
        left: x + "px", top: y + "px",
        width: w + "px", height: h + "px"
    });
}

function intersectRows() {
    const x1 = Math.min(startX, curX), x2 = Math.max(startX, curX);
    const y1 = Math.min(startY, curY), y2 = Math.max(startY, curY);
    let changed = false;
    document.querySelectorAll(ROW_SELECTOR).forEach(row => {
        const r = row.getBoundingClientRect();
        if (r.width === 0 || r.height === 0) return;
        const hit = r.left < x2 && r.right > x1 && r.top < y2 && r.bottom > y1;
        if (!hit) return;
        const id = getRowId(row);
        if (id && !selected.has(id)) {
            selected.add(id);
            changed = true;
        }
    });
    if (changed) setSelection();
}

function loop() {
    if (!dragging) return;
    if (moved) {
        // auto-scroll near the edges of the list
        if (scroller) {
            const r = scroller.getBoundingClientRect();
            const edge = 40;
            if (curY < r.top + edge) scroller.scrollTop -= 12;
            else if (curY > r.bottom - edge) scroller.scrollTop += 12;
        }
        updateBox();
        intersectRows();
    }
    rafId = requestAnimationFrame(loop);
}

function onMouseDown(e: MouseEvent) {
    // CTRL+click toggles a single DM
    const row = (e.target as Element)?.closest?.(ROW_SELECTOR);
    if (row && e.ctrlKey && e.button === 0) {
        const id = getRowId(row);
        if (id) {
            selected.has(id) ? selected.delete(id) : selected.add(id);
            setSelection();
            suppressNextClick = true;
            e.preventDefault();
            e.stopPropagation();
        }
        return;
    }

    // SHIFT+drag starts the selection box
    if (!e.shiftKey || e.button !== 0) return;
    const anchor = (e.target as Element)?.closest?.(ROW_SELECTOR)
        ?? (e.target as Element)?.closest?.('[data-list-id^="private-channels"]');
    if (!anchor) return;

    scroller = findScroller(anchor);
    dragging = true;
    moved = false;
    startX = curX = e.clientX;
    startY = curY = e.clientY;
    e.preventDefault();
    e.stopPropagation();
    rafId = requestAnimationFrame(loop);
}

function onMouseMove(e: MouseEvent) {
    if (!dragging) return;
    curX = e.clientX;
    curY = e.clientY;
    if (!moved && (Math.abs(curX - startX) > 4 || Math.abs(curY - startY) > 4)) moved = true;
    e.preventDefault();
}

function onMouseUp() {
    if (!dragging) return;
    dragging = false;
    cancelAnimationFrame(rafId);
    if (boxEl) boxEl.style.display = "none";
    if (moved) suppressNextClick = true;
}

function onClick(e: MouseEvent) {
    if (suppressNextClick) {
        suppressNextClick = false;
        e.preventDefault();
        e.stopPropagation();
    }
}

function onKeyDown(e: KeyboardEvent) {
    if (e.key === "Escape" && selected.size) clearSelection();
}

async function closeSelected() {
    const ids = [...selected];
    if (!ids.length) return;
    if (settings.store.confirmClose && !confirm(`Close ${ids.length} DM${ids.length === 1 ? "" : "s"}? (This only hides them from your list.)`)) return;

    for (const id of ids) {
        try {
            ChannelActions.closePrivateChannel(id);
        } catch (err) {
            console.error("[Deadbolt] failed to close", id, err);
        }
        selected.delete(id);
        setSelection();
        await sleep(settings.store.closeDelay); // be gentle with rate limits
    }
    clearSelection();
}

function buildUI() {
    styleEl = document.createElement("style");
    styleEl.textContent = `
        .${CLASS_SELECTED} {
            background: rgba(88, 101, 242, 0.35) !important;
            outline: 1px solid rgba(88, 101, 242, 0.9);
            border-radius: 6px;
        }
        #vc-deadbolt-box {
            position: fixed; display: none; z-index: 99999; pointer-events: none;
            background: rgba(88, 101, 242, 0.18);
            border: 1px solid rgba(88, 101, 242, 0.9);
        }
        #vc-deadbolt-bar {
            position: fixed; left: 50%; bottom: 24px; transform: translateX(-50%);
            z-index: 99999; display: none; align-items: center; gap: 8px;
            padding: 8px 12px; border-radius: 8px;
            background: var(--background-floating, #111214);
            color: var(--text-normal, #fff);
            box-shadow: 0 4px 16px rgba(0,0,0,.5);
            font-size: 14px;
        }
        #vc-deadbolt-bar button {
            border: none; border-radius: 4px; padding: 6px 12px; cursor: pointer;
            color: #fff; background: var(--brand-500, #5865f2); font-weight: 500;
        }
        #vc-deadbolt-bar button.danger { background: var(--status-danger, #da373c); }
        #vc-deadbolt-bar button.ghost { background: transparent; color: var(--text-muted, #b5bac1); }
    `;
    document.head.appendChild(styleEl);

    boxEl = document.createElement("div");
    boxEl.id = "vc-deadbolt-box";
    document.body.appendChild(boxEl);

    barEl = document.createElement("div");
    barEl.id = "vc-deadbolt-bar";
    barEl.innerHTML = `
        <span class="vc-ds-count"></span>
        <button class="danger" data-act="close">Close DMs</button>
        <button class="ghost" data-act="clear">Clear</button>
        <span style="opacity:.5;font-size:11px">Deadbolt · made by dxcoy</span>
    `;
    barEl.addEventListener("click", e => {
        const act = (e.target as HTMLElement).getAttribute("data-act");
        if (act === "close") closeSelected();
        else if (act === "clear") clearSelection();
    });
    document.body.appendChild(barEl);
}

export default definePlugin({
    name: "Multi-select",
    description: "Shift+drag over the DM list (or Ctrl+click) to select multiple DMs, then bulk close them. Made by dxcoy.",
    tags: ["Chat", "Utility"],
    authors: [{ name: "dxcoy", id: 720465317226086413n }],
    settings,

    start() {
        buildUI();
        document.addEventListener("mousedown", onMouseDown, true);
        document.addEventListener("mousemove", onMouseMove, true);
        document.addEventListener("mouseup", onMouseUp, true);
        document.addEventListener("click", onClick, true);
        document.addEventListener("keydown", onKeyDown, true);

        // the DM list is virtualized, so re-apply highlights whenever rows re-render
        observer = new MutationObserver(() => applyHighlights());
        observer.observe(document.body, { childList: true, subtree: true });
    },

    stop() {
        document.removeEventListener("mousedown", onMouseDown, true);
        document.removeEventListener("mousemove", onMouseMove, true);
        document.removeEventListener("mouseup", onMouseUp, true);
        document.removeEventListener("click", onClick, true);
        document.removeEventListener("keydown", onKeyDown, true);
        observer?.disconnect();
        cancelAnimationFrame(rafId);
        selected.clear();
        applyHighlights();
        styleEl?.remove();
        boxEl?.remove();
        barEl?.remove();
        styleEl = boxEl = barEl = null;
    }
});
