import { copyToClipboard } from "@utils/clipboard";
import { Devs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

let search = "";
const colors = ["default", "muted", "brand", "positive", "danger", "warning", "surface", "active", "link"];

definePlugin({
    name: "IconViewer",
    description: "Adds a new tab to settings to preview all icons.",
    tags: ["Developers"],
    authors: [Devs.iamme],
    settingsAboutComponent() {
        return {
            type: "stack", gap: 6, children: [
                { type: "heading", title: "Features" },
                { type: "text", text: "Preview icons in different sizes and colors, then copy their names or paths." },
                { type: "heading", title: "Special thanks" },
                { type: "text", text: "krystalskullofficial._.\ndavr1\nsuffocate" },
            ],
        };
    },
    toolboxActions: {
        "Open Icons Tab": () => equicord.openSettingsTab(),
    },
    settingsTab: {
        render() {
            const icons = equicord.iconNames();
            const words = search.toLowerCase().trim().split(/\s+/);
            const matches = icons.filter(icon => {
                const name = icon.replace(/^icons\//, "").replace(/\.svg$/, "").toLowerCase();
                return words.every(word => name.includes(word));
            });
            return {
                type: "stack", gap: 16, children: [
                    { type: "input", id: "icon-search", placeholder: "Search " + icons.length + " icons...", value: search, action: "search" },
                    { type: "icon_grid", icons: matches },
                ],
            };
        },
        onAction(action, value) {
            if (action === "search") search = value ?? "";
            else if (equicord.iconNames().includes(action)) {
                const name = action.replace(/^icons\//, "").replace(/\.svg$/, "");
                let color = colors[0];
                function body(): Equicord.UiNode {
                    return {
                        type: "stack", gap: 16, children: [
                            {
                                type: "row", gap: 12, align: "center", justify: "center",
                                children: [64, 12, 16, 20, 24, 32].map(size => ({ type: "icon", icon: action, size, color })),
                            },
                            {
                                type: "select", id: "icon-palette", value: color, action: "color",
                                options: (colors.includes(color) ? colors : [...colors, color]).map(value => ({ label: value, value })),
                            },
                            {
                                type: "row", gap: 8, align: "center", children: [
                                    { type: "button", id: "prev", label: "Previous", action: "prev" },
                                    { type: "color", id: "preview-color", value: color, action: "color" },
                                    { type: "button", id: "next", label: "Next", action: "next" },
                                ],
                            },
                        ],
                    };
                }
                const modal = openModal({
                    title: name,
                    size: "md",
                    body: body(),
                    footer: [
                        { label: "Copy Name", action: "copy-name" },
                        { label: "Copy Path", action: "copy-path" },
                        { label: "Copy Color", action: "copy-color" },
                    ],
                    onAction(key, value) {
                        if (key === "color") color = value ?? "";
                        else if (key === "prev" || key === "next") {
                            const index = colors.indexOf(color);
                            color = key === "next" ? colors[(index + 1) % colors.length] : colors[index > 0 ? index - 1 : colors.length - 1];
                        } else {
                            const text = key === "copy-name" ? name : key === "copy-path" ? action : key === "copy-color" ? color : "";
                            if (text && copyToClipboard?.(text)) showToast?.("Copied", "success");
                            return;
                        }
                        modal.update({ body: body() });
                    },
                });
            }
        },
    },
});
