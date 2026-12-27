import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import { isPluginEnabled, pluginRequiresRestart, plugins } from "@api/PluginManager";
import { DeadboltDevs } from "@utils/constants";
import definePlugin from "@utils/types";

const yesNo = (value: boolean) => value ? "yes" : "no";

export default definePlugin({
    name: "PluginCompatibility",
    description: "Inspect enabled plugin restart requirements and runtime status without changing any settings.",
    authors: [DeadboltDevs.Zot],
    tags: ["Developers", "Utility"],
    commands: [{
        name: "dbplugincheck",
        description: "Inspect plugin restart requirements and runtime status.",
        inputType: ApplicationCommandInputType.BUILT_IN,
        options: [
            { name: "name", description: "Exact plugin name, or leave blank to check enabled plugins.", type: ApplicationCommandOptionType.STRING }
        ],
        execute(opts, ctx) {
            const query = findOption(opts, "name", "").trim().toLowerCase();
            const names = Object.keys(plugins);
            const matches = query ? names.filter(name => name.toLowerCase() === query) : names.filter(isPluginEnabled);
            if (!matches.length) {
                sendBotMessage(ctx.channel.id, { content: "No matching plugins." });
                return;
            }
            const issues: string[] = [];
            for (const name of matches) {
                if (query) {
                    issues.push("Enabled: " + yesNo(isPluginEnabled(name)));
                    issues.push("Running: " + yesNo(plugins[name].started));
                    issues.push("Restart normally required: " + yesNo(pluginRequiresRestart(plugins[name])));
                } else if (!plugins[name].started) {
                    issues.push(name + ": enabled but not running");
                }
            }
            const summary = "Checked " + matches.length + " plugin(s). This is not a live compatibility test.";
            const details = issues.join("\n").slice(0, 1700);
            sendBotMessage(ctx.channel.id, { content: summary + "\n" + (details || "Every enabled plugin is running.") });
        }
    }]
});
