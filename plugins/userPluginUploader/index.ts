import { ApplicationCommandInputType, ApplicationCommandOptionType, findOption, sendBotMessage } from "@api/Commands";
import { isPluginEnabled, plugins, startPlugin, stopPlugin } from "@api/PluginManager";
import { DeadboltDevs } from "@utils/constants";
import { confirmAction, openModal } from "@utils/modal";
import definePlugin from "@utils/types";

interface UserPlugin {
    folder: string;
    pluginName: string | null;
}

const Native = equicord.native as typeof equicord.native & {
    userPluginList(): UserPlugin[];
    userPluginSource(folder: string): string;
    userPluginInstall(folder: string, code: string, replace: boolean, enable: boolean | null): string;
    userPluginRemove(folder: string): string;
};

const EDIT_LIMIT = 20_000;
const FOLDER = /^[A-Za-z0-9_-]{1,64}$/;

let modal: Equicord.CustomModalHandle | null = null;
let timer: ReturnType<typeof setTimeout> | undefined;

const text = (value: string, muted = false): Equicord.UiNode => ({ type: "text", text: value, color: muted ? "muted" : "default" });
const message = (e: unknown) => e instanceof Error ? e.message : String(e);
const toast = (value: string, type: "success" | "critical" = "success") => equicord.native.showToast?.(value, type);

function checkLoaded(pluginName: string) {
    clearTimeout(timer);
    timer = setTimeout(() => {
        if (!plugins[pluginName]) toast(`${pluginName} was saved but couldn't be loaded. Check the Deadbolt log.`, "critical");
    }, 2000);
}

function confirmAdd(folder: string, file: string, code: string, replace: boolean, done: (result: string, failed?: boolean) => void) {
    confirmAction({
        title: replace ? `Replace ${folder}?` : `Add ${folder}?`,
        body: `${file} (${Math.ceil(code.length / 1024)} KB) will be saved to userplugins/${folder}/index.js and run with full access to your Discord client. Only add code you wrote or trust.`,
        confirmText: replace ? "Replace" : "Add",
        onConfirm() {
            try {
                const pluginName = Native.userPluginInstall(folder, code, replace, true);
                checkLoaded(pluginName);
                done(`${pluginName} was saved to userplugins/${folder}/index.js and turned on.`);
            } catch (e) {
                done(message(e), true);
            }
        },
    });
}

async function addFromFile() {
    const file = (await equicord.files.pickFiles({ accept: ".js" }))?.[0];
    if (!file) return;
    const code = new TextDecoder().decode(file.bytes);
    const header = /^\/\/ @name ([A-Za-z0-9]+)\s*$/m.exec(code)?.[1];
    const folder = header ?? (file.name.replace(/\.[^.]+$/, "").replace(/[^A-Za-z0-9_-]/g, "").slice(0, 64) || "MyPlugin");
    confirmAdd(folder, file.name, code, false, (result, failed) => {
        toast(result, failed ? "critical" : "success");
        openPluginManager();
    });
}

function setEnabled(pluginName: string, on: boolean) {
    if (on === isPluginEnabled(pluginName)) return true;
    return on ? startPlugin(pluginName) : stopPlugin(pluginName);
}

function share({ folder, pluginName }: UserPlugin) {
    const bytes = new TextEncoder().encode(Native.userPluginSource(folder));
    equicord.files.saveBytes(`${pluginName ?? folder}.js`, bytes).then(saved => {
        if (saved) toast(`Saved a copy of ${pluginName ?? folder}. Drag it into a chat to send it.`);
    }, e => toast(message(e), "critical"));
}

