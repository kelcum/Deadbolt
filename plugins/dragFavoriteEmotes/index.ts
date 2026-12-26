import { FrecencyStore } from "@api/Stores";
import { EquicordDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

let editor: Equicord.CustomModalHandle | undefined;
let active = false;

async function editFavorites() {
    if (!active || editor) return;
    let order: string[];
    try {
        order = [...(await FrecencyStore.load()).favoriteEmojis.emojis];
    } catch {
        showToast?.("Could not load favorite emotes.", "critical");
        return;
    }
    if (!active || editor) return;
    if (order.length < 2) {
        showToast?.("Favorite at least two emotes to reorder them.", "info");
        return;
    }
    let saving = false;
    let selected = order[0];
    let dragged: string | undefined;
    const positions = order.map((_, i) => i + 1);
    function body(): Equicord.UiNode {
        return {
            type: "stack",
            gap: 6,
            children: [
                { type: "text", text: "Position", color: "muted" },
                { type: "slider", id: "position", value: order.indexOf(selected) + 1, markers: positions, stickToMarkers: true, action: "move" },
                {
                    type: "scroll",
                    height: Math.min(360, order.length * 46),
                    gap: 6,
                    children: order.map((id, i) => ({
                        type: "row",
                        align: "center",
                        gap: 10,
                        paddingX: 8,
                        height: 40,
                        radius: 6,
                        active: selected === id,
                        pressAction: `drag-${i}`,
                        action: `drop-${i}`,
                        children: [
                            { type: "text", text: `≡   ${i + 1}`, color: "muted" },
                            {
                                type: "button",
                                id: `favorite-${i}`,
                                label: /^\d+$/.test(id) ? id : equicord.native.emojiForShortcode?.(id) || `:${id}:`,
                                image: /^\d+$/.test(id) ? `https://cdn.discordapp.com/emojis/${id}.webp?size=48` : undefined,
                                imageSize: 24,
                                active: selected === id,
                                variant: selected === id ? "primary" : "secondary",
                                action: `pick-${i}`,
                            },
                        ],
                    })),
                },
            ],
        };
    }
    const modal = editor = openModal({
        title: "Favorite Emotes",
        body: body(),
        footer: [{ label: "Save", action: "save", variant: "primary" }],
        async onAction(action, value) {
            if (saving) return;
            if (action.startsWith("drag-")) {
                dragged = order[Number(action.slice(5))];
                return;
            }
            const source = dragged;
            dragged = undefined;
            if (action === "save") {
                saving = true;
                try {
                    await equicord.stores.reorderFavoriteEmojis(order);
                    modal.close();
                } catch {
                    saving = false;
                    showToast?.("Could not save favorites. Reopen the list and try again.", "critical");
                }
                return;
            }
            if (action.startsWith("drop-")) {
                const target = order[Number(action.slice(5))];
                if (!source || !target) return;
                selected = source;
                if (source !== target) {
                    order.splice(order.indexOf(source), 1);
                    order.splice(order.indexOf(target), 0, source);
                }
            } else if (action === "move") {
                const index = Number(value) - 1;
                if (!order[index]) return;
                order.splice(order.indexOf(selected), 1);
                order.splice(index, 0, selected);
            } else if (action.startsWith("pick-")) {
                selected = order[Number(action.slice(5))] ?? selected;
            }
            modal.update({ body: body() });
        },
        onClose() { editor = undefined; },
    });
}

definePlugin({
    name: "DragFavoriteEmotes",
    description: "Adds the ability to change the order of your favorite emotes",
    tags: ["Customisation", "Chat", "Emotes"],
    authors: [EquicordDevs.PWall],
    toolboxActions: { "Reorder Favorite Emotes": editFavorites },
    settingsAboutComponent: () => ({ type: "button", id: "reorder", label: "Reorder Favorite Emotes", action: "reorder" }),
    onAboutAction(action) {
        if (action === "reorder") void editFavorites();
    },
    start() { active = true; },
    stop() {
        active = false;
        editor?.close();
        editor = undefined;
    },
});
