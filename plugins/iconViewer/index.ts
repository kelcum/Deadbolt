import { Devs } from "@utils/constants";
import definePlugin from "@utils/types";

let search = "";

definePlugin({
    name: "IconViewer",
    description: "Adds a new tab to settings to preview all icons.",
    tags: ["Developers"],
    authors: [Devs.iamme],
    toolboxActions: {
        "Open Icons Tab": () => equicord.openSettingsTab(),
    },
    settingsTab: {
        render() {
            const icons = equicord.iconNames();
            const words = search.toLowerCase().trim().split(/\s+/);
            const children: Equicord.UiNode[] = [
                { type: "heading", title: "Icon Finder" },
                { type: "input", id: "icon-search", placeholder: "Search " + icons.length + " icons...", value: search, action: "search" },
            ];
            const matches: Equicord.UiNode[] = [];
            for (const icon of icons) {
                const name = icon.replace(/^icons\//, "").replace(/\.svg$/, "");
                if (!words.every(word => name.toLowerCase().includes(word))) continue;
                matches.push({
                    type: "row", gap: 12, align: "center",
                    children: [{ type: "icon", icon, size: 24 }, { type: "text", text: name }],
                });
                if (matches.length === 64) break;
            }
            return { type: "stack", gap: 10, children: [...children, ...matches] };
        },
        onAction(action, value) {
            if (action === "search") search = value ?? "";
        },
    },
});
