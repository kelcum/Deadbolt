const { definePlugin, ui, stores, messages, native } = equicord;

let removeSlot: (() => void) | null = null;

definePlugin({
    name: "ServerSearch",
    description: "Navigate your servers better with a quick search button",
    tags: ["Shortcuts", "Servers"],
    authors: [{ name: "camila314", id: "738592270617542716" }],

    start() {
        removeSlot = ui.serverList.add("server-search", {
            icon: "icons/MagnifyingGlass.svg",
            label: "Search Servers",
            tooltip: "Search",
            onClick(event) {
                const guilds = stores.guilds()
                    .slice()
                    .sort((a, b) => String(a?.name ?? "").localeCompare(String(b?.name ?? "")));
                if (!guilds.length) {
                    native.showToast?.("ServerSearch: no cached servers yet.", "warning");
                    return;
                }
                const current = event.guildId ? stores.guild(event.guildId) : undefined;
                const lines = guilds.slice(0, 25).map(g => {
                    const marker = g.id === event.guildId ? "★ " : "• ";
                    return `${marker}${g.name || g.id} (${g.id})`;
                });
                if (guilds.length > 25) {
                    lines.push(`… and ${guilds.length - 25} more. Use /findserver <query> to filter.`);
                }
                ui.modals.confirm({
                    title: `Joined Servers (${guilds.length})`,
                    body: lines.join("\n"),
                    confirmText: current ? "Open Current Server" : "Copy Server Links",
                    onConfirm() {
                        if (current) {
                            native.openExternal?.(`discord://-/channels/${current.id}`);
                            return;
                        }
                        const text = guilds.map(g => `${g.name || g.id} — https://discord.com/channels/${g.id}`).join("\n");
                        native.copyToClipboard?.(text);
                        native.showToast?.(
                            `Copied ${guilds.length} server links`,
                            "success",
                        );
                    },
                });
            },
        });
    },

    stop() {
        removeSlot?.();
        removeSlot = null;
    },

    commands: [
        {
            name: "findserver",
            description: "Search your joined servers by name or ID",
            usage: "/findserver <query>",
            execute(ctx) {
                const q = ctx.rawArgs.trim().toLowerCase();
                if (!q) {
                    messages.sendBotMessage(ctx.channelId, "Usage: /findserver <query>");
                    return { cancel: true };
                }
                const matches = stores.guilds().filter(g =>
                    String(g?.name ?? "").toLowerCase().includes(q) || String(g?.id ?? "").includes(q));
                if (!matches.length) {
                    messages.sendBotMessage(ctx.channelId, `No servers matching "${q}".`);
                    return { cancel: true };
                }
                const firstUrl = `https://discord.com/channels/${matches[0].id}`;
                native.copyToClipboard?.(firstUrl);
                const lines = matches.slice(0, 10).map(g => `• ${g.name || g.id} (${g.id})`);
                messages.sendBotMessage(ctx.channelId, `Matching servers (${matches.length}):\n${lines.join("\n")}`);
                return { cancel: true };
            },
        },
    ],
});
