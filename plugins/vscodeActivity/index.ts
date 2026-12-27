import { RestAPI } from "@api/RestAPI";
import { definePluginSettings } from "@api/Settings";
import { DeadboltDevs } from "@utils/constants";
import { log } from "@utils/Logger";
import { setLocalActivity } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const PLACEHOLDER_APPLICATION_ID = "1000000000000000000";
const SOCKET_ID = "DeadboltVSCodeActivity";
const TITLE_SUFFIX = / - Visual Studio Code(?: - Insiders)?$/;

let timer: ReturnType<typeof setInterval> | undefined;
let sessionStart = 0;
let lastKey = "";

function parseTitle(rawTitle: string) {
    let title = rawTitle.replace(TITLE_SUFFIX, "").trim();
    const dirty = title.startsWith("●");
    if (dirty) title = title.slice(1).trim();
    const parts = title.split(" - ").map(part => part.trim()).filter(Boolean);
    if (parts.length > 1) return { file: parts[0], workspace: parts[parts.length - 1], dirty };
    const isFile = /\.[a-zA-Z0-9]{1,10}$/.test(parts[0] ?? "");
    return { file: isFile ? parts[0] : undefined, workspace: isFile ? undefined : parts[0], dirty };
}

async function iconAsset(appId: string, assetKey: string): Promise<string | undefined> {
    try {
        const response = await RestAPI.get<{ id: string; name: string; }[]>({ url: `/oauth2/applications/${appId}/assets` });
        return response.body.find(asset => asset.name === assetKey)?.id;
    } catch {
        log.warn("VSCodeActivity: could not load the custom icon, showing text only");
    }
}

async function poll() {
    const title = equicord.native.vscodeWindowTitle?.();
    if (!title) {
        sessionStart = 0;
        clearActivity();
        return;
    }

    sessionStart ||= Date.now();
    const { file, workspace, dirty } = parseTitle(title);
    const key = `${file ?? ""}|${workspace ?? ""}|${dirty}`;
    if (key === lastKey) return;
    lastKey = key;

    const { applicationId, iconAssetKey, showDirtyIndicator, showWorkspace } = settings.store;
    const appId = applicationId.trim();
    const assetKey = iconAssetKey.trim();
    const asset = appId && assetKey ? await iconAsset(appId, assetKey) : undefined;
    if (key !== lastKey) return;

    setLocalActivity?.(SOCKET_ID, {
        application_id: appId || PLACEHOLDER_APPLICATION_ID,
        name: "Visual Studio Code",
        type: 0,
        timestamps: { start: sessionStart },
        flags: 1,
        details: file ? `Editing ${file}${showDirtyIndicator && dirty ? " (unsaved)" : ""}` : "Idle",
        ...(showWorkspace && workspace && { state: `Workspace: ${workspace}` }),
        ...(asset && { assets: { large_image: asset, large_text: "Visual Studio Code" } })
    });
}

function clearActivity() {
    if (!lastKey) return;
    lastKey = "";
    setLocalActivity?.(SOCKET_ID, null);
}

function refresh() {
    if (timer === undefined) return;
    lastKey = "";
    void poll();
}

function startPolling() {
    stopPolling();
    timer = setInterval(poll, Math.max(1000, settings.store.pollInterval));
    void poll();
}

function stopPolling() {
    if (timer !== undefined) clearInterval(timer);
    timer = undefined;
    sessionStart = 0;
    clearActivity();
}

const settings = definePluginSettings({
    pollInterval: {
        description: "How often to check VS Code's window title (ms).",
        type: OptionType.NUMBER,
        default: 15000,
        min: 1000,
        onChange: () => {
            if (timer !== undefined) startPolling();
        }
    },
    showWorkspace: {
        description: "Show the workspace/folder name as the status line",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: refresh
    },
    showDirtyIndicator: {
        description: "Note when the current file has unsaved changes",
        type: OptionType.BOOLEAN,
        default: true,
        onChange: refresh
    },
    applicationId: {
        description: "Optional: your own Discord application ID (developer portal) with an uploaded Rich Presence asset, for a real icon. Leave blank for text only.",
        type: OptionType.STRING,
        default: "",
        onChange: refresh
    },
    iconAssetKey: {
        description: "Asset key name you uploaded under that application's Rich Presence tab",
        type: OptionType.STRING,
        default: "vscode",
        onChange: refresh
    }
});

export default definePlugin({
    name: "VSCodeActivity",
    description: "Replaces Discord's generic 'Playing Visual Studio Code' detection with the actual file and workspace you're editing. Reads Code.exe's own window title, Windows only. Pair with IgnoreActivities to hide the generic entry.",
    tags: ["Activity"],
    authors: [DeadboltDevs.K3],
    settings,
    start: startPolling,
    stop: stopPolling
});
