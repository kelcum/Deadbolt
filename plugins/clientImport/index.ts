import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { openModal } from "@utils/modal";
import { relaunch } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

interface ImportSource {
    id: string;
    name: string;
    dir: string;
    themesOnly: boolean;
    enabledPlugins: number;
    themeFiles: number;
    themeLinks: number;
    quickCss: boolean;
    lastUsed: number;
}

interface ImportResult {
    plugins: number;
    enabled: number;
    missing: string[];
    themesCopied: number;
    themesSkipped: number;
    themeLinks: number;
    quickCss: boolean;
    backup: boolean;
}

const Native = equicord.native as typeof equicord.native & {
    clientImportSources(): ImportSource[];
    clientImportRun(id: string, options: Record<string, boolean>): ImportResult;
};

const settings = definePluginSettings({
    offered: {
        type: OptionType.BOOLEAN,
        description: "Already offered to import from another client mod",
        default: false,
        hidden: true,
    },
});

let modal: Equicord.CustomModalHandle | null = null;
let timer: ReturnType<typeof setTimeout> | undefined;

const count = (amount: number, word: string) => `${amount} ${word}${amount === 1 ? "" : "s"}`;
const text = (value: string, muted = false): Equicord.UiNode => ({ type: "text", text: value, color: muted ? "muted" : "default" });

function describe(s: ImportSource) {
    const parts: string[] = [];
    if (s.themesOnly) parts.push(count(s.themeFiles, "theme"));
    else {
        if (s.enabledPlugins) parts.push(`${count(s.enabledPlugins, "plugin")} on`);
        if (s.themeFiles || s.themeLinks) parts.push(count(s.themeFiles + s.themeLinks, "theme"));
        if (s.quickCss) parts.push("QuickCSS");
    }
    if (s.lastUsed > 0) parts.push(`last changed ${new Date(s.lastUsed).toLocaleDateString()}`);
    return parts.join(" · ");
}

