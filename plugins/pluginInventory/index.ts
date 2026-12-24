import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import { isPluginEnabled, plugins } from "@api/PluginManager";
import { copyToClipboard } from "@utils/clipboard";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

const PAGE = 20;
const MAX_LISTED = 100;

function find(query: string, state: string) {
    return Object.keys(plugins)
        .filter(name => name.toLowerCase().includes(query.trim().toLowerCase()))
        .map(name => ({ name, enabled: isPluginEnabled(name) }))
        .filter(({ enabled }) => state === "all" || enabled === (state === "enabled"))
        .sort((a, b) => a.name.localeCompare(b.name));
}

const linesOf = (entries: ReturnType<typeof find>) => entries.map(({ name, enabled }) => `${name} [${enabled ? "enabled" : "disabled"}]`);

function openInventory() {
    let query = "";
    let state = "all";
    const body = (): Equicord.UiNode => {
        const found = find(query, state);
        return {
            type: "stack",
            gap: 12,
            children: [
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "input", id: "inventory-query", value: query, placeholder: "Find a plugin", action: "query" },
                        { type: "select", id: "inventory-state", value: state, options: [{ label: "All", value: "all" }, { label: "Enabled", value: "enabled" }, { label: "Disabled", value: "disabled" }], action: "state" },
                    ],
                },
                { type: "text", text: `${found.length} plugins${found.length > MAX_LISTED ? `, showing the first ${MAX_LISTED}` : ""}`, size: 12, color: "muted" },
                { type: "scroll", maxHeight: 380, gap: 4, children: linesOf(found.slice(0, MAX_LISTED)).map(text => ({ type: "text", text, size: 14 })) },
            ],
        };
    };
    const modal = openModal({
        title: "Plugin inventory",
        size: "md",
        body: body(),
        footer: [
            { label: "Copy list", action: "copy", variant: "secondary" },
            { label: "Close", action: "close", variant: "primary" },
        ],
        onAction(action, value) {
            if (action === "close") {
                modal.close();
                return;
            }
            if (action === "copy") {
                copyToClipboard?.(linesOf(find(query, state)).join("\n"));
                showToast?.("Copied.", "success");
                return;
            }
            if (action === "query") query = value ?? "";
            else state = value ?? "all";
            modal.update({ body: body() });
        },
    });
}

definePlugin({
    name: "PluginInventory",
    description: "Search installed plugins and see which are enabled.",
    authors: [DeadboltDevs.Zot],
    tags: ["Developers", "Utility"],

    toolboxActions: {
        "Plugin inventory": openInventory,
    },

    commands: [{
        name: "dbpluginlist",
        description: "List, filter or copy installed plugin names.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        options: [
            { name: "filter", description: "Filter by plugin name.", type: ApplicationCommandOptionType.STRING },
            { name: "state", description: "Filter by enabled state.", type: ApplicationCommandOptionType.STRING, choices: ["all", "enabled", "disabled"].map(value => ({ name: value, label: value, value })) },
            { name: "page", description: "Page number.", type: ApplicationCommandOptionType.INTEGER },
            { name: "copy", description: "Copy the complete filtered list.", type: ApplicationCommandOptionType.BOOLEAN },
        ],
        execute(args, ctx) {
            const lines = linesOf(find(findOption(args, "filter", ""), findOption(args, "state", "all")));
            if (findOption(args, "copy", false)) {
                copyToClipboard?.(lines.join("\n"));
                sendBotMessage(ctx.channel.id, { content: `Copied ${lines.length} plugin names.` });
                return;
            }
            const page = Math.max(1, findOption(args, "page", 1));
            sendBotMessage(ctx.channel.id, { content: `Matching plugins: ${lines.length}\n${lines.slice((page - 1) * PAGE, page * PAGE).join("\n") || "No results on this page."}` });
        },
    }],
});
