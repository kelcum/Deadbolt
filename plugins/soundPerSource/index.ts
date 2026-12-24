import { defaultAudioNames, playAudio } from "@api/AudioPlayer";
import * as DataStore from "@api/DataStore";
import { pickFiles } from "@api/Files";
import { definePluginSettings } from "@api/Settings";
import { ChannelStore, GuildStore, UserStore } from "@api/Stores";
import { DeadboltDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin, { OptionType } from "@utils/types";

const FILES_KEY = "SoundPerSource_files";
const MAX_FILE_BYTES = 1024 * 1024;
const MATCH_WINDOW_MS = 1500;
const NOTIFICATION_SOUND = /(?:^|_)(?:message|mention)\d$/;
const MIME: Record<string, string> = { mp3: "audio/mpeg", ogg: "audio/ogg", wav: "audio/wav", m4a: "audio/mp4", flac: "audio/flac", aac: "audio/aac" };
const SCOPES: Record<string, string> = { user: "Person", channel: "Channel", guild: "Server" };
const DM = 1;
const GROUP_DM = 3;
const NOT_TEXT = [2, 4, 13];

const SOUNDS = [
    ["message1", "Message"],
    ["message2", "Reply"],
    ["message3", "Direct Message"],
    ["mention1", "Role Mention"],
    ["mention2", "Everyone Mention"],
    ["mention3", "Here Mention"],
    ["bit_message1", "Bit"],
    ["bop_message1", "Bop"],
    ["ducky_message1", "Ducky"],
    ["lofi_message1", "Lofi"],
    ["asmr_message1", "ASMR"],
    ["ddr-up", "Arrow Up"],
    ["ddr-down", "Arrow Down"],
    ["success", "Success"],
    ["highfive_clap", "Clap"],
] as const;

let files: Record<string, string> = {};
let lastMessage: { userId: string; channelId: string; guildId?: string; time: number; } | undefined;

const settings = definePluginSettings({
    rules: {
        type: OptionType.CUSTOM,
        description: "Sounds picked per person, channel and server",
        default: {} as Record<string, string>,
        hidden: true,
    },
    previewOnPick: {
        type: OptionType.BOOLEAN,
        description: "Play the sound once when you pick it.",
        default: true,
    },
    list: {
        type: OptionType.COMPONENT,
        description: "Sounds you picked.",
        render: renderRules,
        onAction(action: string) {
            const at = action.indexOf(":");
            const key = action.slice(at + 1);
            if (action.startsWith("play")) preview(settings.store.rules[key], key);
            else setRule(key);
        },
    },
});

function soundLabel(sound: string) {
    if (sound === "silent") return "Silent";
    if (sound === "file") return "Custom File";
    return SOUNDS.find(([id]) => id === sound)?.[1] ?? sound;
}

function userName(id: string) {
    const user = UserStore.getUser(id);
    return user?.global_name ?? user?.username ?? id;
}

function sourceName(key: string) {
    const [scope, id] = key.split(":");
    if (scope === "user") return userName(id);
    if (scope === "guild") return GuildStore.getGuild(id)?.name ?? id;
    const channel = ChannelStore.getChannel(id);
    if (!channel) return id;
    if (channel.type === DM) return userName(channel.recipients?.[0]?.id ?? channel.recipient_ids?.[0]);
    return channel.type === GROUP_DM ? channel.name || "Group DM" : `#${channel.name}`;
}

function renderRules(): Equicord.UiNode {
    const entries = Object.entries(settings.store.rules);
    if (!entries.length) return { type: "text", text: "No sounds set yet. Right click a person, channel or server and pick Notification Sound." };
    return {
        type: "stack",
        gap: 8,
        children: entries.map(([key, sound]) => ({
            type: "row",
            gap: 8,
            align: "center",
            children: [
                { type: "text", text: `${SCOPES[key.split(":")[0]]}: ${sourceName(key)} plays ${soundLabel(sound)}`, flexGrow: 1 },
                ...(sound === "silent" ? [] : [{ type: "button" as const, id: `sound-play-${key}`, label: "Play", variant: "secondary" as const, action: `play:${key}` }]),
                { type: "button", id: `sound-remove-${key}`, label: "Remove", variant: "danger_secondary", action: `remove:${key}` },
            ],
        })),
    };
}

function preview(sound: string, key: string) {
    if (sound !== "silent") playAudio(sound === "file" ? files[key] : sound);
}

function setRule(key: string, sound?: string) {
    const { [key]: _, ...rules } = settings.store.rules;
    if (sound) rules[key] = sound;
    settings.store.rules = rules;
    if (sound !== "file" && key in files) {
        delete files[key];
        DataStore.set(FILES_KEY, files);
    }
    if (sound && settings.store.previewOnPick) preview(sound, key);
    equicord.refreshSettingsTab();
}

async function pickFile(key: string) {
    const [file] = await pickFiles({ accept: Object.keys(MIME).map(type => `.${type}`).join(",") }) ?? [];
    if (!file) return;
    const mime = MIME[file.name.split(".").pop()!.toLowerCase()];
    if (!mime || file.bytes.length > MAX_FILE_BYTES) {
        showToast?.(mime ? "That sound is too big. Pick a file under 1 MB." : "Pick an audio file.", "critical");
        return;
    }
    let binary = "";
    for (let i = 0; i < file.bytes.length; i += 8192) binary += String.fromCharCode(...file.bytes.subarray(i, i + 8192));
    files[key] = `data:${mime};base64,${btoa(binary)}`;
    await DataStore.set(FILES_KEY, files);
    setRule(key, "file");
    showToast?.(`${file.name} will play for ${sourceName(key)}.`, "success");
}

function soundMenu(key: string, label: string): Equicord.ContextMenuChildItem {
    const current = settings.store.rules[key];
    const available = new Set(defaultAudioNames());
    const row = (id: string, name: string, checked: boolean, onClick: () => void) => ({ id: `vc-sound-per-source-${id}`, label: name, radio: true, checked, onClick });
    return {
        id: "vc-sound-per-source",
        label,
        children: [
            row("default", "Discord Default", !current, () => setRule(key)),
            row("silent", "Silent", current === "silent", () => setRule(key, "silent")),
            { type: "separator" },
            ...SOUNDS.filter(([id]) => available.has(id)).map(([id, name]) => row(id, name, current === id, () => setRule(key, id))),
            { type: "separator" },
            row("file", "Custom File...", current === "file", () => { pickFile(key); }),
        ],
    };
}

const channelContext: Equicord.NavContextMenuPatchCallback = (children, { channelId }) => {
    const channel = channelId && ChannelStore.getChannel(channelId);
    if (channel && !NOT_TEXT.includes(channel.type)) children.push(soundMenu(`channel:${channelId}`, "Notification Sound Here"));
};

function findRule() {
    if (!lastMessage || Date.now() - lastMessage.time > MATCH_WINDOW_MS) return;
    const { userId, channelId, guildId } = lastMessage;
    const { rules } = settings.store;
    return [`user:${userId}`, `channel:${channelId}`, `channel:${ChannelStore.getChannel(channelId)?.parent_id}`, `guild:${guildId}`].find(key => rules[key]);
}

definePlugin({
    name: "SoundPerSource",
    description: "Plays a different notification sound for the people, channels and servers you pick. Right click one and choose Notification Sound.",
    tags: ["Notifications"],
    authors: [DeadboltDevs.K3],
    settings,

    contextMenus: {
        "user-context"(children, { userId }) {
            if (userId && userId !== UserStore.getCurrentUser()?.id) children.push(soundMenu(`user:${userId}`, "Notification Sound"));
        },
        "channel-context": channelContext,
        "thread-context": channelContext,
        "gdm-context": channelContext,
        "guild-context"(children, { guildId }) {
            if (guildId) children.push(soundMenu(`guild:${guildId}`, "Notification Sound in Server"));
        },
    },

    gatewayBefore: {
        MESSAGE_CREATE({ author, channel_id, guild_id }: Record<string, any>) {
            if (author && author.id !== UserStore.getCurrentUser()?.id) lastMessage = { userId: author.id, channelId: channel_id, guildId: guild_id, time: Date.now() };
        },
    },

    audioProcessor(data) {
        if (!NOTIFICATION_SOUND.test(data.audio)) return;
        const key = findRule();
        if (!key) return;
        lastMessage = undefined;
        const sound = settings.store.rules[key];
        if (sound === "silent") data.volume = 0;
        else data.audio = sound === "file" ? files[key] ?? data.audio : sound;
    },

    async start() {
        files = (await DataStore.get<typeof files>(FILES_KEY)) ?? {};
    },

    stop() {
        lastMessage = undefined;
    },
});