function openImportModal(initial?: ImportSource[], firstRun = false) {
    let sources: ImportSource[] = [];
    let error = "";
    try {
        sources = initial ?? Native.clientImportSources();
    } catch (e) {
        error = e instanceof Error ? e.message : String(e);
    }
    let selected = sources[0]?.id;
    let result: ImportResult | null = null;
    const opts: Record<string, boolean> = { plugins: true, themes: true, quickCss: true };

    const source = () => sources.find(s => s.id === selected);
    function can(): Record<string, boolean> {
        const s = source();
        return {
            plugins: !!s && !s.themesOnly && s.enabledPlugins > 0,
            themes: !!s && (s.themeFiles > 0 || s.themeLinks > 0),
            quickCss: !!s && s.quickCss,
        };
    }

    function option(id: string, label: string, description: string): Equicord.UiNode {
        const possible = can()[id];
        return { type: "switch", id, label, description: possible ? description : "Nothing to bring over here.", value: possible && opts[id], disabled: !possible, action: `toggle:${id}` };
    }

    function body(): Equicord.UiNode {
        const s = source();
        if (result && s) {
            const lines: string[] = [];
            if (result.plugins) lines.push(`${count(result.plugins, "plugin")} set up the way you had them in ${s.name} (${result.enabled} on).`);
            if (result.themesCopied || result.themeLinks) lines.push(`${count(result.themesCopied + result.themeLinks, "theme")} added.`);
            if (result.themesSkipped) lines.push(`${count(result.themesSkipped, "theme")} skipped because Deadbolt already has a file with the same name.`);
            if (result.quickCss) lines.push(result.backup ? "Your QuickCSS came over. Your old Deadbolt QuickCSS was saved next to it as a backup." : "Your QuickCSS came over.");
            if (!lines.length) lines.push("There was nothing new to bring over.");
            if (result.missing.length) lines.push(`${count(result.missing.length, "plugin")} you had on ${result.missing.length === 1 ? "isn't" : "aren't"} in Deadbolt: ${result.missing.slice(0, 12).join(", ")}${result.missing.length > 12 ? "…" : ""}`);
            lines.push("Restart Discord to finish. Plugins only switch on after a restart.");
            return { type: "stack", gap: 8, children: [text(`Your ${s.name} setup is in Deadbolt now.`, true), ...lines.map(line => text(line))] };
        }
        const children: Equicord.UiNode[] = [text("Moves your plugins and their settings, your themes and your QuickCSS into Deadbolt. Nothing in the other client gets changed.", true)];
        if (error) children.push({ type: "notice", color: "danger", text: error });
        if (!sources.length) {
            children.push(text("Couldn't find normal Deadbolt, Vencord, Equicord, Vesktop, Equibop or BetterDiscord on this computer. If you have a settings backup file instead, import it from Backup & Restore."));
            return { type: "stack", gap: 10, children };
        }
        if (firstRun) children.push(text(`${sources[0].id === "deadbolt" ? "Found the plugins you had on in normal Deadbolt" : sources.length === 1 ? `Found ${sources[0].name} on this computer` : "Found other client mods on this computer"}. ${sources.length === 1 ? "Press Import to bring them over." : "Pick the one you want to bring over."}`));
        children.push({
            type: "scroll", id: "sources", maxHeight: 260, children: sources.map(item => ({
                type: "stack", gap: 2, padding: 10, radius: 8, border: true, borderColor: item.id === selected ? "brand" : "surface", action: `pick:${item.id}`,
                children: [text(item.id === selected ? `● ${item.name}` : `○ ${item.name}`), text(describe(item), true), text(item.dir, true)],
            })),
        });
        if (s?.themesOnly) children.push(text("BetterDiscord plugins don't work in Deadbolt, so only its themes come over. Many popular BetterDiscord plugins have a Deadbolt version you can switch on in Plugins.", true));
        children.push(
            option("plugins", "Plugins and their settings", "Turns on the plugins you had on, with the same settings."),
            option("themes", "Themes", "Copies your theme files and online theme links."),
            option("quickCss", "QuickCSS", "Replaces Deadbolt's QuickCSS with yours. The current one is saved as a backup first."),
        );
        return { type: "stack", gap: 10, children };
    }

    function footer(): Equicord.CustomModalFooterButton[] {
        if (result) {
            return [
                { label: "Later", variant: "secondary", action: "close" },
                { label: "Restart now", variant: "primary", action: "restart" },
            ];
        }
        const possible = can();
        return [
            { label: firstRun ? "Not now" : "Cancel", variant: "secondary", action: "close" },
            { label: "Import", variant: "primary", action: "import", disabled: !Object.keys(possible).some(k => possible[k] && opts[k]) },
        ];
    }

    const title = firstRun ? "Bring over your old setup?" : "Import from another client mod";
    const handle: Equicord.CustomModalHandle = openModal({
        title,
        size: "md",
        body: body(),
        footer: footer(),
        onAction(action: string) {
            const [kind, id] = action.split(":");
            if (kind === "close") {
                settings.store.offered = true;
                return void handle.close();
            }
            if (kind === "restart") return void relaunch?.();
            if (kind === "pick") selected = id;
            if (kind === "toggle") opts[id] = !opts[id];
            if (kind === "import" && !result) {
                error = "";
                const possible = can();
                try {
                    result = Native.clientImportRun(selected, Object.fromEntries(Object.keys(possible).map(k => [k, possible[k] && opts[k]])));
                    settings.store.offered = true;
                } catch (e) {
                    error = e instanceof Error ? e.message : String(e);
                }
            }
            handle.update({ title: result ? "All moved over" : title, body: body(), footer: footer() });
        },
        onClose() {
            settings.store.offered = true;
            if (modal === handle) modal = null;
        },
    }) as Equicord.CustomModalHandle;
    modal = handle;
}

definePlugin({
    name: "ClientImport",
    description: "Brings your plugins, their settings, themes and QuickCSS over from normal Deadbolt, Vencord, Equicord, Vesktop, Equibop or BetterDiscord.",
    authors: [DeadboltDevs.K3],
    tags: ["Utility"],
    required: true,
    settings,
    settingsAboutComponent: () => ({ type: "button", id: "client-import", label: "Import from another client mod", action: "open" }),
    onAboutAction: () => openImportModal(),
    toolboxActions: { "Import from another client mod": () => openImportModal() },

    start() {
        if (settings.store.offered) return;
        timer = setTimeout(() => {
            let sources: ImportSource[] = [];
            try {
                sources = Native.clientImportSources();
            } catch (e) {
                equicord.log.warn("ClientImport", e);
            }
            if (sources.length) openImportModal(sources, true);
            else settings.store.offered = true;
        }, 6000);
    },

    stop() {
        clearTimeout(timer);
        modal?.close();
        modal = null;
    },
});
