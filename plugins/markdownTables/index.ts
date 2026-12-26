import { addMessageAccessory, refreshMessageAccessories, removeMessageAccessory } from "@api/MessageAccessories";
import { definePluginSettings } from "@api/Settings";
import { EquicordDevs } from "@utils/constants";
import definePlugin, { OptionType } from "@utils/types";

import { parseTables } from "./parser";

const raw = new Set<string>();

const settings = definePluginSettings({
    hideToggle: {
        type: OptionType.BOOLEAN,
        default: true,
        description: "Hide the Table/Raw toggle and always show rendered tables.",
        onChange() {
            raw.clear();
            refreshMessageAccessories();
        },
    },
});

definePlugin({
    name: "MarkdownTables",
    description: "Render GitHub-style markdown tables in Discord messages.",
    tags: ["Chat", "Appearance"],
    authors: [EquicordDevs.yafyx],
    settings,
    start() {
        addMessageAccessory("MarkdownTables", ({ message, messageId }) => {
            if (typeof message.content !== "string") return null;
            const nodes: Equicord.UiNode[] = [];
            let remaining = 256;
            for (const { start, header, align, rows } of parseTables(message.content)) {
                remaining -= align.length * rows.length;
                if (remaining < 0) break;
                if (!settings.store.hideToggle) {
                    const hidden = raw.has(`${messageId}:${start}`);
                    nodes.push({
                        type: "button",
                        id: `table-${messageId}-${start}`,
                        label: hidden ? "Table" : "Raw",
                        size: "small",
                        variant: "secondary",
                        action: String(start),
                    });
                    if (hidden) continue;
                }
                const widths = align.map((_, column) => {
                    const length = Math.max(...rows.map(row => row[column]?.length ?? 0));
                    return Math.min(240, Math.max(48, length * 8 + 8));
                });
                const children: Equicord.UiNode[] = [];
                for (const [index, row] of rows.entries()) {
                    if (index) children.push({ type: "divider" });
                    children.push({
                        type: "row",
                        gap: 10,
                        children: align.map((justify, column) => {
                            const cell = row[column] ?? "";
                            const bold = /^\*\*([^*]+)\*\*$/.exec(cell);
                            return {
                                type: "row",
                                width: widths[column],
                                justify,
                                children: [{
                                    type: cell.includes("\n") || cell.includes("<t:") ? "markdown" : "text",
                                    text: bold?.[1] ?? cell,
                                    size: 13,
                                    weight: bold || (header && index === 0) ? 600 : 400,
                                }],
                            };
                        }),
                    });
                }
                const scrollWidth = widths.reduce((sum, width) => sum + width, 0) + (widths.length - 1) * 10 + 18;
                nodes.push({ type: "card", gap: 5, scrollWidth, children });
            }
            return nodes;
        }, undefined, ({ action, messageId }) => {
            if (!messageId || !action || settings.store.hideToggle) return;
            const key = `${messageId}:${action}`;
            if (!raw.delete(key)) {
                if (raw.size >= 512) raw.delete(raw.values().next().value!);
                raw.add(key);
            }
            refreshMessageAccessories(messageId);
        });
    },
    stop() {
        raw.clear();
        removeMessageAccessory("MarkdownTables");
    },
});
