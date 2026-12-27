import { plugins, isPluginEnabled, isPluginRequired, startPlugin, stopPlugin } from "@api/PluginManager";
import { DeadboltDevs } from "@utils/constants";
import { relaunch, showToast } from "@utils/native";
import definePlugin from "@utils/types";

const KEY = "disabled";
const CORE = new Set(["SafeMode", "NoTrack", "Settings"]);

let modal: Equicord.CustomModalHandle | undefined;
let selected = "";
let query = "";
let confirm = "";

const saved = () => equicord.storage.get<string[] | null>(KEY, null);

function panel(): Equicord.UiNode {
    const disabled = saved();
    const note: Equicord.UiNode = { type: "text", text: disabled ? "Only recovery and core plugins are running." : "Manually enter safe mode before troubleshooting a broken plugin.", color: "muted" };
    if (!disabled) return {
        type: "stack",
        gap: 10,
        children: [note, { type: "button", id: "safe-enter", label: "Restart into safe mode", size: "small", action: "enter" }],
    };
    const found = disabled.filter(name => name.toLowerCase().includes(query.toLowerCase())).sort().slice(0, 100);
    return {
        type: "stack",
        gap: 10,
        children: [
            note,
            { type: "input", id: "safe-query", value: query, placeholder: "Find a plugin to disable", action: "query" },
            { type: "select", id: "safe-select", value: selected, options: [{ label: "Choose suspected plugin", value: "" }, ...found.map(name => ({ label: name, value: name }))], action: "select" },
            { type: "text", text: `Plugins to keep disabled: ${selected || "None"}`, size: 12, color: "muted" },
            { type: "button", id: "safe-disable", label: confirm === "disable" ? "Confirm disable and restart" : "Disable selected and restart", size: "small", variant: "danger_secondary", disabled: !selected, action: "disable" },
            { type: "button", id: "safe-normal", label: confirm === "normal" ? "Confirm normal restart" : "Restart without disabling plugins", size: "small", variant: "secondary", action: "normal" },
        ],
    };
}

function enter() {
    equicord.ui.modals.confirm({
        title: "Enter Deadbolt safe mode",
        body: "Restart Discord with only its core recovery plugins? Plugin settings are preserved. You can select a suspected plugin to disable before restarting normally.",
        confirmText: "Enter safe mode",
        onConfirm() {
            const names = Object.keys(plugins).filter(name => !CORE.has(name) && !isPluginRequired(name) && isPluginEnabled(name));
            equicord.storage.set(KEY, names);
            for (const name of names) stopPlugin(name);
            relaunch ? relaunch() : showToast?.("Restart Discord to finish entering safe mode.");
        },
    });
}

function leave(skip: string) {
    for (const name of saved() ?? []) if (name !== skip && name in plugins) startPlugin(name);
    equicord.storage.delete(KEY);
    modal?.close();
    relaunch ? relaunch() : showToast?.("Restart Discord to finish leaving safe mode.");
}

function onAction(action: string, value = "") {
    if (action === "enter") return enter();
    if (action === "disable" || action === "normal") {
        if (confirm === action) return leave(action === "disable" ? selected : "");
        confirm = action;
    } else {
        confirm = "";
        if (action === "query") query = value;
        else selected = value;
    }
    modal?.update({ body: panel() });
}

function openRecovery() {
    selected = query = confirm = "";
    modal = equicord.ui.modals.open({ title: "Safe mode recovery", body: panel(), onAction });
}

definePlugin({
    name: "SafeMode",
    description: "Manually enter safe mode and selectively disable suspected plugins before restarting.",
    authors: [DeadboltDevs.Zot],
    tags: ["Utility"],

    toolboxActions: { "Safe mode recovery": openRecovery },
    settingsAboutComponent: () => ({ type: "button", id: "safe-open", label: "Open recovery tools", size: "small", action: "open" }),
    onAboutAction: openRecovery,

    stop() {
        modal?.close();
    },
});