function openEditor({ folder, pluginName }: UserPlugin) {
    let code = Native.userPluginSource(folder);
    if (code.length > EDIT_LIMIT) return void toast(`${folder} is too big to edit here. Run /addplugin with the same name and replace set to True.`, "critical");
    let error = "";
    const body = (): Equicord.UiNode => ({
        type: "stack", gap: 8, children: [
            text(`userplugins/${folder}/index.js`, true),
            { type: "input", id: "code", value: code, multiline: true, action: "code" },
            ...error ? [{ type: "notice", color: "danger", text: error } as Equicord.UiNode] : [],
        ],
    });
    const handle: Equicord.CustomModalHandle = openModal({
        title: `Edit ${pluginName ?? folder}`,
        size: "xl",
        body: body(),
        footer: [
            { label: "Cancel", variant: "secondary", action: "cancel" },
            { label: "Save", variant: "primary", action: "save" },
        ],
        onAction(action: string, value?: string) {
            if (action === "code") return void (code = value ?? "");
            if (action === "cancel") return openPluginManager();
            try {
                const saved = Native.userPluginInstall(folder, code, true, null);
                checkLoaded(saved);
                toast(`${saved} saved.`);
                openPluginManager();
            } catch (e) {
                error = message(e);
                handle.update({ body: body() });
            }
        },
        onClose() {
            if (modal === handle) modal = null;
        },
    }) as Equicord.CustomModalHandle;
    modal = handle;
}

function openPluginManager() {
    let list: UserPlugin[] = [];
    let error = "";
    let query = "";
    const enabled = new Map<string, boolean>();
    try {
        list = Native.userPluginList();
    } catch (e) {
        error = message(e);
    }

    function row({ folder, pluginName }: UserPlugin): Equicord.UiNode {
        return {
            type: "row", gap: 8, align: "center", children: [
                {
                    type: "stack", flexGrow: 1, children: [
                        text(pluginName ?? folder),
                        text(pluginName ? folder : `${folder} · couldn't read its name, so it can't be switched here`, true),
                    ],
                },
                { type: "button", id: `edit:${folder}`, label: "Edit", size: "small", variant: "secondary", action: `edit:${folder}` },
                { type: "button", id: `share:${folder}`, label: "Share", size: "small", variant: "secondary", action: `share:${folder}` },
                { type: "button", id: `remove:${folder}`, label: "Remove", size: "small", variant: "danger_secondary", action: `remove:${folder}` },
                { type: "switch", id: `toggle:${folder}`, label: "", value: !!pluginName && (enabled.get(pluginName) ?? isPluginEnabled(pluginName)), disabled: !pluginName, action: `toggle:${folder}` },
            ],
        };
    }

    function body(): Equicord.UiNode {
        const needle = query.trim().toLowerCase();
        const shown = list.filter(p => `${p.pluginName ?? ""}\n${p.folder}`.toLowerCase().includes(needle));
        const children: Equicord.UiNode[] = [text("Everything in your userplugins folder. Switches apply right away when the plugin allows it.", true)];
        if (error) children.push({ type: "notice", color: "danger", text: error });
        else if (!list.length) children.push(text("No user plugins yet. Add one from a file, or use /addplugin in any chat."));
        if (list.length > 6) children.push({ type: "input", id: "filter", value: query, placeholder: "Filter", action: "filter" });
        children.push({ type: "scroll", id: "plugins", maxHeight: 420, children: shown.map(row) });
        return { type: "stack", gap: 10, children };
    }

    const handle: Equicord.CustomModalHandle = openModal({
        title: "Your plugins",
        size: "lg",
        body: body(),
        footer: [
            { label: "Close", variant: "secondary", action: "close" },
            { label: "Add from file", variant: "primary", action: "add" },
        ],
        onAction(action: string, value?: string) {
            const [kind, folder] = action.split(":");
            if (kind === "close") return void handle.close();
            if (kind === "add") return void addFromFile().catch(e => toast(message(e), "critical"));
            if (kind === "filter") query = value ?? "";
            const info = list.find(p => p.folder === folder);
            if (info) {
                try {
                    if (kind === "edit") return openEditor(info);
                    if (kind === "share") return share(info);
                    if (kind === "remove") return remove(info);
                } catch (e) {
                    return void toast(message(e), "critical");
                }
                if (kind === "toggle" && info.pluginName) {
                    const on = !(enabled.get(info.pluginName) ?? isPluginEnabled(info.pluginName));
                    if (setEnabled(info.pluginName, on)) enabled.set(info.pluginName, on);
                    else toast(`Couldn't ${on ? "start" : "stop"} ${info.pluginName}.`, "critical");
                }
            }
            handle.update({ body: body() });
        },
        onClose() {
            if (modal === handle) modal = null;
        },
    }) as Equicord.CustomModalHandle;
    modal = handle;
}

