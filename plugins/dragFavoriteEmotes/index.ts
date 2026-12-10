const { definePlugin, dataStore, ui, stores, messages, native } = equicord;

const STORE_KEY = "DragFavoriteEmotes_order";

let favoriteOrder: string[] = [];
let active = false;
const cleanups: (() => void)[] = [];

function normalizeEmoteToken(raw: string): string {
    const trimmed = raw.trim();
    const customMatch = /^<a?:([a-zA-Z0-9_]+):(\d{17,20})>$/.exec(trimmed);
    if (customMatch) return trimmed;
    return trimmed;
}

function persistOrder(): void {
    void dataStore.set(STORE_KEY, favoriteOrder);
}

function reorderBefore(source: string, target: string): boolean {
    if (source === target) return false;
    const sourceIndex = favoriteOrder.findIndex(e => e === source);
    const targetIndex = favoriteOrder.findIndex(e => e === target);
    if (sourceIndex === -1 || targetIndex === -1) return false;
    // Matches upstream DragFavoriteEmotes index adjustment on drag-and-drop
    const finalIndex = targetIndex < sourceIndex ? targetIndex : targetIndex - 1;
    if (sourceIndex === finalIndex) return false;
    favoriteOrder.splice(sourceIndex, 1);
    favoriteOrder.splice(finalIndex, 0, source);
    persistOrder();
    return true;
}

function moveToPosition(sourceIndex: number, destIndex: number): boolean {
    if (sourceIndex < 0 || sourceIndex >= favoriteOrder.length) return false;
    const clamped = Math.max(0, Math.min(favoriteOrder.length - 1, destIndex));
    if (sourceIndex === clamped) return false;
    const [item] = favoriteOrder.splice(sourceIndex, 1);
    favoriteOrder.splice(clamped, 0, item);
    persistOrder();
    return true;
}

function findEmoteIndex(query: string): number {
    if (/^\d+$/.test(query)) {
        const asIdx = Number(query) - 1;
        if (asIdx >= 0 && asIdx < favoriteOrder.length) return asIdx;
    }
    const lower = query.toLowerCase();
    return favoriteOrder.findIndex(e => e === query || e.toLowerCase().includes(lower));
}

function showOrderModal(): void {
    if (!favoriteOrder.length) {
        ui.modals.alert(
            "DragFavoriteEmotes",
            "No favorite emotes ordered yet.\nUse /favemotes add <emote> and /favemotes move <from> <to> to manage your order.",
        );
        return;
    }
    const lines = favoriteOrder.map((e, i) => `${i + 1}. ${e}`).join("\n");
    ui.modals.confirm({
        title: `Favorite Emotes Order (${favoriteOrder.length})`,
        body: `${lines}\n\nUse /favemotes move <source> <target|pos> or /favemotes swap <a> <b> to reorder.`,
        confirmText: "Copy List",
        onConfirm() {
            native.copyToClipboard?.(favoriteOrder.join(" "));
            native.showToast?.("Copied favorite emotes list.", "success");
        },
    });
}

