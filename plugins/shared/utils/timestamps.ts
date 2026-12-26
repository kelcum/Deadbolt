const FORMATS = ["R", "t", "T", "d", "s", "S", "D", "f", "F"] as const;

export function timestampMarkup(unix: number, format: string) {
    return "<t:" + unix + ":" + format + ">";
}

export function timestampFormats(unix: number, format: string): Equicord.UiNode[] {
    return [
        { type: "heading", title: "Format" },
        {
            type: "row", gap: 8, wrap: true,
            children: FORMATS.map(f => ({
                type: "row" as const, width: 196, justify: "center" as const,
                paddingX: 12, paddingY: 8, radius: 8,
                background: f === format ? "brand" : "active",
                action: "format:" + f,
                children: [{ type: "markdown" as const, text: timestampMarkup(unix, f), size: 13, weight: 500 }],
            })),
        },
        {
            type: "row", gap: 6, children: [
                { type: "text", text: "Raw Markdown:", size: 15, weight: 700 },
                { type: "code", text: timestampMarkup(unix, format) },
            ],
        },
    ];
}
