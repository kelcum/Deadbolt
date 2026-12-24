import { isPluginEnabled, plugins } from "@api/PluginManager";
import { copyToClipboard } from "@utils/clipboard";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { getDebugInfo } from "@utils/native";
import definePlugin from "@utils/types";

let modal: Equicord.CustomModalHandle | undefined;

const collect = () => Object.keys(plugins).filter(name => isPluginEnabled(name) && !plugins[name].started).sort((a, b) => a.localeCompare(b));

function open() {
    let issues = collect();
    let query = "";
    let status = "";
    const version = getDebugInfo?.()?.equicordVersion;
    const body = (): Equicord.UiNode => {
        const rows = issues.filter(name => name.toLowerCase().includes(query.toLowerCase()));
        return {
            type: "stack",
            gap: 12,
            children: [
                { type: "text", text: `Deadbolt ${version ?? "version unknown"}`, size: 14 },
                { type: "text", text: "Shows plugins that are switched on but did not start or were stopped after errors. Patch failures are not reported here and it cannot detect all runtime conflicts.", size: 12, color: "muted" },
                {
                    type: "row",
                    gap: 8,
                    children: [
                        { type: "input", id: "health-query", value: query, placeholder: "Find plugin", action: "query" },
                        { type: "button", id: "health-refresh", label: "Refresh", variant: "secondary", action: "refresh" },
                    ],
                },
                {
                    type: "scroll",
                    maxHeight: 300,
                    gap: 8,
                    children: rows.map(name => ({
                        type: "stack",
                        gap: 2,
                        children: [{ type: "text", text: name, weight: 600 }, { type: "text", text: "Not running", size: 12, color: "danger" }],
                    })),
                },
                ...(rows.length ? [] : [{ type: "text" as const, text: issues.length ? "No matching issues." : "Every plugin that is switched on reports that it is running.", size: 14 }]),
                { type: "button", id: "health-copy", label: "Copy diagnostics", variant: "secondary", action: "copy" },
                ...(status ? [{ type: "text" as const, text: status, size: 12, color: "muted" }] : []),
            ],
        };
    };
    modal?.close();
    modal = openModal({
        title: "Plugin health",
        size: "md",
        body: body(),
        onAction(action, value) {
            if (action === "query") query = value ?? "";
            else if (action === "refresh") issues = collect();
            else if (action === "copy") status = copyToClipboard?.(JSON.stringify({ version, notRunning: issues }, null, 2)) ? "Diagnostics copied." : "Could not copy.";
            modal?.update({ body: body() });
        },
    });
}

definePlugin({
    name: "PluginHealth",
    description: "Inspect plugins that are switched on but not running and copy a minimal diagnostic report.",
    authors: [DeadboltDevs.Zot],
    tags: ["Utility", "Developers"],
    toolboxActions: { "Plugin health": open },

    settingsAboutComponent: () => ({ type: "button", id: "health-open", label: "Open plugin health", action: "open" }),
    onAboutAction: open,

    stop() {
        modal?.close();
    },
});