definePlugin({
    name: "DragFavoriteEmotes",
    description: "Adds the ability to change the order of your favorite emotes",
    tags: ["Customisation", "Chat", "Emotes"],
    authors: [{ name: "PWall", id: "0" }],

    async start() {
        active = true;
        const saved = await dataStore.get<string[]>(STORE_KEY);
        if (!active) return;
        favoriteOrder = Array.isArray(saved) ? saved.filter((e): e is string => typeof e === "string" && e.trim().length > 0) : [];

        while (cleanups.length) cleanups.pop()?.();
        cleanups.push(
            ui.contextMenus.add("expression-picker", {
                id: "drag-favorite-emotes-reorder",
                label: "Reorder Favorite Emotes",
                icon: "icons/ArrowsUpDown.svg",
                onClick(event) {
                    const value = typeof event.value === "string" ? event.value.trim() : "";
                    if (value) {
                        const tok = normalizeEmoteToken(value);
                        if (!favoriteOrder.includes(tok)) {
                            favoriteOrder.push(tok);
                            persistOrder();
                            native.showToast?.(`Added ${tok} at position #${favoriteOrder.length}.`, "success");
                            return;
                        }
                    }
                    showOrderModal();
                },
            }),
            ui.contextMenus.add("message", {
                id: "drag-favorite-emotes-add",
                label: "Add Emotes to Favorite Order",
                icon: "icons/Star.svg",
                onClick(event) {
                    const msg = event.channelId && event.messageId
                        ? stores.message(event.channelId, event.messageId)
                        : undefined;
                    const content = typeof msg?.content === "string" ? msg.content : "";
                    const matches = content.match(/<a?:[a-zA-Z0-9_]+:\d{17,20}>/g) ?? [];
                    let added = 0;
                    for (const em of matches) {
                        if (!favoriteOrder.includes(em)) {
                            favoriteOrder.push(em);
                            added++;
                        }
                    }
                    if (added > 0) {
                        persistOrder();
                        native.showToast?.(`Added ${added} custom emote${added === 1 ? "" : "s"} to favorite order.`, "success");
                    } else {
                        showOrderModal();
                    }
                },
            }),
        );
    },

    stop() {
        active = false;
        while (cleanups.length) cleanups.pop()?.();
    },

    commands: [
        {
            name: "favemotes",
            description: "View and reorder your favorite emotes",
            usage: "/favemotes <list | add <emote> | move <source> <target|pos> | swap <a> <b> | remove <emote|pos> | clear>",
            execute(ctx) {
                const sub = (ctx.args[0] || "list").toLowerCase();
                if (sub === "list") {
                    if (!favoriteOrder.length) {
                        messages.sendBotMessage(ctx.channelId, "No favorite emotes ordered yet. Use /favemotes add <emote>.");
                    } else {
                        messages.sendBotMessage(
                            ctx.channelId,
                            `Favorite emotes order (${favoriteOrder.length}):\n${favoriteOrder.map((e, i) => `${i + 1}. ${e}`).join("\n")}`,
                        );
                    }
                    return { cancel: true };
                }
                if (sub === "add") {
                    const raw = ctx.args.slice(1).join(" ").trim();
                    if (!raw) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /favemotes add <emote>");
                        return { cancel: true };
                    }
                    const tok = normalizeEmoteToken(raw);
                    if (favoriteOrder.includes(tok)) {
                        messages.sendBotMessage(ctx.channelId, `${tok} is already in your favorite emotes order (#${favoriteOrder.indexOf(tok) + 1}).`);
                    } else {
                        favoriteOrder.push(tok);
                        persistOrder();
                        messages.sendBotMessage(ctx.channelId, `Added ${tok} at position #${favoriteOrder.length}.`);
                    }
                    return { cancel: true };
                }
                if (sub === "move") {
                    const srcArg = ctx.args[1];
                    const dstArg = ctx.args[2];
                    if (!srcArg || !dstArg) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /favemotes move <source|pos> <target|pos>");
                        return { cancel: true };
                    }
                    const srcIdx = findEmoteIndex(srcArg);
                    if (srcIdx === -1) {
                        messages.sendBotMessage(ctx.channelId, `Emote not found in order: ${srcArg}`);
                        return { cancel: true };
                    }
                    if (/^\d+$/.test(dstArg)) {
                        const dstPos = Number(dstArg) - 1;
                        const moved = moveToPosition(srcIdx, dstPos);
                        messages.sendBotMessage(ctx.channelId, moved ? `Moved emote to position #${Math.max(1, Math.min(favoriteOrder.length, Number(dstArg)))}.` : "Order unchanged.");
                    } else {
                        const dstIdx = findEmoteIndex(dstArg);
                        if (dstIdx === -1) {
                            messages.sendBotMessage(ctx.channelId, `Target emote not found: ${dstArg}`);
                            return { cancel: true };
                        }
                        const moved = reorderBefore(favoriteOrder[srcIdx], favoriteOrder[dstIdx]);
                        messages.sendBotMessage(ctx.channelId, moved ? "Reordered favorite emotes." : "Order unchanged.");
                    }
                    return { cancel: true };
                }
                if (sub === "swap") {
                    const aIdx = findEmoteIndex(ctx.args[1] || "");
                    const bIdx = findEmoteIndex(ctx.args[2] || "");
                    if (aIdx === -1 || bIdx === -1 || aIdx === bIdx) {
                        messages.sendBotMessage(ctx.channelId, "Usage: /favemotes swap <posA|emoteA> <posB|emoteB>");
                        return { cancel: true };
                    }
                    const tmp = favoriteOrder[aIdx];
                    favoriteOrder[aIdx] = favoriteOrder[bIdx];
                    favoriteOrder[bIdx] = tmp;
                    persistOrder();
                    messages.sendBotMessage(ctx.channelId, `Swapped #${aIdx + 1} and #${bIdx + 1}.`);
                    return { cancel: true };
                }
                if (sub === "remove") {
                    const idx = findEmoteIndex(ctx.args.slice(1).join(" ").trim());
                    if (idx === -1) {
                        messages.sendBotMessage(ctx.channelId, "Emote not found in favorite order.");
                    } else {
                        const [removed] = favoriteOrder.splice(idx, 1);
                        persistOrder();
                        messages.sendBotMessage(ctx.channelId, `Removed ${removed} from favorite order.`);
                    }
                    return { cancel: true };
                }
                if (sub === "clear") {
                    favoriteOrder = [];
                    persistOrder();
                    messages.sendBotMessage(ctx.channelId, "Cleared favorite emotes order.");
                    return { cancel: true };
                }
                messages.sendBotMessage(ctx.channelId, "Usage: /favemotes <list|add|move|swap|remove|clear>");
                return { cancel: true };
            },
        },
    ],
});
