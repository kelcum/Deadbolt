import { addKeyListener, type KeyboardEvent, removeKeyListener } from "@api/Keyboard";
import { RestAPI } from "@api/RestAPI";
import { GuildStore, UserStore, VoiceStateStore } from "@api/Stores";
import { sendGatewayPayload } from "@api/Gateway";
import { DeadboltDevs } from "@utils/constants";
import { showToast } from "@utils/native";
import definePlugin from "@utils/types";

let favorites: string[] | undefined;
const sounds = new Map<string, Record<string, any>>();

function decodeFavorites(proto: string) {
    const bytes = Uint8Array.from(atob(proto), c => c.charCodeAt(0));
    const fields = (from: number, to: number) => {
        const found: [field: number, wire: number, start: number, end: number][] = [];
        let at = from;
        const varint = () => {
            let value = 0;
            for (let scale = 1; at < to; scale *= 128) {
                const byte = bytes[at++];
                value += (byte & 127) * scale;
                if (byte < 128) break;
            }
            return value;
        };
        while (at < to) {
            const tag = varint();
            const wire = tag & 7;
            const length = wire === 2 ? varint() : wire === 1 ? 8 : wire === 5 ? 4 : 0;
            found.push([tag >>> 3, wire, at, Math.min(at + length, to)]);
            if (wire === 0) varint();
            else at += length;
        }
        return found;
    };

    const list = fields(0, bytes.length).find(([field]) => field === 8);
    if (!list) return;
    const view = new DataView(bytes.buffer);
    const ids: string[] = [];
    for (const [field, , start, end] of fields(list[2], list[3])) {
        if (field !== 1) continue;
        for (let at = start; at + 8 <= end; at += 8) ids.push(String(view.getBigUint64(at, true)));
    }
    return ids;
}

function remember(list: unknown, guildId?: string) {
    if (!Array.isArray(list)) return;
    for (const sound of list) sounds.set(String(sound.sound_id), { ...sound, guild_id: guildId ?? sound.guild_id });
}

async function loadSounds() {
    sendGatewayPayload(31, { guild_ids: GuildStore.getGuilds().map(g => g.id) });
    const wait = new Promise(resolve => setTimeout(resolve, 1000));
    try {
        remember((await RestAPI.get("/soundboard-default-sounds")).body);
    } catch { }
    await wait;
}

async function play(index: number, channelId: string) {
    let name = "that sound";
    try {
        favorites ??= decodeFavorites((await RestAPI.get("/users/@me/settings-proto/2")).body.settings) ?? [];
        const id = favorites[index];
        if (id && !sounds.has(id)) await loadSounds();
        const sound = id ? sounds.get(id) : undefined;
        if (!sound) {
            showToast?.("Favorite more soundboard sounds to use this hotkey.");
            return;
        }
        ({ name } = sound);
        await RestAPI.post({
            url: `/channels/${channelId}/send-soundboard-sound`,
            body: sound.guild_id ? { sound_id: id, source_guild_id: sound.guild_id } : { sound_id: id },
        });
    } catch {
        showToast?.(`Couldn't play ${name} here.`, "critical");
    }
}

function onKeyDown(e: KeyboardEvent) {
    if (e.repeat || !e.ctrlKey || !e.altKey || e.shiftKey || e.metaKey || !/^Digit[1-9]$/.test(e.code)) return;
    const digit = e.code.slice(5);
    if (e.textInputFocused && e.key !== digit) return;
    const me = UserStore.getCurrentUser()?.id;
    const channelId = me && VoiceStateStore.getVoiceStateForUser(me)?.channel_id;
    if (!channelId) return;
    e.preventDefault();
    play(Number(digit) - 1, channelId);
}

definePlugin({
    name: "SoundboardHotkeys",
    description: "Press Ctrl+Alt+1 to Ctrl+Alt+9 to play your favorite soundboard sounds while in a voice channel.",
    tags: ["Voice", "Shortcuts"],
    authors: [DeadboltDevs.K3],
    gateway: {
        READY() {
            favorites = undefined;
            sounds.clear();
        },
        SOUNDBOARD_SOUNDS(data: Record<string, any>) {
            remember(data.soundboard_sounds, data.guild_id);
        },
        USER_SETTINGS_PROTO_UPDATE(data: Record<string, any>) {
            if (data.settings?.type !== 2) return;
            favorites = decodeFavorites(data.settings.proto) ?? (data.partial ? favorites : []);
        },
    },

    start() {
        addKeyListener("keydown", onKeyDown);
    },

    stop() {
        removeKeyListener("keydown", onKeyDown);
        favorites = undefined;
        sounds.clear();
    },
});
