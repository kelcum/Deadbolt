import { iconPaths } from "./icons";

const { OptionType, definePlugin, definePluginSettings, messages, native, ui } = equicord;

const COLOR_OPTIONS = [
    { label: "Default", value: "default" },
    { label: "Brand", value: "brand" },
    { label: "Danger", value: "danger" },
    { label: "Positive", value: "positive" },
    { label: "Muted", value: "muted" },
] as const;

const SIZE_OPTIONS = [
    { label: "xxs (12px)", value: "12" },
    { label: "xs (14px)", value: "14" },
    { label: "sm (16px)", value: "16" },
    { label: "md (20px)", value: "20" },
    { label: "lg (24px)", value: "24" },
    { label: "xl (32px)", value: "32" },
] as const;

type PreviewColor = typeof COLOR_OPTIONS[number]["value"];

const pageSize = 12;
let query = "";
let page = 0;
let previewColor: PreviewColor = "default";
let previewSize = "20";

function iconDisplayName(path: string): string {
    return path.slice(6, -4);
}

function searchMatch(term: string, path: string): boolean {
    const needle = term.trim().toLowerCase();
    if (!needle) return true;
    if (path.toLowerCase().includes(needle)) return true;

    const name = iconDisplayName(path);
    const words = name.replace(/([A-Z]([a-z]+)?)/g, " $1").trim().toLowerCase().split(/[\s._-]+/).filter(Boolean);
    const keywords = needle.split(/\s+/).filter(Boolean);
    if (!keywords.length) return true;
    return keywords.every(k => words.some(w => w.includes(k))) || words.every(w => keywords.includes(w));
}

function search(term: string): readonly string[] {
    if (!term.trim()) return iconPaths;
    return iconPaths.filter(path => searchMatch(term, path));
}

const settings = definePluginSettings({
    browser: {
        type: OptionType.COMPONENT,
        description: "Search Phoenix icons and copy their asset paths.",
        render(): Equicord.UiNode {
            const matches = search(query);
            const maxPage = Math.max(0, Math.ceil(matches.length / pageSize) - 1);
            if (page > maxPage) page = maxPage;
            const first = page * pageSize;
            const sizePx = Number(previewSize) || 20;

            const previews = matches.slice(first, first + pageSize).map((path): Equicord.UiNode => ({
                type: "row",
                gap: 8,
                justify: "between",
                children: [
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            { type: "icon", icon: path, size: sizePx, color: previewColor },
                            { type: "text", text: iconDisplayName(path), size: 13 },
                        ],
                    },
                    {
                        type: "row",
                        gap: 6,
                        children: [
                            {
                                type: "button",
                                id: `inspect:${path}`,
                                label: "Inspect",
                                icon: "icons/MagnifyingGlass.svg",
                                variant: "secondary",
                                size: "small",
                                action: `inspect:${path}`,
                            },
                            {
                                type: "button",
                                id: path,
                                label: "Copy path",
                                icon: "icons/Copy.svg",
                                variant: "secondary",
                                size: "small",
                                action: `copy:${path}`,
                            },
                        ],
                    },
                ],
            }));

            return {
                type: "stack",
                gap: 8,
                children: [
                    { type: "input", id: "icon-search", value: query, placeholder: `Search ${iconPaths.length} icons...`, action: "search" },
                    {
                        type: "row",
                        gap: 8,
                        children: [
                            {
                                type: "select",
                                id: "icon-color",
                                value: previewColor,
                                grow: true,
                                options: COLOR_OPTIONS,
                                action: "color",
                            },
                            {
                                type: "select",
                                id: "icon-size",
                                value: previewSize,
                                grow: true,
                                options: SIZE_OPTIONS,
                                action: "size",
                            },
                        ],
                    },
                    ...(previews.length
                        ? [{ type: "card" as const, gap: 6, padding: 10, bordered: true, children: previews }]
                        : [{ type: "text" as const, text: "No matching icons.", color: "muted" as const }]),
                    {
                        type: "row",
                        gap: 8,
                        justify: "between",
                        children: [
                            { type: "button", id: "icon-prev", label: "Previous", icon: "icons/ChevronSmallLeft.svg", variant: "secondary", size: "small", action: "prev", disabled: page === 0 },
                            { type: "text", text: matches.length ? `${first + 1}–${Math.min(first + pageSize, matches.length)} of ${matches.length}` : "0 of 0", color: "muted", size: 12 },
                            { type: "button", id: "icon-next", label: "Next", icon: "icons/ChevronSmallRight.svg", variant: "secondary", size: "small", action: "next", disabled: first + pageSize >= matches.length },
                        ],
                    },
                ],
            };
        },
        onAction(action: string, value?: string) {
            switch (action) {
                case "search":
                    query = value ?? "";
                    page = 0;
                    break;
                case "color":
                    if (value && COLOR_OPTIONS.some(o => o.value === value)) {
                        previewColor = value as PreviewColor;
                    }
                    break;
                case "size":
                    if (value && SIZE_OPTIONS.some(o => o.value === value)) {
                        previewSize = value;
                    }
                    break;
                case "prev":
                    page = Math.max(0, page - 1);
                    break;
                case "next":
                    if ((page + 1) * pageSize < search(query).length) page += 1;
                    break;
                default: {
                    if (action.startsWith("copy:")) {
                        const path = action.slice(5);
                        if (iconPaths.includes(path) && native.copyToClipboard?.(path)) {
                            native.showToast?.(`Copied ${path}`, "success");
                        }
                    } else if (action.startsWith("inspect:")) {
                        const path = action.slice(8);
                        if (!iconPaths.includes(path)) return;
                        const name = iconDisplayName(path);
                        const snippet = `{ type: "icon", icon: "${path}", size: ${Number(previewSize) || 20}, color: "${previewColor}" }`;
                        ui.modals.confirm({
                            title: name,
                            body: `Asset path: ${path}\nColor tint: ${previewColor}\nPreview size: ${previewSize}px\n\nUsage:\n${snippet}`,
                            confirmText: "Copy Usage",
                            onConfirm() {
                                if (native.copyToClipboard?.(snippet)) {
                                    native.showToast?.(`Copied usage snippet for ${name}`, "success");
                                }
                            },
                        });
                    }
                }
            }
        },
    },
});

definePlugin({
    name: "IconViewer",
    description: "Adds a new tab to settings to preview all icons.",
    tags: ["Developers"],
    authors: [{ name: "i am me", id: "984392761929256980" }],
    settings,

    stop() {
        query = "";
        page = 0;
        previewColor = "default";
        previewSize = "20";
    },

    commands: [{
        name: "icons",
        description: "Find Phoenix icon asset paths",
        usage: "/icons [search]",
        execute(ctx) {
            query = ctx.rawArgs.trim();
            page = 0;
            const matches = search(query);
            const first = matches.slice(0, 8).join("\n");
            const prompt = matches.length > 8 ? "\nOpen IconViewer's plugin settings to browse and preview the full results." : "";
            messages.sendBotMessage(ctx.channelId, first ? `${matches.length} matching icons\n${first}${prompt}` : "No matching Phoenix icons.");
            return { cancel: true };
        },
    }],
});