function remove({ folder, pluginName }: UserPlugin) {
    confirmAction({
        title: `Remove ${pluginName ?? folder}?`,
        body: "Its folder moves to removed-userplugins in your Deadbolt folder, so you can bring it back from there.",
        confirmText: "Remove",
        onConfirm() {
            try {
                if (pluginName && isPluginEnabled(pluginName)) stopPlugin(pluginName);
                toast(`Removed. It's in ${Native.userPluginRemove(folder)} if you want it back.`);
            } catch (e) {
                toast(message(e), "critical");
            }
            openPluginManager();
        },
    });
}

function findPlugin(query: string) {
    const list = Native.userPluginList();
    const wanted = query.trim().toLowerCase();
    const match = list.find(p => p.folder.toLowerCase() === wanted || p.pluginName?.toLowerCase() === wanted);
    if (match) return match;
    const names = list.map(p => p.pluginName ?? p.folder).join(", ");
    throw new Error(`There's no user plugin called ${query}.${names ? ` You have: ${names}` : ""}`);
}

const pluginNameOption = {
    name: "name",
    description: "The plugin's name or its folder in userplugins.",
    type: ApplicationCommandOptionType.STRING,
    required: true,
};

definePlugin({
    name: "UserPluginUploader",
    description: "Manage your own plugins from Discord: /addplugin saves an uploaded .js plugin, /myplugins edits, switches, shares and removes them.",
    authors: [DeadboltDevs.K3],
    tags: ["Developers", "Commands"],
    settingsAboutComponent: () => ({ type: "button", id: "user-plugins", label: "Open your plugins", action: "open" }),
    onAboutAction: () => openPluginManager(),
    commands: [
        {
            name: "addplugin",
            description: "Add a plugin to your userplugins folder from a file.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [
                { name: "name", description: "Name of the folder the plugin gets saved in.", type: ApplicationCommandOptionType.STRING, required: true },
                { name: "file", description: "The plugin code, bundled to a single .js file.", type: ApplicationCommandOptionType.ATTACHMENT, required: true },
                { name: "replace", description: "Overwrite a plugin folder that already has this name.", type: ApplicationCommandOptionType.BOOLEAN },
            ],
            async execute(args, ctx) {
                const channelId = ctx.channel.id;
                const reply = (content: string) => sendBotMessage(channelId, { content });
                const folder = findOption<string>(args, "name", "");
                const file = equicord.commands.uploads.getUpload(channelId, "file", equicord.commands.DraftType.SlashCommand)?.item.file;
                if (!file) return void reply("Pick a file to add.");
                if (!FOLDER.test(folder)) return void reply("Plugin names can only use letters, numbers, dashes and underscores.");
                if (file.size > 2 << 20) return void reply("That file is way too big to be a plugin.");
                const code = await file.text();
                equicord.commands.uploads.clearAll(channelId, equicord.commands.DraftType.SlashCommand);
                confirmAdd(folder, file.name, code, findOption(args, "replace", false), reply);
            },
        },
        {
            name: "myplugins",
            description: "Open your plugins: edit, switch on or off, share or remove them.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            execute() {
                openPluginManager();
            },
        },
        {
            name: "toggleplugin",
            description: "Switch one of your plugins on or off.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [pluginNameOption],
            execute(args, ctx) {
                const reply = (content: string) => sendBotMessage(ctx.channel.id, { content });
                try {
                    const { folder, pluginName } = findPlugin(findOption(args, "name", ""));
                    if (!pluginName) return void reply(`Couldn't read the plugin name in ${folder}, so it can't be switched.`);
                    const on = !isPluginEnabled(pluginName);
                    reply(setEnabled(pluginName, on) ? `${pluginName} is ${on ? "on" : "off"} now.` : `Couldn't ${on ? "start" : "stop"} ${pluginName}.`);
                } catch (e) {
                    reply(message(e));
                }
            },
        },
        {
            name: "shareplugin",
            description: "Save a copy of one of your plugins so you can send it.",
            inputType: ApplicationCommandInputType.BUILT_IN,
            options: [pluginNameOption],
            execute(args, ctx) {
                try {
                    share(findPlugin(findOption(args, "name", "")));
                } catch (e) {
                    sendBotMessage(ctx.channel.id, { content: message(e) });
                }
            },
        },
    ],
    stop() {
        clearTimeout(timer);
        modal?.close();
        modal = null;
    },
});
