const { definePlugin, native } = equicord;

definePlugin({
    name: "F8Break",
    description: "Pause the client when you press F8 with DevTools (+ breakpoints) open.",
    tags: ["Developers", "Shortcuts"],
    authors: [{ name: "lewisakura", id: "96269247411400704" }],

    commands: [
        {
            name: "f8break",
            description: "Toggle DevTools (native F8 debugger pause requires a GPUI keydown/inspector hook)",
            usage: "/f8break",
            execute() {
                const toggled = native.toggleDevTools?.();
                native.showToast?.(
                    toggled
                        ? "F8Break: toggled DevTools (F8 breakpoint pause requires a native GPUI debugger hook)."
                        : "F8Break: DevTools toggle unavailable in this build.",
                    "info",
                );
                return { cancel: true };
            },
        },
    ],
});
